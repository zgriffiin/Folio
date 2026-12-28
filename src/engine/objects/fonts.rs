//! The fonts that form fields are typed in. A field names its font, and the form lists the fonts by
//! name, so a field copied into another form needs its font listed there, under a name that is free.

use super::copy::Copier;
use super::resources::unescaped;
use super::{form_mut, resolve};
use lopdf::{Dictionary, Document, Object};
use std::collections::HashMap;

/// The name each font of the other form has in the new one.
#[derive(Default)]
pub(super) struct Fonts(HashMap<Vec<u8>, Vec<u8>>);

impl Fonts {
    /// Lists the fonts that `field`, a field of the form `form` of `from`, names in the form of
    /// `doc`, and changes the names in `field` where they were taken.
    pub(super) fn bring(
        &mut self,
        field: &mut Dictionary,
        (from, form): (&Document, &Dictionary),
        doc: &mut Document,
        copier: &mut Copier<'_>,
    ) {
        let look = field.get(b"DA").ok().and_then(|da| resolve(from, da)?.as_str().ok());
        let Some(look) = look.map(<[u8]>::to_vec) else { return };
        let mut new = Vec::with_capacity(look.len());
        let mut rest = look.as_slice();
        while let Some(slash) = rest.iter().position(|&b| b == b'/') {
            let after = &rest[slash + 1..];
            let end = after
                .iter()
                .position(|b| !b.is_ascii_graphic() || b"()<>[]{}/%".contains(b));
            let (name, more) = after.split_at(end.unwrap_or(after.len()));
            new.extend(&rest[..=slash]);
            let known = unescaped(name);
            let named = self.0.entry(known.clone()).or_insert_with(|| {
                font(from, form, &known).map_or(known.clone(), |font| add(doc, &known, (from, font), copier))
            });
            new.extend(if *named == known { name } else { named });
            rest = more;
        }
        new.extend(rest);
        field.set("DA", Object::string_literal(new));
    }
}

/// The font `name` of a form.
fn font<'a>(doc: &'a Document, form: &'a Dictionary, name: &[u8]) -> Option<&'a Dictionary> {
    let resources = resolve(doc, form.get(b"DR").ok()?)?.as_dict().ok()?;
    let fonts = resolve(doc, resources.get(b"Font").ok()?)?.as_dict().ok()?;
    resolve(doc, fonts.get(name).ok()?)?.as_dict().ok()
}

/// Lists `font` in the form of `doc`, as `name` when that is free or is the same font there.
/// Returns its name.
fn add(
    doc: &mut Document,
    name: &[u8],
    (from, font_there): (&Document, &Dictionary),
    copier: &mut Copier<'_>,
) -> Vec<u8> {
    // Only what is needed of the form, whose list of fields can be long.
    let Ok(fonts_here) = form_mut(doc).map(|form| form.get(b"DR").ok().cloned()) else {
        return name.to_vec();
    };
    let form: Dictionary = fonts_here.into_iter().map(|dr| (b"DR".to_vec(), dr)).collect();
    let taken = |name: &[u8]| font(doc, &form, name);
    if taken(name).is_some_and(|here| is_same((doc, here), (from, font_there))) {
        return name.to_vec();
    }
    let mut free = name.to_vec();
    let mut n = 1;
    while taken(&free).is_some() {
        free = format!("Folio{n}").into_bytes();
        n += 1;
    }
    let part = |dict: &Dictionary, key: &[u8]| -> Dictionary {
        let part = dict.get(key).ok().and_then(|p| resolve(doc, p)?.as_dict().ok());
        part.cloned().unwrap_or_default()
    };
    let mut resources = part(&form, b"DR");
    let mut fonts = part(&resources, b"Font");
    let copy = copier.dictionary(doc, font_there);
    fonts.set(free.clone(), copy);
    resources.set("Font", fonts);
    if let Ok(form) = form_mut(doc) {
        form.set("DR", resources);
    }
    free
}

/// Whether two fonts are the same one of the fonts every viewer has.
fn is_same((a_doc, a): (&Document, &Dictionary), (b_doc, b): (&Document, &Dictionary)) -> bool {
    let value =
        |doc: &Document, dict: &Dictionary, key: &[u8]| dict.get(key).ok().and_then(|v| resolve(doc, v)).cloned();
    let same = |key: &[u8]| value(a_doc, a, key) == value(b_doc, b, key);
    !a.has(b"FontDescriptor") && !b.has(b"FontDescriptor") && same(b"BaseFont") && same(b"Encoding")
}
