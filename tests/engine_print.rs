//! Engine test for printing, against the real PDFium library and, when it is installed, the
//! "Microsoft Print to PDF" printer.

mod common;

use common::raw_pdf::{raw_pdf, stream};
use folio::doc::PageRef;
use folio::engine::{Change, Library, MarkupChange, NewMarkup, PageSize, Shape};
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
    let Some(mut printer) = pdf_printer(&output) else {
        return;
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

/// The "Microsoft Print to PDF" printer, writing into `output`; `None`, after saying the test is
/// skipped, where that printer is missing.
fn pdf_printer(output: &std::path::Path) -> Option<folio::print::GdiPrinter> {
    folio::print::GdiPrinter::named("Microsoft Print to PDF", Some(output))
        .inspect_err(|error| eprintln!("SKIPPED: {error} This test needs the Microsoft Print to PDF printer."))
        .ok()
}

/// A square page whose only ink is an image mask in its bottom right corner. PDFium prints a
/// page with an image mask through a picture of the page, and centring the square page on the
/// paper moves it down.
fn image_mask_pdf() -> Vec<u8> {
    let content = stream("", b"q 300 0 0 50 300 0 cm BI /W 1 /H 1 /IM true /BPC 1 ID \x00 EI Q");
    raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 600] /Contents 4 0 R >>",
        &content,
    ])
}

/// A field's own look: a black box.
const LOOK: &[u8] =
    b"<< /Type /XObject /Subtype /Form /BBox [0 0 306 396] /Length 20 >>\nstream\n0 g 0 0 306 396 re f\nendstream";
/// A form field with its own look, filling the page's bottom right quarter.
const WITH_LOOK: &str = "/Rect [306 0 612 396] /AP << /N 5 0 R >>";

/// Keys for the form, the catalog, the page list, the page and the field of `form_pdf`.
#[derive(Default)]
struct Keys<'a> {
    form: &'a str,
    catalog: &'a str,
    pages: &'a str,
    page: &'a str,
    field: &'a str,
}

/// A page with a text form field (object 4, its look object 5), with `keys` added, and `more`
/// objects from number 6 on. The page is letter size, unless `pages` keys are given: then it
/// takes its size from the page list.
fn form_pdf(keys: Keys<'_>, more: &[&[u8]]) -> Vec<u8> {
    let Keys {
        form,
        catalog,
        pages,
        page,
        field,
    } = keys;
    let catalog = format!(
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] /DA (/Helv 0 Tf 0 g) {form} \
         /DR << /Font << /Helv << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> >> {catalog} >>"
    );
    let media = if pages.is_empty() {
        "/MediaBox [0 0 612 792]"
    } else {
        ""
    };
    let pages = format!("<< /Type /Pages /Kids [3 0 R] /Count 1 {pages} >>");
    let page = format!("<< /Type /Page /Parent 2 0 R {media} {page} >>");
    let field = format!("<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /V (WWWW) /F 4 /P 3 0 R {field} >>");
    let mut objects: Vec<&[u8]> = vec![
        catalog.as_bytes(),
        pages.as_bytes(),
        page.as_bytes(),
        field.as_bytes(),
        LOOK,
    ];
    objects.extend(more);
    raw_pdf(&objects)
}

/// Where the ink is on a page, and whether it is landscape, as `pages_of` gives it.
type Ink = (Option<(bool, bool)>, bool);

/// The test PDFs, each one page, and where its ink is.
fn print_cases() -> Vec<(&'static str, Vec<u8>, Ink)> {
    let (bottom_right, top_left) = ((Some((true, true)), false), (Some((false, false)), false));
    let square = b"<< /Type /Annot /Subtype /Square /Rect [0 396 306 792] /C [0 0 0] /IC [0 0 0] /F 4 >>";
    let layer_ink = stream("", b"/OC /L BDC 0 g 0 396 306 396 re f EMC");
    let outside_ink = stream("", b"0 g 612 0 612 792 re f");
    let one_field = "/Annots [4 0 R]";
    vec![
        ("an image mask on a centred page", image_mask_pdf(), bottom_right),
        (
            "a form field",
            form_pdf(
                Keys {
                    page: one_field,
                    field: WITH_LOOK,
                    ..Keys::default()
                },
                &[],
            ),
            bottom_right,
        ),
        (
            "a filled form field that asks the viewer to make its look",
            form_pdf(
                Keys {
                    form: "/NeedAppearances true",
                    page: one_field,
                    field: "/Rect [306 0 612 396]",
                    ..Keys::default()
                },
                &[],
            ),
            bottom_right,
        ),
        (
            "a filled form field with no look of its own",
            form_pdf(
                Keys {
                    page: one_field,
                    field: "/Rect [306 0 612 396]",
                    ..Keys::default()
                },
                &[],
            ),
            bottom_right,
        ),
        (
            "a square with no look of its own beside a small form field",
            form_pdf(
                Keys {
                    page: "/Annots [4 0 R 6 0 R]",
                    field: "/Rect [600 0 612 12] /AP << /N 5 0 R >>",
                    ..Keys::default()
                },
                &[square],
            ),
            top_left,
        ),
        (
            "a hidden layer beside a form field",
            form_pdf(
                Keys {
                    catalog: "/OCProperties << /OCGs [6 0 R] /D << /OFF [6 0 R] >> >>",
                    page: "/Annots [4 0 R] /Resources << /Properties << /L 6 0 R >> >> /Contents 7 0 R",
                    field: WITH_LOOK,
                    ..Keys::default()
                },
                &[b"<< /Type /OCG /Name (Hidden) >>", &layer_ink],
            ),
            bottom_right,
        ),
        (
            "a crop box wider than the page, beside a form field",
            form_pdf(
                Keys {
                    page: "/Annots [4 0 R] /CropBox [0 0 1224 792] /Contents 6 0 R",
                    field: WITH_LOOK,
                    ..Keys::default()
                },
                &[&outside_ink],
            ),
            bottom_right,
        ),
        (
            "a form field on a page that takes its A3 size from the page list",
            form_pdf(
                Keys {
                    pages: "/MediaBox [0 0 842 1191]",
                    page: one_field,
                    field: "/Rect [612 792 842 1191] /AP << /N 5 0 R >>",
                    ..Keys::default()
                },
                &[],
            ),
            (Some((true, false)), false),
        ),
    ]
}

/// A black box, with a highlight that Folio put over the whole page: it must print see-through.
fn highlighted_pdf(dir: &std::path::Path) -> Vec<u8> {
    let mut lib = Library::new().unwrap();
    let boxed = raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>",
        b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>",
        &stream("", b"0 g 306 0 306 396 re f"),
    ]);
    let source = lib.open_bytes(boxed).unwrap().id;
    let all = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(612.0, 792.0));
    let new = NewMarkup {
        index: 0,
        shape: Shape::Highlight(vec![all]),
        text: String::new(),
    };
    let marked = lib
        .change(source, &Change::Markup(MarkupChange::Add(vec![new])))
        .unwrap();
    let file = dir.join("highlighted.pdf");
    lib.save(&[PageRef::new(marked.id, 0)], &file).unwrap();
    std::fs::read(file).unwrap()
}

/// Issue #32: flattening a form page for printing changed entries that the page shares. A page
/// that took its resources from the page list lost them, and a field drawn into a contents list
/// that two pages share printed on both pages.
fn shared_entry_cases() -> Vec<(&'static str, Vec<u8>, Vec<Ink>)> {
    let (bottom_right, top_left) = ((Some((true, true)), false), (Some((false, false)), false));
    let drawing = stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 612 792]",
        b"0 g 0 396 306 396 re f",
    );
    let draw = stream("", b"/X Do");
    let inherited = form_pdf(
        Keys {
            pages: "/MediaBox [0 0 612 792] /Resources << /XObject << /X 6 0 R >> >>",
            page: "/Annots [4 0 R] /Contents 7 0 R",
            field: "/Rect [600 0 612 12] /AP << /N 5 0 R >>",
            ..Keys::default()
        },
        &[&drawing, &draw],
    );
    vec![
        (
            "a drawing from the page list's resources beside a small form field",
            inherited,
            vec![top_left],
        ),
        (
            "two pages that share their contents and resources, each with a form field",
            shared_contents_pdf(),
            vec![bottom_right, top_left],
        ),
    ]
}

/// Two pages that share one contents list and one resources dictionary. A form field fills the
/// bottom right quarter of the first page; a small one sits in the top left corner of the second.
fn shared_contents_pdf() -> Vec<u8> {
    let empty = stream("", b"");
    raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R 6 0 R] >> >>",
        b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 612 792] >>",
        b"<< /Type /Page /Parent 2 0 R /Annots [5 0 R] /Contents 7 0 R /Resources 9 0 R >>",
        b"<< /Type /Page /Parent 2 0 R /Annots [6 0 R] /Contents 7 0 R /Resources 9 0 R >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (a) /F 4 /P 3 0 R /Rect [306 0 612 396] /AP << /N 10 0 R >> >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (b) /F 4 /P 4 0 R /Rect [0 742 50 792] /AP << /N 10 0 R >> >>",
        b"[8 0 R]",
        &empty,
        b"<< >>",
        LOOK,
    ])
}

/// Issue #15 review: pages must print as the screen shows them. A page that PDFium prints
/// through a picture lost the part that centring moved off that picture. Form fields were left
/// out; and printing a page with form fields must keep the looks PDFium makes for fields and
/// annotations, hidden layers, the visible part of the page, and what it shares with other pages.
#[test]
fn pages_print_as_the_screen_shows_them() {
    use folio::print::Printer;
    let dir = common::test_folder("folio-test", "print-extras");
    let output = dir.join("printed.pdf");
    let Some(mut printer) = pdf_printer(&output) else {
        return;
    };
    let mut lib = Library::new().unwrap();
    let worker = Worker::start(|| {}).unwrap();
    let cases = print_cases()
        .into_iter()
        .map(|(name, pdf, ink)| (name, pdf, vec![ink]))
        .chain(shared_entry_cases())
        .chain([(
            "a highlight over a black box",
            highlighted_pdf(&dir),
            vec![(Some((true, true)), false)],
        )]);
    let (mut pages, mut expected) = (Vec::new(), Vec::new());
    for (i, (name, pdf, inks)) in cases.enumerate() {
        let file = dir.join(format!("case{i}.pdf"));
        std::fs::write(&file, pdf).unwrap();
        assert_eq!(pages_of(&mut lib, &file), inks, "on screen: {name}");
        let id = open_in(&worker, file);
        for (index, ink) in inks.into_iter().enumerate() {
            pages.push(PageRef::new(id, index as u32));
            expected.push((name, ink));
        }
    }
    // A second copy of a form page prints the page that the first copy flattened.
    pages.push(pages[2]);
    expected.push(expected[2]);
    printer.begin("Folio print test").unwrap();

    let deadline = Instant::now() + Duration::from_secs(30);
    let (end, _) = print_on_worker(&worker, pages, printer, deadline);
    assert_eq!(end, PrintEnd::Done);
    let printed = printed_pages(&mut lib, &output, deadline);
    for ((name, ink), got) in expected.iter().zip(&printed) {
        assert_eq!(got, ink, "printed: {name}");
    }
    assert_eq!(printed.len(), expected.len());
}
