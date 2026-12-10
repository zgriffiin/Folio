//! Engine tests against the real PDFium library. Pages are identified by their size.

mod common;

use folio::doc::PageRef;
use folio::engine::{Library, PageSize};
use folio::worker::{Command, PrintEnd, RenderKey, Reply, Worker};
use std::time::{Duration, Instant};

fn size(width: f32, height: f32) -> PageSize {
    PageSize { width, height }
}

fn scratch(name: &str) -> std::path::PathBuf {
    common::test_folder("folio-test", name).join(name)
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

/// The page shape comes from an untrusted PDF, so it must not size the bitmap without limit:
/// a thin page would otherwise ask for gigabytes.
#[test]
fn rendering_refuses_bitmaps_longer_than_the_limit() {
    let mut lib = Library::new().unwrap();
    let pdf = lib
        .open_bytes(lib.blank_pdf(&[size(0.01, 200.0), size(1.0, 200.0)]).unwrap())
        .unwrap();
    // (page, pixel width, whether it renders): page 1 is 16200 pixels tall at width 81.
    let cases = [(0, 1, false), (1, 81, true), (1, 82, false)];
    for (index, width, renders) in cases {
        let result = lib.render(PageRef::new(pdf.id, index), width);
        assert_eq!(result.is_ok(), renders, "page {index} at width {width}");
    }
}

/// `path` with `suffix` added to its file name.
fn with_suffix(path: &std::path::Path, suffix: &str) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Saving over a file replaces its pages and nothing else. It keeps the file's alternate data
/// streams, such as Windows' "downloaded from the internet" mark, so other PDF readers still
/// treat the file with care. It never writes through or deletes a file that someone placed at
/// a temporary name, and it leaves no temporary file behind.
#[test]
fn saving_over_an_open_source_file_works() {
    let mut lib = Library::new().unwrap();
    // A folder of its own, so files that other tests save at the same time are not counted.
    let dir = scratch("overwrite");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("overwrite.pdf");
    std::fs::write(&path, lib.blank_pdf(&[size(100.0, 100.0), size(200.0, 100.0)]).unwrap()).unwrap();
    let mark = "[ZoneTransfer]\r\nZoneId=3\r\n";
    std::fs::write(with_suffix(&path, ":Zone.Identifier"), mark).unwrap();
    // The temporary and backup names that a save picks first, now and in earlier versions.
    let pid = std::process::id();
    let planted = [
        with_suffix(&path, ".folio-tmp"),
        with_suffix(&path, &format!(".{pid}-0.folio-tmp")),
        dir.join(format!(".folio-{pid}-0.tmp")),
        dir.join(format!(".folio-{pid}-1.old")),
    ];
    for file in &planted {
        std::fs::write(file, "planted").unwrap();
    }
    let opened = lib.open(&path).unwrap();

    lib.save(&[PageRef::new(opened.id, 1)], &path).unwrap();

    assert_eq!(lib.open(&path).unwrap().sizes, vec![size(200.0, 100.0)]);
    let kept = std::fs::read_to_string(with_suffix(&path, ":Zone.Identifier"));
    assert_eq!(kept.ok().as_deref(), Some(mark), "the internet mark is kept");
    for file in &planted {
        assert_eq!(
            std::fs::read_to_string(file).ok().as_deref(),
            Some("planted"),
            "{file:?}"
        );
        std::fs::remove_file(file).unwrap();
    }
    let files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(files, ["overwrite.pdf"], "no temporary or backup file is left");
}

/// A path longer than Windows' old 260-character limit, with a file name near the 255-character
/// limit for one name, saves like any other, both as a new file and over an existing one.
#[test]
fn saving_works_on_long_paths_and_long_file_names() {
    let mut lib = Library::new().unwrap();
    let dir = scratch("long-path").join("x".repeat(120)).join("y".repeat(120));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{}.pdf", "z".repeat(240)));
    assert!(path.as_os_str().len() > 260);
    let pdf = lib
        .open_bytes(lib.blank_pdf(&[size(100.0, 100.0), size(200.0, 100.0)]).unwrap())
        .unwrap();

    lib.save(&[PageRef::new(pdf.id, 0), PageRef::new(pdf.id, 1)], &path)
        .unwrap();
    lib.save(&[PageRef::new(pdf.id, 1)], &path).unwrap();

    assert_eq!(lib.open(&path).unwrap().sizes, vec![size(200.0, 100.0)]);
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
            break result.unwrap().1.id;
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

/// Opens a file in the worker and returns its source id.
fn open_in(worker: &Worker, path: std::path::PathBuf) -> folio::doc::SourceId {
    worker.send(Command::Open(path));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(Reply::Opened { result, .. }) = worker.replies().next() {
            return result.unwrap().1.id;
        }
        assert!(Instant::now() < deadline, "the PDF did not open");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Where the ink is on each page of a PDF, as (right half, bottom half) of its middle, or
/// `None` for an empty page; and whether the page is landscape. Printed text has no text layer,
/// because PDFium draws it onto the printer as shapes.
fn pages_of(lib: &mut Library, path: &std::path::Path) -> Vec<(Option<(bool, bool)>, bool)> {
    let opened = lib.open(path).unwrap();
    (0..opened.sizes.len())
        .map(|i| {
            let bitmap = lib.render(PageRef::new(opened.id, i as u32), 200).unwrap();
            let ink: Vec<(usize, usize)> = (0..bitmap.width * bitmap.height)
                .filter(|p| bitmap.rgba[p * 4] < 128)
                .map(|p| (p % bitmap.width, p / bitmap.width))
                .collect();
            let middle = (!ink.is_empty()).then(|| {
                let x = ink.iter().map(|p| p.0).sum::<usize>() / ink.len();
                let y = ink.iter().map(|p| p.1).sum::<usize>() / ink.len();
                (x > bitmap.width / 2, y > bitmap.height / 2)
            });
            let size = opened.sizes[i];
            (middle, size.width > size.height)
        })
        .collect()
}

/// Prints a turned page, a blank page, and a page of another file, through the worker and
/// PDFium, to the "Microsoft Print to PDF" printer writing into a file. Each page comes out
/// in order, on paper turned to fit its shape as shown. Skipped where that printer is missing.
#[test]
fn printing_puts_each_page_in_order_on_paper_turned_to_its_shape() {
    let dir = common::test_folder("folio-test", "print");
    let output = dir.join("printed.pdf");
    let printer = match folio::print::GdiPrinter::named("Microsoft Print to PDF", Some(&output)) {
        Ok(printer) => printer,
        Err(error) => {
            eprintln!("SKIPPED: {error} This test needs the Microsoft Print to PDF printer.");
            return;
        }
    };
    let mut lib = Library::new().unwrap();
    let letter = size(612.0, 792.0);
    let (a, b, blank) = (dir.join("a.pdf"), dir.join("b.pdf"), dir.join("blank.pdf"));
    let alpha: &[(f32, f32, f32, &str)] = &[(72.0, 100.0, 24.0, "Alpha")];
    // Words in different corners, so the place of the ink tells the pages and turns apart.
    let bravo: &[(f32, f32, f32, &str)] = &[(400.0, 700.0, 24.0, "Bravo")];
    let charlie: &[(f32, f32, f32, &str)] = &[(72.0, 100.0, 24.0, "Charlie")];
    std::fs::write(&a, lib.text_pdf(letter, 0, &[alpha, bravo]).unwrap()).unwrap();
    std::fs::write(&b, lib.text_pdf(size(792.0, 612.0), 0, &[charlie]).unwrap()).unwrap();
    std::fs::write(&blank, lib.blank_pdf(&[letter]).unwrap()).unwrap();
    let worker = Worker::start(|| {}).unwrap();
    let (a, b, blank) = (open_in(&worker, a), open_in(&worker, b), open_in(&worker, blank));
    let turned = PageRef {
        turns: 1,
        ..PageRef::new(a, 0)
    };
    let pages = vec![turned, PageRef::new(blank, 0), PageRef::new(b, 0), PageRef::new(a, 1)];

    worker.send(Command::Print {
        name: "Folio print test".into(),
        pages,
        printer: Box::new(printer),
        cancel: Default::default(),
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut progress = Vec::new();
    let end = loop {
        match worker.replies().next() {
            Some(Reply::Printing { page, of }) => progress.push((page, of)),
            Some(Reply::Printed(end)) => break end,
            _ => std::thread::sleep(Duration::from_millis(10)),
        }
        assert!(Instant::now() < deadline, "the print did not finish");
    };
    assert_eq!(end, PrintEnd::Done);
    assert_eq!(progress, [(1, 4), (2, 4), (3, 4), (4, 4)]);

    // The spooler writes the file after the job ends.
    let printed = loop {
        if let Ok(bytes) = std::fs::read(&output)
            && lib.open_bytes(bytes).is_ok()
        {
            break pages_of(&mut lib, &output);
        }
        assert!(Instant::now() < deadline, "the printed file did not appear");
        std::thread::sleep(Duration::from_millis(100));
    };
    // "Alpha" at the top left of an upright page lands at the top right once it is turned.
    let expected = [
        (Some((true, false)), true),
        (None, false),
        (Some((false, false)), true),
        (Some((true, true)), false),
    ];
    assert_eq!(
        printed, expected,
        "where the ink is, and landscape, for each printed page"
    );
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
