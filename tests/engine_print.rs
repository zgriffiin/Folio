//! Engine test for printing, against the real PDFium library and, when it is installed, the
//! "Microsoft Print to PDF" printer.

mod common;

use folio::doc::PageRef;
use folio::engine::{Library, PageSize};
use folio::worker::{Command, PrintEnd, Reply, Worker};
use std::time::{Duration, Instant};

fn size(width: f32, height: f32) -> PageSize {
    PageSize { width, height }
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

/// Opens a turned page, a blank page, and a page of another file in the worker, and returns
/// the pages in print order. Words sit in different corners, so the place of the ink tells the
/// pages and turns apart.
fn pages_to_print(worker: &Worker, lib: &Library, dir: &std::path::Path) -> Vec<PageRef> {
    let letter = size(612.0, 792.0);
    let (a, b, blank) = (dir.join("a.pdf"), dir.join("b.pdf"), dir.join("blank.pdf"));
    let alpha: &[(f32, f32, f32, &str)] = &[(72.0, 100.0, 24.0, "Alpha")];
    let bravo: &[(f32, f32, f32, &str)] = &[(400.0, 700.0, 24.0, "Bravo")];
    let charlie: &[(f32, f32, f32, &str)] = &[(72.0, 100.0, 24.0, "Charlie")];
    std::fs::write(&a, lib.text_pdf(letter, 0, &[alpha, bravo]).unwrap()).unwrap();
    std::fs::write(&b, lib.text_pdf(size(792.0, 612.0), 0, &[charlie]).unwrap()).unwrap();
    std::fs::write(&blank, lib.blank_pdf(&[letter]).unwrap()).unwrap();
    let (a, b, blank) = (open_in(worker, a), open_in(worker, b), open_in(worker, blank));
    let turned = PageRef {
        turns: 1,
        ..PageRef::new(a, 0)
    };
    vec![turned, PageRef::new(blank, 0), PageRef::new(b, 0), PageRef::new(a, 1)]
}

/// Prints `pages` on the worker and waits for the job to end. Returns how it ended and the
/// progress it reported.
fn print_on_worker(
    worker: &Worker,
    pages: Vec<PageRef>,
    printer: folio::print::GdiPrinter,
    deadline: Instant,
) -> (PrintEnd, Vec<(usize, usize)>) {
    worker.send(Command::Print {
        pages,
        printer: Box::new(printer),
        cancel: Default::default(),
    });
    let mut progress = Vec::new();
    loop {
        match worker.replies().next() {
            Some(Reply::Printing { page, of }) => progress.push((page, of)),
            Some(Reply::Printed(end)) => return (end, progress),
            _ => std::thread::sleep(Duration::from_millis(10)),
        }
        assert!(Instant::now() < deadline, "the print did not finish");
    }
}

/// Reads the printed file once the spooler has written it, after the job ends.
fn printed_pages(lib: &mut Library, output: &std::path::Path, deadline: Instant) -> Vec<(Option<(bool, bool)>, bool)> {
    loop {
        if let Ok(bytes) = std::fs::read(output)
            && lib.open_bytes(bytes).is_ok()
        {
            return pages_of(lib, output);
        }
        assert!(Instant::now() < deadline, "the printed file did not appear");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Prints a turned page, a blank page, and a page of another file, through the worker and
/// PDFium, to the "Microsoft Print to PDF" printer writing into a file. Each page comes out
/// in order, on paper turned to fit its shape as shown. Skipped where that printer is missing.
#[test]
fn printing_puts_each_page_in_order_on_paper_turned_to_its_shape() {
    use folio::print::Printer;
    let dir = common::test_folder("folio-test", "print");
    let output = dir.join("printed.pdf");
    let mut printer = match folio::print::GdiPrinter::named("Microsoft Print to PDF", Some(&output)) {
        Ok(printer) => printer,
        Err(error) => {
            eprintln!("SKIPPED: {error} This test needs the Microsoft Print to PDF printer.");
            return;
        }
    };
    let mut lib = Library::new().unwrap();
    let worker = Worker::start(|| {}).unwrap();
    let pages = pages_to_print(&worker, &lib, &dir);
    // The job starts here, on this thread, as the app starts it; the worker prints the pages.
    printer.begin("Folio print test").unwrap();

    let deadline = Instant::now() + Duration::from_secs(30);
    let (end, progress) = print_on_worker(&worker, pages, printer, deadline);
    assert_eq!(end, PrintEnd::Done);
    assert_eq!(progress, [(1, 4), (2, 4), (3, 4), (4, 4)]);

    let printed = printed_pages(&mut lib, &output, deadline);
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
