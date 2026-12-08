//! Engine tests against the real PDFium library. Pages are identified by their size.

use folio::doc::PageRef;
use folio::engine::{Library, PageSize};
use folio::worker::{Command, RenderKey, Reply, Worker};
use std::time::{Duration, Instant};

fn size(width: f32, height: f32) -> PageSize {
    PageSize { width, height }
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("folio-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

#[test]
fn saving_combines_reorders_and_rotates_pages_from_two_pdfs() {
    let mut lib = Library::new().unwrap();
    let a = lib
        .blank_pdf(&[size(100.0, 200.0), size(110.0, 200.0), size(120.0, 200.0)])
        .unwrap();
    let b = lib.blank_pdf(&[size(300.0, 150.0)]).unwrap();
    let a = lib.open_bytes(a).unwrap();
    let b = lib.open_bytes(b).unwrap();
    assert_eq!(a.sizes[1], size(110.0, 200.0));

    let rotated_b = PageRef {
        turns: 1,
        ..PageRef::new(b.id, 0)
    };
    let pages = [
        PageRef::new(a.id, 2),
        rotated_b,
        PageRef::new(a.id, 0),
        PageRef::new(a.id, 1),
    ];
    let path = scratch("combined.pdf");
    lib.save(&pages, &path).unwrap();

    let saved = lib.open(&path).unwrap();
    assert_eq!(
        saved.sizes,
        vec![
            size(120.0, 200.0),
            size(150.0, 300.0),
            size(100.0, 200.0),
            size(110.0, 200.0)
        ],
        "order is kept and the rotated page reports its turned size"
    );
}

#[test]
fn rendering_applies_extra_rotation_to_the_bitmap() {
    let mut lib = Library::new().unwrap();
    let pdf = lib.open_bytes(lib.blank_pdf(&[size(100.0, 200.0)]).unwrap()).unwrap();
    let cases = [(0, 50, 100), (1, 50, 25), (2, 50, 100), (3, 50, 25)];
    for (turns, width, height) in cases {
        let bitmap = lib
            .render(
                PageRef {
                    turns,
                    ..PageRef::new(pdf.id, 0)
                },
                50,
            )
            .unwrap();
        assert_eq!((bitmap.width, bitmap.height), (width, height), "{turns} turns");
        assert_eq!(bitmap.rgba.len(), width * height * 4);
        assert_eq!(&bitmap.rgba[..4], &[255, 255, 255, 255], "blank pages render white");
    }
}

#[test]
fn saving_over_an_open_source_file_works() {
    let mut lib = Library::new().unwrap();
    let path = scratch("overwrite.pdf");
    std::fs::write(&path, lib.blank_pdf(&[size(100.0, 100.0), size(200.0, 100.0)]).unwrap()).unwrap();
    let opened = lib.open(&path).unwrap();

    lib.save(&[PageRef::new(opened.id, 1)], &path).unwrap();

    assert_eq!(lib.open(&path).unwrap().sizes, vec![size(200.0, 100.0)]);
    assert!(!path.with_extension("pdf.folio-tmp").exists());
}

#[test]
fn opening_a_non_pdf_reports_a_clear_error() {
    let mut lib = Library::new().unwrap();
    let error = lib.open_bytes(b"not a pdf".to_vec()).err().unwrap();
    assert!(error.contains("not a valid PDF"), "{error}");
}

/// A worker with a 30-page PDF open, and the time a test must finish by.
fn worker_with_pdf(name: &str) -> (Worker, folio::doc::SourceId, Instant) {
    let lib = Library::new().unwrap();
    let items: &[(f32, f32, f32, &str)] = &[(72.0, 100.0, 12.0, "Some text")];
    let path = scratch(name);
    std::fs::write(&path, lib.text_pdf(size(612.0, 792.0), 0, &[items; 30]).unwrap()).unwrap();
    let worker = Worker::start(|| {}).unwrap();
    worker.send(Command::Open(path));
    let deadline = Instant::now() + Duration::from_secs(10);
    let id = loop {
        if let Some(Reply::Opened { result, .. }) = worker.replies().next() {
            break result.unwrap().id;
        }
        assert!(Instant::now() < deadline, "the PDF did not open");
        std::thread::sleep(Duration::from_millis(5));
    };
    (worker, id, deadline)
}

/// Pages the user looks at are drawn before any queued text is read, so scrolling past many
/// pages never holds up the page where the user stops.
#[test]
fn text_reads_wait_until_pages_are_drawn() {
    let (mut worker, id, deadline) = worker_with_pdf("worker-order.pdf");
    for index in 0..30 {
        worker.send(Command::Text { source: id, index });
    }
    let page = RenderKey {
        page: PageRef::new(id, 0),
        width: 1200,
    };
    let mut texts_read = 0;
    loop {
        texts_read += worker.replies().filter(|r| matches!(r, Reply::Text { .. })).count();
        if !worker.exchange(vec![page]).is_empty() {
            break;
        }
        assert!(Instant::now() < deadline, "the page was not drawn");
        std::thread::sleep(Duration::from_millis(1));
    }
    // An idle worker starts on the reads before the page is asked for, so a few run first.
    assert!(texts_read < 10, "{texts_read} text reads ran before the page was drawn");
}

/// After a long scroll, the pages in view were asked for last; their text comes first.
#[test]
fn the_newest_text_read_runs_first() {
    let (mut worker, id, deadline) = worker_with_pdf("worker-newest.pdf");
    // A large render keeps the worker busy while the reads queue up.
    let page = RenderKey {
        page: PageRef::new(id, 0),
        width: 6000,
    };
    worker.exchange(vec![page]);
    for index in 0..30 {
        worker.send(Command::Text { source: id, index });
    }
    let first = loop {
        if let Some(Reply::Text { index, .. }) = worker.replies().find(|r| matches!(r, Reply::Text { .. })) {
            break index;
        }
        assert!(Instant::now() < deadline, "no text was read");
        worker.exchange(vec![page]);
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(first, 29);
}

#[test]
fn reads_text_with_boxes_on_the_page_as_shown() {
    let mut lib = Library::new().unwrap();
    // Two columns, side by side.
    let items: &[(f32, f32, f32, &str)] = &[
        (72.0, 100.0, 12.0, "Hello world"),
        (72.0, 116.0, 12.0, "Second line"),
        (320.0, 100.0, 12.0, "Right column"),
        (320.0, 116.0, 12.0, "Its second line"),
    ];
    // The same page upright, and with its own rotation of a quarter turn clockwise, which
    // shows the text running down the page. Either way the columns are read one after the other.
    for turns in [0, 1] {
        let pdf = lib.text_pdf(size(612.0, 792.0), turns, &[items]).unwrap();
        let id = lib.open_bytes(pdf).unwrap().id;
        let text = lib.text(id, 0).unwrap();
        let slice = folio::text::PageSlice {
            text: &text,
            range: 0..text.chars.len(),
        };
        assert_eq!(
            folio::text::copy_text(&[slice], false),
            "Hello world\nSecond line\nRight column\nIts second line",
            "turns {turns}"
        );
        assert_eq!((text.turns, text.lines.len()), (turns, 4));
        // With the text turned upright, the "H" starts at the baseline start.
        let h = text.chars[0].rect;
        assert!(
            (h.left() - 72.0).abs() < 1.0 && h.top() < 100.0 && h.bottom() > 100.0,
            "turns {turns}: H at {h:?}"
        );
    }
}
