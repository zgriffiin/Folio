//! Bringing in the form fields of pages that were copied in from another form.
//!
//! PDFium copies a page with its widgets, but a widget's link to its field then points at whatever
//! has the same number in the new PDF, and the form does not list the field. So each widget is
//! copied again here, with its field and the fields above it, and the form lists them.

use super::copy::Copier;
use super::fonts::Fonts;
use super::rename::Names;
use super::{Copies, MAX_DEPTH, failed, form_mut, page_ids, pages_of, resolve, size};
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Pages copied in from another form: the form's bytes, how many pages PDFium finds in it, and for
/// each page its position in the new PDF and its zero-based position in the form.
pub(in crate::engine) struct Copied {
    pub bytes: Vec<u8>,
    pub count: usize,
    pub pages: Vec<(usize, u32)>,
}

/// Makes the fields of the pages in `copied` part of the form of `doc`. The fields of a page whose
/// widgets are not found again, or of a form that cannot be read, stay as they look.
pub(super) fn add_fields(doc: &mut Document, copied: &[Copied]) -> Result<(), String> {
    let mut joined = Joined::new(doc)?;
    for copied in copied {
        let _ = joined.add(doc, copied);
    }
    joined.list(doc)
}

/// What the form of the new PDF gets from the forms that are brought in. It is listed at the end,
/// in one go: hundreds of forms can be combined, and each list is as long as all their fields.
struct Joined {
    /// The pages of the new PDF.
    pages: Vec<ObjectId>,
    names: Names,
    /// The fields brought in at the top of the form.
    fields: Vec<Object>,
    /// Those of the fields brought in that are worked out from others, in order.
    worked_out: Vec<Object>,
    need_looks: bool,
}

impl Joined {
    fn new(doc: &Document) -> Result<Self, String> {
        form(doc).ok_or_else(|| failed("its form is damaged."))?;
        Ok(Self {
            pages: page_ids(doc),
            names: Names::new(root_names(doc)?),
            fields: Vec::new(),
            worked_out: Vec::new(),
            need_looks: false,
        })
    }

    /// Copies the fields of the pages in `copied` to `doc`.
    fn add(&mut self, doc: &mut Document, copied: &Copied) -> Result<(), String> {
        let from = Document::load_mem(&copied.bytes).map_err(failed)?;
        let old_pages = pages_of(&from, copied.count)?;
        let (pages, widgets) = matching((&from, &old_pages), (doc, &self.pages), &copied.pages);
        let form = form(&from).ok_or_else(|| failed("its form is damaged."))?;
        let tree = Tree::of(&from, form, &widgets);
        if tree.roots.is_empty() {
            return Ok(());
        }
        let last = doc.max_id;
        self.names.next_form();
        let ids = self.copy(doc, (&from, form), &tree, pages)?;
        self.names.follow(doc, last)?;
        for widget in widgets.iter().filter(|w| ids.contains_key(&w.id)) {
            put(doc, widget, ids[&widget.id]);
        }
        self.fields
            .extend(tree.roots.iter().map(|root| Object::from(ids[root])));
        let worked_out = form_list(&from, form, b"CO").iter();
        let worked_out = worked_out.filter_map(|f| Some(Object::from(*ids.get(&f.as_reference().ok()?)?)));
        self.worked_out.extend(worked_out);
        self.need_looks |= matches!(form.get(b"NeedAppearances"), Ok(Object::Boolean(true)));
        Ok(())
    }

    /// Copies the fields and widgets of `tree` from the form `form` of `from`, and what they use.
    /// Returns their new numbers.
    fn copy(
        &mut self,
        doc: &mut Document,
        (from, form): (&Document, &Dictionary),
        tree: &Tree,
        pages: HashMap<ObjectId, ObjectId>,
    ) -> Result<HashMap<ObjectId, ObjectId>, String> {
        let ids: HashMap<ObjectId, ObjectId> = tree.kids.keys().map(|&id| (id, doc.new_object_id())).collect();
        let mut copier = Copier::new(from, ids.clone().into_iter().chain(pages).collect());
        let mut fonts = Fonts::default();
        let mut copies = Copies::default();
        for (&id, kids) in &tree.kids {
            let Ok(mut field) = from.get_dictionary(id).cloned() else {
                continue;
            };
            for key in [b"Parent".as_slice(), b"Kids", b"P", b"StructParent"] {
                field.remove(key);
            }
            if !tree.above.contains_key(&id) {
                as_root(&mut field, from, form, (&mut self.names, &mut copies))?;
            }
            field.get(b"DA").map_or(Ok(()), |look| copies.count(from, look))?;
            fonts.bring(&mut field, (from, form), doc, &mut copier);
            let mut field = copier.dictionary(doc, &field);
            if let Some(above) = tree.above.get(&id) {
                field.set("Parent", ids[above]);
            }
            if !kids.is_empty() {
                field.set("Kids", kids.iter().map(|kid| ids[kid].into()).collect::<Vec<Object>>());
            }
            doc.objects.insert(ids[&id], field.into());
        }
        copier.finish(doc);
        Ok(ids)
    }

    /// Lists the fields brought in in the form of `doc`.
    fn list(self, doc: &mut Document) -> Result<(), String> {
        if self.fields.is_empty() {
            return Ok(());
        }
        let here = form(doc).ok_or_else(|| failed("its form is damaged."))?;
        let mut fields = form_list(doc, here, b"Fields").to_vec();
        fields.extend(self.fields);
        let mut worked_out = form_list(doc, here, b"CO").to_vec();
        worked_out.extend(self.worked_out);
        let here = form_mut(doc)?;
        here.set("Fields", fields);
        if !worked_out.is_empty() {
            here.set("CO", worked_out);
        }
        if self.need_looks {
            here.set("NeedAppearances", true);
        }
        // Some viewers show the form's XFA copy instead, which has only its own fields.
        here.remove(b"XFA");
        Ok(())
    }
}

fn form(doc: &Document) -> Option<&Dictionary> {
    resolve(doc, doc.catalog().ok()?.get(b"AcroForm").ok()?)?.as_dict().ok()
}

/// The list `key` of a form.
fn form_list<'a>(doc: &'a Document, form: &'a Dictionary, key: &[u8]) -> &'a [Object] {
    let list = form.get(key).ok().and_then(|l| resolve(doc, l)?.as_array().ok());
    list.map_or(&[], Vec::as_slice)
}

/// A widget in the other form, and its place in the new PDF.
struct Widget {
    id: ObjectId,
    page: ObjectId,
    /// Its place in the page's list of annotations.
    at: usize,
}

/// The pages of `from` in `doc`, whose pages are `new_pages`, and their widgets. `places` holds each page's position in `doc`
/// and in `from`.
fn matching(
    (from, old_pages): (&Document, &[ObjectId]),
    (doc, new_pages): (&Document, &[ObjectId]),
    places: &[(usize, u32)],
) -> (HashMap<ObjectId, ObjectId>, Vec<Widget>) {
    let mut pages = HashMap::new();
    let mut widgets = Vec::new();
    for &(position, index) in places {
        let (Some(&new), Some(&old)) = (new_pages.get(position), old_pages.get(index as usize)) else {
            continue;
        };
        // A page that shows twice has its fields once, on the first.
        if pages.contains_key(&old) {
            continue;
        }
        pages.insert(old, new);
        let (before, now) = (annotations(from, old), annotations(doc, new));
        if before.len() != now.len() {
            continue;
        }
        let both = before.iter().zip(now).enumerate();
        let both = both.filter(|(_, (before, now))| is_widget(from, before) && is_widget(doc, now));
        widgets.extend(both.filter_map(|(at, (before, _))| {
            let id = before.as_reference().ok()?;
            Some(Widget { id, page: new, at })
        }));
    }
    (pages, widgets)
}

fn annotations(doc: &Document, page: ObjectId) -> &[Object] {
    let list = doc.get_dictionary(page).ok().and_then(|p| p.get(b"Annots").ok());
    let list = list.and_then(|l| resolve(doc, l)?.as_array().ok());
    list.map_or(&[], Vec::as_slice)
}

fn is_widget(doc: &Document, annotation: &Object) -> bool {
    let dict = resolve(doc, annotation).and_then(|a| a.as_dict().ok());
    dict.is_some_and(|d| {
        d.get(b"Subtype")
            .and_then(Object::as_name)
            .is_ok_and(|s| s == b"Widget")
    })
}

/// The fields to bring in: the widgets, and the fields above them.
#[derive(Default)]
struct Tree {
    /// The fields and widgets straight under each one.
    kids: BTreeMap<ObjectId, Vec<ObjectId>>,
    above: HashMap<ObjectId, ObjectId>,
    /// The fields at the top, which the form lists.
    roots: Vec<ObjectId>,
}

impl Tree {
    fn of(from: &Document, form: &Dictionary, widgets: &[Widget]) -> Self {
        let listed = form_list(from, form, b"Fields").iter();
        let listed: HashSet<ObjectId> = listed.filter_map(|f| f.as_reference().ok()).collect();
        let mut tree = Self::default();
        for widget in widgets {
            // A widget whose form does not list its field could not be filled in there either.
            if let Some(path) = path(from, widget.id).filter(|p| p.last().is_some_and(|top| listed.contains(top))) {
                tree.add(&path);
            }
        }
        tree
    }

    /// Adds a widget and the fields above it: `path`, from the widget up.
    fn add(&mut self, path: &[ObjectId]) {
        let mut under = None;
        for &id in path {
            let known = self.kids.contains_key(&id);
            let kids = self.kids.entry(id).or_default();
            if let Some(under) = under {
                kids.push(under);
                self.above.insert(under, id);
            }
            if known {
                return;
            }
            under = Some(id);
        }
        self.roots.extend(under);
    }
}

/// A widget and the fields above it, from the widget up. `None` when they loop.
fn path(doc: &Document, widget: ObjectId) -> Option<Vec<ObjectId>> {
    let mut path = vec![widget];
    while path.len() <= MAX_DEPTH {
        let field = doc.get_dictionary(path[path.len() - 1]).ok()?;
        match field.get(b"Parent").and_then(Object::as_reference) {
            Ok(above) => path.push(above),
            Err(_) => return Some(path),
        }
    }
    None
}

/// The names of the fields at the top of a form.
fn root_names(doc: &Document) -> Result<HashSet<String>, String> {
    let fields = form(doc).map_or(&[][..], |form| form_list(doc, form, b"Fields"));
    let dicts = fields.iter().filter_map(|f| resolve(doc, f)?.as_dict().ok());
    let mut copies = Copies::default();
    let names = dicts.filter_map(|field| name(doc, field, &mut copies).transpose());
    names.collect()
}

/// The name of a field, a text that `copies` counts, because fields can share it.
fn name(doc: &Document, field: &Dictionary, copies: &mut Copies) -> Result<Option<String>, String> {
    let Ok(name) = field.get(b"T") else { return Ok(None) };
    copies.count(doc, name)?;
    Ok(resolve(doc, name).and_then(|name| lopdf::decode_text_string(name).ok()))
}

/// Makes `field` stand at the top of another form: with what it takes from its own form, and with
/// a name that is not in `names`, because fields with one name are one field.
fn as_root(
    field: &mut Dictionary,
    from: &Document,
    form: &Dictionary,
    (names, copies): (&mut Names, &mut Copies),
) -> Result<(), String> {
    for key in [b"DA".as_slice(), b"Q"] {
        if let (false, Ok(value)) = (field.has(key), form.get(key)) {
            copies.add(size(value))?;
            field.set(key, value.clone());
        }
    }
    if let Some(own) = name(from, field, copies)?
        && let Some(free) = names.free(own)
    {
        field.set("T", lopdf::text_string(&free));
    }
    Ok(())
}

/// Puts a copied widget on its page, in place of the one PDFium copied.
fn put(doc: &mut Document, widget: &Widget, new: ObjectId) {
    if let Ok(dict) = doc.get_dictionary_mut(new) {
        dict.set("P", widget.page);
    }
    let list = doc.get_dictionary(widget.page).and_then(|p| p.get(b"Annots"));
    let list = match list.and_then(Object::as_reference) {
        Ok(id) => doc.get_object_mut(id),
        Err(_) => doc.get_dictionary_mut(widget.page).and_then(|p| p.get_mut(b"Annots")),
    };
    if let Ok(place) = list.and_then(Object::as_array_mut)
        && let Some(place) = place.get_mut(widget.at)
    {
        *place = new.into();
    }
}
