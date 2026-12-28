//! Form fields: reading the fields of a page, and filling one in.
//!
//! Filling a field does not change the loaded source PDF. It makes a changed copy, which the
//! app swaps in for the source with `doc::Edit::Swap`, so undo works like for any other change.

use super::text::ToShown;
use super::{Library, Opened, describe, objects};
use crate::doc::SourceId;
use eframe::egui::Rect;
use pdfium_render::prelude::*;

/// What kind of field a widget belongs to, and what the user can do with it.
#[derive(Clone, Debug, PartialEq)]
pub enum FieldKind {
    Text {
        multiline: bool,
        password: bool,
    },
    /// A check box: on or off.
    Check,
    /// One button of a group, of which one is on.
    Radio,
    /// A drop-down list, or a list box (`list`), with the labels of its choices.
    Choice {
        options: Vec<String>,
        list: bool,
    },
    /// A place for a signature.
    Signature,
}

/// One widget of a form field on a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// The widget's position in the page's list of annotations.
    pub annot: u32,
    /// The field's full name.
    pub name: String,
    pub kind: FieldKind,
    /// Points from the top-left corner of the page as shown, before any extra rotation.
    pub rect: Rect,
    /// The text of a text field, or the chosen label of a list.
    pub value: String,
    /// A check box or radio button that is on.
    pub on: bool,
    pub read_only: bool,
}

/// A new value for the field of widget `annot` on page `index`.
#[derive(Clone, Debug, PartialEq)]
pub struct Fill {
    pub index: u32,
    pub annot: u32,
    pub value: FillValue,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FillValue {
    Text(String),
    /// Turns a check box on or off, or turns this radio button on.
    On(bool),
    /// Chooses the choice with this label.
    Choice(String),
}

/// A change that makes a changed copy of a source PDF.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Fill(Fill),
    Stamp(super::stamp::Stamp),
    Markup(super::markup::MarkupChange),
}

impl Library {
    /// A changed copy of source `source`, loaded as a new source.
    pub fn change(&mut self, source: SourceId, change: &Change) -> Result<Opened, String> {
        let opened = match change {
            Change::Fill(fill) => self.fill(source, fill)?,
            Change::Stamp(stamp) => self.stamp(source, stamp)?,
            // It passes on the mark itself.
            Change::Markup(change) => return self.change_markups(source, change),
        };
        self.pass_mark(source, opened.id);
        self.copies.insert(opened.id);
        Ok(opened)
    }

    /// The form fields on a page, in the order of the page's annotations. Hidden widgets and
    /// push buttons are left out.
    pub fn fields(&self, source: SourceId, index: u32) -> Result<Vec<Field>, String> {
        let page_index = PdfPageIndex::try_from(index).map_err(|_| "Page index is too large.")?;
        let page = self.source(source)?.pages().get(page_index).map_err(|e| describe(&e))?;
        let to_shown = ToShown::of(&page)?;
        let mut fields = Vec::new();
        for (annot, annotation) in page.annotations().iter().enumerate() {
            if annotation.is_hidden() {
                continue;
            }
            let (Some(field), Ok(bounds)) = (annotation.as_form_field(), annotation.bounds()) else {
                continue;
            };
            let Some(kind) = kind(field) else { continue };
            fields.push(Field {
                annot: annot as u32,
                name: field.name().unwrap_or_default(),
                rect: to_shown.rect(bounds),
                value: value(field),
                on: field
                    .appearance_stream()
                    .is_some_and(|s| s.trim_start_matches('/') != "Off"),
                // The PDF standard asks viewers not to keep what is typed in a password field,
                // so it cannot be filled in for a save.
                read_only: field.is_read_only() || matches!(kind, FieldKind::Text { password: true, .. }),
                kind,
            });
        }
        Ok(fields)
    }

    /// A copy of source `source` with one field filled in, loaded as a new source. The pages
    /// that show the field are drawn once, so PDFium makes the field's new look, which a save
    /// then keeps.
    pub fn fill(&mut self, source: SourceId, fill: &Fill) -> Result<Opened, String> {
        let doc = self.source(source)?;
        let count = doc.pages().len() as usize;
        let bytes = doc.save_to_bytes().map_err(|e| describe(&e))?;
        let (bytes, pages) = objects::fill(&bytes, fill, count)?;
        let opened = self.open_bytes(bytes)?;
        for index in pages {
            let page = self.pdf_page(crate::doc::PageRef::new(opened.id, index))?;
            super::print::draw_looks(&page)?;
        }
        // The new looks are in PDFium's PDF only.
        if let Some(loaded) = self.docs.get_mut(&opened.id) {
            loaded.added_to = true;
        }
        Ok(opened)
    }
}

fn kind(field: &PdfFormField<'_>) -> Option<FieldKind> {
    let choice = |options: &PdfFormFieldOptions<'_>, list| FieldKind::Choice {
        options: options.iter().filter_map(|o| o.label().cloned()).collect(),
        list,
    };
    Some(match field.field_type() {
        PdfFormFieldType::Text => {
            let text = field.as_text_field()?;
            FieldKind::Text {
                multiline: text.is_multiline(),
                password: text.is_password(),
            }
        }
        PdfFormFieldType::Checkbox => FieldKind::Check,
        PdfFormFieldType::RadioButton => FieldKind::Radio,
        PdfFormFieldType::ComboBox => choice(field.as_combo_box_field()?.options(), false),
        PdfFormFieldType::ListBox => choice(field.as_list_box_field()?.options(), true),
        PdfFormFieldType::Signature => FieldKind::Signature,
        PdfFormFieldType::PushButton | PdfFormFieldType::Unknown => return None,
    })
}

fn value(field: &PdfFormField<'_>) -> String {
    let chosen =
        |options: &PdfFormFieldOptions<'_>| options.iter().find(|o| o.is_set()).and_then(|o| o.label().cloned());
    let value = match field.field_type() {
        PdfFormFieldType::Text => field.as_text_field().and_then(|f| f.value()),
        PdfFormFieldType::ComboBox => field
            .as_combo_box_field()
            .and_then(|f| chosen(f.options()).or(f.value())),
        PdfFormFieldType::ListBox => field
            .as_list_box_field()
            .and_then(|f| chosen(f.options()).or(f.value())),
        _ => None,
    };
    value.unwrap_or_default()
}
