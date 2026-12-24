//! Building a new PDF. Only what the chosen pages use is copied, so pages
//! that were left out are not hidden inside the new file.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use fares_core::{Result, ToolError};
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId};

use crate::{is_pdf, other, picture, Page};

/// Nesting in files that is taken for a loop.
const DEEP: usize = 60;
const INHERITED: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

enum File {
    Unused,
    Pdf { doc: Document, pages: Vec<ObjectId> },
    Image(PathBuf),
}

/// The files that chosen pages come from.
pub struct Files {
    files: Vec<File>,
    paths: Vec<PathBuf>,
}

fn failed(e: lopdf::Error) -> ToolError {
    other(format!("Cannot read this PDF: {e}"))
}

impl Files {
    pub fn load(paths: &[PathBuf], pages: &[Page]) -> Result<Self> {
        let used: HashSet<usize> = pages.iter().map(|p| p.source).collect();
        let load = |(i, path): (usize, &PathBuf)| {
            if !used.contains(&i) {
                return Ok(File::Unused);
            }
            if !is_pdf(path) {
                return Ok(File::Image(path.clone()));
            }
            let doc = Document::load(path).map_err(failed)?;
            if doc.trailer.has(b"Encrypt") || doc.was_encrypted() {
                return Err(other("This PDF is protected against changes"));
            }
            let pages = doc.get_pages().into_values().collect();
            Ok(File::Pdf { doc, pages })
        };
        let files = paths.iter().enumerate().map(load).collect::<Result<_>>()?;
        Ok(Self { files, paths: paths.to_vec() })
    }

    pub fn write(&self, pages: &[Page], output: &Path) -> Result<()> {
        if pages.is_empty() {
            return Err(ToolError::InvalidInput("no pages".into()));
        }
        let same = |p: &PathBuf| matches!((p.canonicalize(), output.canonicalize()), (Ok(a), Ok(b)) if a == b);
        if self.paths.iter().any(same) {
            return Err(ToolError::InvalidInput("output would overwrite an open file".into()));
        }
        let mut doc = self.build(pages)?;
        let folder = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let part = folder.join(format!("fares-writing-{}.pdf", std::process::id()));
        let mut write = || -> Result<()> {
            let mut file = std::io::BufWriter::new(std::fs::File::create(&part)?);
            doc.save_modern(&mut file).map_err(|e| other(format!("Cannot write the PDF: {e}")))?;
            file.into_inner().map_err(|e| e.into_error())?.sync_all()?;
            // Better no file than a broken one.
            let count = Document::load(&part).map(|d| d.get_pages().len()).map_err(failed)?;
            if count != pages.len() {
                return Err(other("The new PDF is not complete"));
            }
            std::fs::rename(&part, output)?;
            Ok(())
        };
        let result = write();
        if result.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        result
    }

    fn build(&self, wanted: &[Page]) -> Result<Document> {
        let mut out = Document::with_version("1.5");
        let tree = out.new_object_id();
        let mut kids: Vec<Option<ObjectId>> = vec![None; wanted.len()];
        let mut catalogs = vec![];
        let mut info = None;
        // In the order in which they appear.
        let mut order: Vec<usize> = vec![];
        for p in wanted {
            if !order.contains(&p.source) {
                order.push(p.source);
            }
        }
        for &source in &order {
            let mine = wanted.iter().enumerate().filter(|(_, p)| p.source == source);
            match self.files.get(source) {
                Some(File::Image(path)) => {
                    let page = picture::add(&mut out, path)?;
                    for (i, p) in mine {
                        kids[i] = Some(add_page(&mut out, page.clone(), p.turns, tree));
                    }
                }
                Some(File::Pdf { doc, pages }) => {
                    if doc.version > out.version {
                        out.version = doc.version.clone();
                    }
                    let mine: Vec<_> = mine.collect();
                    let chosen: HashSet<ObjectId> =
                        mine.iter().filter_map(|(_, p)| pages.get(p.page).copied()).collect();
                    let partial = chosen.len() < pages.len();
                    let mut copy = Copy::new(doc, &chosen, out.max_id);
                    for &(i, p) in &mine {
                        let id = *pages.get(p.page).ok_or_else(|| other("There is no such page"))?;
                        let page = copy.dictionary(whole_page(doc, id)?);
                        let new = copy.renamed(id);
                        // The same page twice needs two objects.
                        kids[i] = Some(if kids.contains(&Some(new)) {
                            copy.finish(&mut out);
                            add_page(&mut out, page, p.turns, tree)
                        } else {
                            out.objects.insert(new, turned(page, p.turns, tree).into());
                            new
                        });
                    }
                    let mut catalog = doc.catalog().map_err(failed)?.clone();
                    // About the order or all of the pages, which changed.
                    for key in [&b"PageLabels"[..], b"Perms", b"Pages"] {
                        catalog.remove(key);
                    }
                    if partial || order.len() > 1 {
                        for key in [&b"StructTreeRoot"[..], b"MarkInfo", b"OpenAction", b"Threads"] {
                            catalog.remove(key);
                        }
                    }
                    let catalog = copy.dictionary(catalog);
                    if order.len() == 1 {
                        info = doc.trailer.get(b"Info").ok().map(|i| copy.object(i.clone()));
                    }
                    copy.finish(&mut out);
                    catalogs.push((catalog, partial, mine.iter().filter_map(|&(i, _)| kids[i]).collect::<Vec<_>>()));
                }
                _ => return Err(other("There is no such file")),
            }
        }
        let kids: Vec<ObjectId> = kids.into_iter().flatten().collect();
        let list: Vec<Object> = kids.iter().map(|&id| id.into()).collect();
        out.objects.insert(
            tree,
            dictionary! { "Type" => "Pages", "Count" => list.len() as i64, "Kids" => list }.into(),
        );

        let mut links = Links { pages: kids.iter().copied().collect(), names: HashMap::new(), partial: false };
        let mut bookmarks = vec![];
        let mut fields: Vec<Object> = vec![];
        let mut form: Option<Dictionary> = None;
        let mut names_used = HashSet::new();
        let mut root = None;
        // Every page belongs to one file, but names can mean other pages in
        // each file. So files are finished one by one.
        for (n, (mut catalog, partial, own)) in catalogs.into_iter().enumerate() {
            links.names = named_places(&out, &catalog);
            links.partial = partial;
            let live = fix_annotations(&mut out, &own, &links);
            if let Some(first) = resolved(&out, catalog.get(b"Outlines").ok()).and_then(|o| o.as_dict().ok()?.get(b"First").ok()?.as_reference().ok()) {
                bookmarks.extend(keep_bookmarks(&mut out, first, &links, &mut HashSet::new(), 0));
            }
            if let Some(f) = resolved(&out, catalog.get(b"AcroForm").ok()).and_then(|f| f.as_dict().ok()).cloned() {
                let all = resolved(&out, f.get(b"Fields").ok()).and_then(|a| a.as_array().ok()).cloned();
                let mut kept = keep_fields(&mut out, all.unwrap_or_default(), &live, partial, 0);
                name_apart(&mut out, &mut kept, &mut names_used, n);
                fields.extend(kept);
                form = Some(match form {
                    None => f,
                    Some(first) => join_forms(&out, first, &f),
                });
            }
            if root.is_none() {
                if partial || order.len() > 1 {
                    catalog.remove(b"Dests");
                    if let Some(mut names) = resolved(&out, catalog.get(b"Names").ok()).and_then(|o| o.as_dict().ok()).cloned() {
                        names.remove(b"Dests");
                        catalog.set("Names", names);
                    }
                }
                root = Some(catalog);
            }
        }
        let mut root = root.unwrap_or_else(|| dictionary! { "Type" => "Catalog" });
        root.set("Pages", tree);
        root.remove(b"Outlines");
        root.remove(b"AcroForm");
        if !bookmarks.is_empty() {
            let id = out.new_object_id();
            let mut dict = dictionary! { "Type" => "Outlines" };
            adopt(&mut out, &mut dict, id, &bookmarks, true);
            out.objects.insert(id, dict.into());
            root.set("Outlines", id);
        }
        if let (Some(mut form), false) = (form, fields.is_empty()) {
            form.set("Fields", fields);
            // Signatures are not valid for a changed file.
            form.remove(b"SigFlags");
            form.remove(b"XFA");
            root.set("AcroForm", form);
        }
        let root = out.add_object(root);
        out.trailer.set("Root", root);
        if let Some(info) = info {
            out.trailer.set("Info", info);
        }
        out.prune_objects();
        Ok(out)
    }
}

fn turned(mut page: Dictionary, turns: u8, tree: ObjectId) -> Dictionary {
    let now = page.get(b"Rotate").and_then(Object::as_float).unwrap_or(0.0) as i64;
    page.set("Rotate", (now + turns as i64 * 90).rem_euclid(360));
    page.set("Parent", tree);
    page
}

fn add_page(out: &mut Document, page: Dictionary, turns: u8, tree: ObjectId) -> ObjectId {
    out.add_object(turned(page, turns, tree))
}

/// The page with everything it takes from the groups it is in.
fn whole_page(doc: &Document, id: ObjectId) -> Result<Dictionary> {
    let mut page = doc.get_dictionary(id).map_err(failed)?.clone();
    let mut parent = page.get(b"Parent").and_then(Object::as_reference).ok();
    page.remove(b"Parent");
    for _ in 0..DEEP {
        let Some(group) = parent.and_then(|p| doc.get_dictionary(p).ok()) else { break };
        for key in INHERITED {
            if let (false, Ok(value)) = (page.has(key), group.get(key)) {
                page.set(key, value.clone());
            }
        }
        parent = group.get(b"Parent").and_then(Object::as_reference).ok();
    }
    if let Some(turn) = resolved(doc, page.get(b"Rotate").ok()).cloned() {
        page.set("Rotate", turn);
    }
    if !page.has(b"MediaBox") {
        page.set("MediaBox", vec![0.into(), 0.into(), 612.into(), 792.into()]);
    }
    Ok(page)
}

fn resolved<'a>(doc: &'a Document, object: Option<&'a Object>) -> Option<&'a Object> {
    doc.dereference(object?).ok().map(|(_, o)| o)
}

// ------------------------------------------------------------------- copying

/// Copies objects from one file under new numbers. References to pages that
/// are left out, or to nothing, become null.
struct Copy<'a> {
    doc: &'a Document,
    pages: &'a HashSet<ObjectId>,
    offset: u32,
    waiting: Vec<ObjectId>,
    done: HashSet<ObjectId>,
    objects: BTreeMap<ObjectId, Object>,
}

impl<'a> Copy<'a> {
    fn new(doc: &'a Document, pages: &'a HashSet<ObjectId>, offset: u32) -> Self {
        Self { doc, pages, offset, waiting: vec![], done: HashSet::new(), objects: BTreeMap::new() }
    }

    fn renamed(&self, id: ObjectId) -> ObjectId {
        (id.0 + self.offset, id.1)
    }

    fn dictionary(&mut self, mut d: Dictionary) -> Dictionary {
        d.iter_mut().for_each(|(_, v)| self.rename(v));
        d
    }

    fn object(&mut self, mut o: Object) -> Object {
        self.rename(&mut o);
        o
    }

    fn rename(&mut self, object: &mut Object) {
        match object {
            Object::Reference(id) => {
                let target = self.doc.objects.get(id);
                let kind = target.and_then(|t| t.as_dict().ok()).and_then(|d| d.get_type().ok());
                let page = matches!(kind, Some(b"Page" | b"Pages"));
                if self.pages.contains(id) {
                    *id = self.renamed(*id);
                } else if target.is_none() || page {
                    *object = Object::Null;
                } else {
                    self.waiting.push(*id);
                    *id = self.renamed(*id);
                }
            }
            Object::Array(a) => a.iter_mut().for_each(|o| self.rename(o)),
            Object::Dictionary(d) => d.iter_mut().for_each(|(_, o)| self.rename(o)),
            Object::Stream(s) => s.dict.iter_mut().for_each(|(_, o)| self.rename(o)),
            _ => {}
        }
    }

    /// Copy everything that was mentioned so far.
    fn finish(&mut self, out: &mut Document) {
        while let Some(id) = self.waiting.pop() {
            if self.done.insert(id) {
                if let Some(o) = self.doc.objects.get(&id) {
                    let o = self.object(o.clone());
                    self.objects.insert(self.renamed(id), o);
                }
            }
        }
        out.objects.append(&mut self.objects);
        let last = self.doc.objects.keys().last().map_or(0, |k| k.0);
        out.max_id = out.max_id.max(self.offset + last);
    }
}

// ----------------------------------------------------- links, bookmarks, forms

struct Links {
    pages: HashSet<ObjectId>,
    /// Places by name, as used by links
    names: HashMap<Vec<u8>, Object>,
    /// Pages of this file were left out.
    partial: bool,
}

fn named_places(doc: &Document, catalog: &Dictionary) -> HashMap<Vec<u8>, Object> {
    let mut all = HashMap::new();
    let mut add = |name: &[u8], place: &Object| {
        let place = match resolved(doc, Some(place)) {
            Some(Object::Dictionary(d)) => resolved(doc, d.get(b"D").ok()),
            o => o,
        };
        if let Some(p @ Object::Array(_)) = place {
            all.insert(name.to_vec(), p.clone());
        }
    };
    if let Some(Object::Dictionary(d)) = resolved(doc, catalog.get(b"Dests").ok()) {
        d.iter().for_each(|(k, v)| add(k, v));
    }
    let names = resolved(doc, catalog.get(b"Names").ok()).and_then(|n| n.as_dict().ok());
    let mut waiting: Vec<(&Object, usize)> = names.and_then(|n| n.get(b"Dests").ok()).map(|o| (o, 0)).into_iter().collect();
    while let Some((node, depth)) = waiting.pop() {
        let Some(Object::Dictionary(d)) = resolved(doc, Some(node)) else { continue };
        if let Some(Object::Array(pairs)) = resolved(doc, d.get(b"Names").ok()) {
            for pair in pairs.chunks_exact(2) {
                if let Some(Object::String(name, _)) = resolved(doc, Some(&pair[0])) {
                    add(name, &pair[1]);
                }
            }
        }
        if let (Some(Object::Array(kids)), true) = (resolved(doc, d.get(b"Kids").ok()), depth < DEEP) {
            waiting.extend(kids.iter().map(|k| (k, depth + 1)));
        }
    }
    all
}

enum Target {
    /// Not a link to a page
    None,
    Gone,
    Place(Object),
}

/// Where a link or bookmark goes.
fn target(doc: &Document, dict: &Dictionary, links: &Links) -> Target {
    let action = resolved(doc, dict.get(b"A").ok()).and_then(|a| a.as_dict().ok());
    let place = match (dict.get(b"Dest"), action) {
        (Ok(d), _) => Some(d),
        (_, Some(a)) if a.get(b"S").and_then(Object::as_name).is_ok_and(|s| s == b"GoTo") => a.get(b"D").ok(),
        _ => return Target::None,
    };
    let place = match resolved(doc, place) {
        Some(Object::String(name, _) | Object::Name(name)) => links.names.get(name),
        o => o,
    };
    let page = place.and_then(|p| p.as_array().ok()?.first()?.as_reference().ok());
    match (place, page) {
        (Some(p), Some(page)) if links.pages.contains(&page) => Target::Place(p.clone()),
        _ => Target::Gone,
    }
}

/// Point links at pages instead of names. Returns the annotations in use.
fn fix_annotations(doc: &mut Document, pages: &[ObjectId], links: &Links) -> HashSet<ObjectId> {
    let mut live = HashSet::new();
    for &page in pages {
        let list = doc.get_dictionary(page).ok().and_then(|p| resolved(doc, p.get(b"Annots").ok()));
        let Some(Object::Array(list)) = list.cloned() else { continue };
        for id in list.iter().filter_map(|a| a.as_reference().ok()) {
            live.insert(id);
            let Ok(dict) = doc.get_dictionary(id) else { continue };
            if let Target::Place(place) = target(doc, dict, links) {
                if let Ok(dict) = doc.get_dictionary_mut(id) {
                    dict.remove(b"A");
                    dict.set("Dest", place);
                }
            }
        }
    }
    live
}

/// The bookmarks from `first` on that still lead somewhere.
fn keep_bookmarks(
    doc: &mut Document,
    first: ObjectId,
    links: &Links,
    seen: &mut HashSet<ObjectId>,
    depth: usize,
) -> Vec<ObjectId> {
    let (mut kept, mut next) = (vec![], Some(first));
    while let Some(id) = next.filter(|&id| depth < DEEP && seen.insert(id)) {
        let Ok(mut dict) = doc.get_dictionary(id).cloned() else { break };
        let reference = |key: &[u8]| dict.get(key).and_then(Object::as_reference).ok();
        next = reference(b"Next");
        let below = reference(b"First").map_or(vec![], |f| keep_bookmarks(doc, f, links, seen, depth + 1));
        let keep = match target(doc, &dict, links) {
            Target::Place(place) => {
                dict.remove(b"A");
                dict.set("Dest", place);
                true
            }
            Target::Gone => {
                dict.remove(b"A");
                dict.remove(b"Dest");
                !below.is_empty()
            }
            Target::None => !below.is_empty() || !links.partial,
        };
        dict.remove(b"SE");
        if keep {
            let open = dict.get(b"Count").and_then(Object::as_i64).is_ok_and(|c| c > 0);
            adopt(doc, &mut dict, id, &below, open);
            doc.objects.insert(id, dict.into());
            kept.push(id);
        }
    }
    kept
}

/// Make `children` the bookmarks below `parent`.
fn adopt(doc: &mut Document, parent: &mut Dictionary, id: ObjectId, children: &[ObjectId], open: bool) {
    let (Some(&first), Some(&last)) = (children.first(), children.last()) else {
        for key in [&b"First"[..], b"Last", b"Count"] {
            parent.remove(key);
        }
        return;
    };
    let mut shown = 0;
    for (i, child) in children.iter().enumerate() {
        let Ok(d) = doc.get_dictionary_mut(*child) else { continue };
        d.set("Parent", id);
        for (key, other) in [("Prev", i.checked_sub(1)), ("Next", Some(i + 1))] {
            match other.and_then(|o| children.get(o)) {
                Some(&o) => d.set(key, o),
                None => drop(d.remove(key.as_bytes())),
            }
        }
        shown += 1 + d.get(b"Count").and_then(Object::as_i64).unwrap_or(0).max(0);
    }
    parent.set("First", first);
    parent.set("Last", last);
    parent.set("Count", if open { shown } else { -shown });
}

/// Form fields that are still on a page.
fn keep_fields(
    doc: &mut Document,
    fields: Vec<Object>,
    live: &HashSet<ObjectId>,
    partial: bool,
    depth: usize,
) -> Vec<Object> {
    let mut keep = |field: &Object| {
        let Ok(id) = field.as_reference() else { return false };
        let kids = doc.get_dictionary(id).ok().and_then(|d| resolved(doc, d.get(b"Kids").ok()));
        let Some(Object::Array(kids)) = kids.cloned() else { return live.contains(&id) || !partial };
        if depth >= DEEP {
            return false;
        }
        let kept = keep_fields(doc, kids, live, partial, depth + 1);
        let any = !kept.is_empty();
        if let Ok(d) = doc.get_dictionary_mut(id) {
            d.set("Kids", kept);
        }
        any
    };
    fields.into_iter().filter(|f| keep(f)).collect()
}

/// Fields with the same name share what is typed. Those of another file
/// should not, so they get another name.
fn name_apart(doc: &mut Document, fields: &mut [Object], used: &mut HashSet<Vec<u8>>, file: usize) {
    let mut new = vec![];
    for id in fields.iter().filter_map(|f| f.as_reference().ok()) {
        let Ok(d) = doc.get_dictionary_mut(id) else { continue };
        let Ok(Object::String(name, _)) = d.get_mut(b"T") else { continue };
        if used.contains(name) {
            let end = format!("_{}", file + 1);
            // Names are in Latin letters or in UTF-16.
            if name.starts_with(&[0xFE, 0xFF]) {
                name.extend(end.bytes().flat_map(|b| [0, b]));
            } else {
                name.extend(end.bytes());
            }
        }
        new.push(name.clone());
    }
    used.extend(new);
}

/// Add the fonts and others of a second form to those of the first.
fn join_forms(doc: &Document, mut first: Dictionary, second: &Dictionary) -> Dictionary {
    let resources = |f: &Dictionary| resolved(doc, f.get(b"DR").ok()).and_then(|d| d.as_dict().ok()).cloned();
    let mut all = resources(&first).unwrap_or_default();
    for (kind, more) in resources(second).unwrap_or_default().iter() {
        let Some(Object::Dictionary(more)) = resolved(doc, Some(more)) else { continue };
        let mut have = match resolved(doc, all.get(kind).ok()) {
            Some(Object::Dictionary(d)) => d.clone(),
            _ => Dictionary::new(),
        };
        for (name, value) in more.iter().filter(|(n, _)| !have.has(n)).collect::<Vec<_>>() {
            have.set(name.clone(), value.clone());
        }
        all.set(kind.clone(), have);
    }
    first.set("DR", all);
    if let (false, Ok(needed)) = (first.has(b"NeedAppearances"), second.get(b"NeedAppearances")) {
        first.set("NeedAppearances", needed.clone());
    }
    first
}
