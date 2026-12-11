//! A PDF form for tests that fill in fields.

use super::raw_pdf::{raw_pdf, stream};
use super::{start, test_folder, wait_for};
use egui::Rect;
use egui::accesskit::Toggled;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use folio::app::App;
use folio::doc::{PageRef, SourceId};
use folio::engine::{FieldKind, Library};
use std::path::PathBuf;

/// Two letter pages. Page 1 has, in this order: a text field, a check box whose "on" look is
/// not called "Yes", two radio buttons of one group, the first widget of a text field whose
/// second widget is on page 2, a drop-down list whose choices have export values, and a place
/// for a signature.
pub fn form_pdf() -> Vec<u8> {
    let on = stream("/Type /XObject /Subtype /Form /BBox [0 0 18 18]", b"0 g 0 0 18 18 re f");
    let off = stream("/Type /XObject /Subtype /Form /BBox [0 0 18 18]", b"");
    raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R 6 0 R 7 0 R 10 0 R 13 0 R 14 0 R] \
          /DA (/Helv 12 Tf 0 g) /DR << /Font << /Helv << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> >> >>",
        b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 612 792] >>",
        b"<< /Type /Page /Parent 2 0 R /Annots [5 0 R 6 0 R 8 0 R 9 0 R 11 0 R 13 0 R 14 0 R] >>",
        b"<< /Type /Page /Parent 2 0 R /Annots [12 0 R] >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /F 4 /P 3 0 R /Rect [72 700 300 724] >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Btn /T (agree) /V /Off /AS /Off /F 4 /P 3 0 R \
          /Rect [72 650 90 668] /AP << /N << /On 15 0 R /Off 16 0 R >> >> >>",
        b"<< /FT /Btn /Ff 49152 /T (choice) /V /A /Kids [8 0 R 9 0 R] >>",
        b"<< /Type /Annot /Subtype /Widget /Parent 7 0 R /F 4 /P 3 0 R /Rect [72 600 90 618] /AS /A \
          /AP << /N << /A 15 0 R /Off 16 0 R >> >> >>",
        b"<< /Type /Annot /Subtype /Widget /Parent 7 0 R /F 4 /P 3 0 R /Rect [120 600 138 618] /AS /Off \
          /AP << /N << /B 15 0 R /Off 16 0 R >> >> >>",
        b"<< /FT /Tx /T (city) /Kids [11 0 R 12 0 R] >>",
        b"<< /Type /Annot /Subtype /Widget /Parent 10 0 R /F 4 /P 3 0 R /Rect [72 550 300 574] >>",
        b"<< /Type /Annot /Subtype /Widget /Parent 10 0 R /F 4 /P 4 0 R /Rect [72 700 300 724] >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Ch /Ff 131072 /T (color) /Opt [[(r) (Red)] [(g) (Green)]] /V (r) \
          /F 4 /P 3 0 R /Rect [72 500 200 520] >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Sig /T (sig) /F 4 /P 3 0 R /Rect [72 100 300 140] >>",
        &on,
        &off,
    ])
}

/// Whether a render of page `page` at 1 pixel per point has ink in `rect` (points from the top
/// left).
pub fn has_ink(lib: &Library, page: PageRef, rect: Rect) -> bool {
    let bitmap = lib.render(page, 612).unwrap();
    let (x0, y0, x1, y1) = (
        rect.min.x as usize,
        rect.min.y as usize,
        rect.max.x as usize,
        rect.max.y as usize,
    );
    (y0..y1).any(|y| (x0..x1).any(|x| bitmap.rgba[(y * bitmap.width + x) * 4] < 128))
}

/// (name, kind, value, on) of each field of a page.
pub type Summary = (String, FieldKind, String, bool);

/// The fields of page `index` of `source`, as `Summary`s.
pub fn summary(lib: &Library, source: SourceId, index: u32) -> Vec<Summary> {
    let fields = lib.fields(source, index).unwrap();
    fields.into_iter().map(|f| (f.name, f.kind, f.value, f.on)).collect()
}

/// Writes the form to `form.pdf` in a folder of its own, and returns the path.
pub fn write_form(test: &str) -> PathBuf {
    let path = test_folder("folio-e2e", test).join("form.pdf");
    std::fs::write(&path, form_pdf()).unwrap();
    path
}

/// Opens the test form and waits until the fields of its first page are shown.
pub fn open(test: &str) -> (Harness<'static, App>, PathBuf) {
    let path = write_form(test);
    let mut harness = start(vec![path.clone()]);
    wait_for(&mut harness, "Field name");
    (harness, path)
}

pub fn is_on(harness: &Harness<'_, App>, label: &str) -> bool {
    harness.get_by_label(label).accesskit_node().toggled() == Some(Toggled::True)
}

/// Writes broken.pdf: a form of many pages with a check box "agree", so the worker is still at a
/// tick when the next key is handled. When `broken`, its list of pages names a page that is not
/// in the file, so a tick cannot be put in.
pub fn slow_form(test: &str, broken: bool) -> PathBuf {
    let path = test_folder("folio-e2e-forms", test).join("broken.pdf");
    let pages = 6000;
    let kids: Vec<String> = (0..pages).map(|i| format!("{} 0 R", i + 5)).collect();
    let missing = if broken { "99999 0 R" } else { "" };
    let list = format!(
        "<< /Type /Pages /Kids [{} {missing}] /Count {pages} /MediaBox [0 0 612 792] >>",
        kids.join(" ")
    );
    let look = stream("/Type /XObject /Subtype /Form /BBox [0 0 20 20]", b"0 g 0 0 20 20 re f");
    let mut objects: Vec<&[u8]> = vec![
        b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [3 0 R] >> >>",
        list.as_bytes(),
        b"<< /Type /Annot /Subtype /Widget /FT /Btn /T (agree) /F 4 /P 5 0 R /Rect [72 700 92 720] \
          /AP << /N << /Yes 4 0 R /Off 4 0 R >> >> >>",
        &look,
        b"<< /Type /Page /Parent 2 0 R /Annots [3 0 R] >>",
    ];
    objects.extend(std::iter::repeat_n(
        b"<< /Type /Page /Parent 2 0 R >>".as_slice(),
        pages - 1,
    ));
    std::fs::write(&path, raw_pdf(&objects)).unwrap();
    path
}
