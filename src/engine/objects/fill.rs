//! Setting the value of a form field.
//!
//! The value belongs to the field, which may be the widget itself or the widget's parent, and
//! which may have widgets on several pages. PDFium's API sets values only on the widget, so the
//! field is found and set here.

use super::{MAX_DEPTH, annots, failed, form_mut, resolve, save};
use crate::engine::form::{Fill, FillValue};
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::{HashMap, HashSet};

/// Sets the field of `fill`'s widget in a PDF of `count` pages. Returns the new PDF and the
/// zero-based pages that show the field. A text or list field loses its look, so the viewer makes
/// a new one.
pub(in crate::engine) fn fill(bytes: &[u8], fill: &Fill, count: usize) -> Result<(Vec<u8>, Vec<u32>), String> {
    let mut doc = Document::load_mem(bytes).map_err(failed)?;
    let pages = doc.get_pages();
    // A damaged page list can be read in two ways; then a page number could name another page.
    if pages.len() != count {
        return Err("The PDF's list of pages is damaged, so its fields cannot be filled in.".into());
    }
    let page = *pages
        .get(&(fill.index + 1))
        .ok_or("The page is no longer in the PDF.")?;
    let widget = widget(&doc, page, fill.annot)?;
    let field = owner(&doc, widget)?;
    let widgets = widgets(&doc, field);
    match &fill.value {
        FillValue::Text(text) => set_text(&mut doc, field, &widgets, lopdf::text_string(text))?,
        FillValue::Choice(label) => {
            let value = export_value(&doc, field, label);
            dict_mut(&mut doc, field)?.remove(b"I");
            set_text(&mut doc, field, &widgets, value)?;
        }
        FillValue::On(on) => set_state(&mut doc, field, &widgets, widget, *on)?,
    }
    // A form that also has an XFA form shows that one in some viewers, without the new value.
    if let Ok(form) = form_mut(&mut doc) {
        form.remove(b"XFA");
    }
    let shown = shown(&doc, &pages, &widgets);
    Ok((save(&mut doc)?, shown))
}

/// The zero-based pages that show one of `widgets`. Pages may share one list of annotations, so
/// each list is read once.
fn shown(doc: &Document, pages: &std::collections::BTreeMap<u32, ObjectId>, widgets: &[ObjectId]) -> Vec<u32> {
    let widgets: HashSet<ObjectId> = widgets.iter().copied().collect();
    let mut lists: HashMap<ObjectId, bool> = HashMap::new();
    let mut shows = |page: ObjectId| {
        let list = doc.get_dictionary(page).ok().and_then(|p| p.get(b"Annots").ok());
        let has = |list: Option<&Object>| annots(doc, list).iter().any(|a| widgets.contains(a));
        match list.and_then(|l| l.as_reference().ok()) {
            Some(id) => *lists.entry(id).or_insert_with(|| has(list)),
            None => has(list),
        }
    };
    pages
        .iter()
        .filter(|(_, id)| shows(**id))
        .map(|(&number, _)| number - 1)
        .collect()
}

fn dict(doc: &Document, id: ObjectId) -> Result<&Dictionary, String> {
    doc.get_dictionary(id).map_err(failed)
}

fn dict_mut(doc: &mut Document, id: ObjectId) -> Result<&mut Dictionary, String> {
    doc.get_dictionary_mut(id).map_err(failed)
}

fn widget(doc: &Document, page: ObjectId, annot: u32) -> Result<ObjectId, String> {
    let dict = dict(doc, page)?;
    let list = dict
        .get(b"Annots")
        .ok()
        .and_then(|a| resolve(doc, a))
        .and_then(|a| a.as_array().ok());
    list.and_then(|list| list.get(annot as usize))
        .and_then(|a| a.as_reference().ok())
        .ok_or_else(|| "This field cannot be filled in.".to_string())
}

/// The field a widget belongs to: the widget itself when it has a name, or else its parent.
fn owner(doc: &Document, widget: ObjectId) -> Result<ObjectId, String> {
    let dict = dict(doc, widget)?;
    if dict.has(b"T") {
        return Ok(widget);
    }
    dict.get(b"Parent")
        .and_then(Object::as_reference)
        .map_err(|_| "This field cannot be filled in.".to_string())
}

/// The widgets of a field: its children, or the field itself when it is its own widget.
fn widgets(doc: &Document, field: ObjectId) -> Vec<ObjectId> {
    let kids = doc.get_dictionary(field).ok().and_then(|d| d.get(b"Kids").ok());
    let kids = kids.and_then(|k| resolve(doc, k)).and_then(|k| k.as_array().ok());
    let Some(kids) = kids else {
        return vec![field];
    };
    kids.iter()
        .filter_map(|k| k.as_reference().ok())
        .filter(|&k| doc.get_dictionary(k).is_ok_and(|d| !d.has(b"T")))
        .collect()
}

/// Sets a text value, and removes the widgets' looks so the viewer draws the new value.
fn set_text(doc: &mut Document, field: ObjectId, widgets: &[ObjectId], value: Object) -> Result<(), String> {
    dict_mut(doc, field)?.set("V", value);
    for &widget in widgets {
        dict_mut(doc, widget)?.remove(b"AP");
    }
    need_appearances(doc)
}

/// Asks other viewers to make the looks of fields that have none.
fn need_appearances(doc: &mut Document) -> Result<(), String> {
    form_mut(doc)?.set("NeedAppearances", true);
    Ok(())
}

/// The value to store for the choice labelled `label`: its export value when the field's
/// choices have one.
fn export_value(doc: &Document, field: ObjectId, label: &str) -> Object {
    let label_object = lopdf::text_string(label);
    let options = doc.get_dictionary(field).ok().and_then(|d| d.get(b"Opt").ok());
    let options = options.and_then(|o| resolve(doc, o)).and_then(|o| o.as_array().ok());
    let pair = options.into_iter().flatten().find_map(|option| {
        let pair = resolve(doc, option)?.as_array().ok()?;
        let shown = lopdf::decode_text_string(pair.get(1)?).ok()?;
        (shown == label).then(|| pair[0].clone())
    });
    pair.unwrap_or(label_object)
}

/// The name of the "on" look of a check box or radio button widget.
fn on_state(doc: &Document, widget: ObjectId) -> Option<Vec<u8>> {
    let looks = doc.get_dictionary(widget).ok()?.get(b"AP").ok()?;
    let normal = resolve(doc, looks)?.as_dict().ok()?.get(b"N").ok()?;
    let normal = resolve(doc, normal)?.as_dict().ok()?;
    normal
        .iter()
        .map(|(name, _)| name)
        .find(|name| name.as_slice() != b"Off")
        .cloned()
}

/// The field flags of a radio button group, and of radio buttons that go on and off together
/// when they share an "on" look.
const RADIO: i64 = 1 << 15;
const IN_UNISON: i64 = 1 << 25;

/// The flags of `field`: its own, or else those it takes from the fields above it.
fn field_flags(doc: &Document, field: ObjectId) -> i64 {
    let mut id = field;
    for _ in 0..MAX_DEPTH {
        let Ok(dict) = doc.get_dictionary(id) else { break };
        let flags = dict.get(b"Ff").ok().and_then(|f| resolve(doc, f));
        if let Some(Ok(flags)) = flags.map(Object::as_i64) {
            return flags;
        }
        match dict.get(b"Parent").and_then(Object::as_reference) {
            Ok(parent) => id = parent,
            Err(_) => break,
        }
    }
    0
}

/// Turns widget `clicked` on (with the others of its field off) or turns the field off. Other
/// widgets with the same "on" look go on too: the boxes of one check box, or radio buttons the
/// form says go on together.
fn set_state(
    doc: &mut Document,
    field: ObjectId,
    widgets: &[ObjectId],
    clicked: ObjectId,
    on: bool,
) -> Result<(), String> {
    let state = match on {
        true => on_state(doc, clicked).ok_or("This box cannot be ticked.")?,
        false => b"Off".to_vec(),
    };
    let flags = field_flags(doc, field);
    let alone = flags & RADIO != 0 && flags & IN_UNISON == 0;
    let looks: Vec<bool> = widgets
        .iter()
        .map(|&w| (w == clicked || !alone) && on_state(doc, w).as_deref() == Some(&state))
        .collect();
    dict_mut(doc, field)?.set("V", Object::Name(state.clone()));
    for (&widget, has_look) in widgets.iter().zip(looks) {
        let shown = if on && has_look { state.clone() } else { b"Off".to_vec() };
        dict_mut(doc, widget)?.set("AS", Object::Name(shown));
    }
    Ok(())
}
