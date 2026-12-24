//! PDFs for tests. Every page shows its number as black and white squares.

use std::path::Path;

use lopdf::{dictionary, Document, Object, Stream};

pub const W: usize = 600;
pub const H: usize = 800;

/// `count` pages numbered from `first`, with a bookmark, a link to the next
/// page (by name) and a form field on each. Size, fonts and a quarter turn of
/// the second half come from the groups the pages are in.
pub fn make(path: &Path, first: usize, count: usize) {
    document(first, count).save(path).unwrap();
}

pub fn document(first: usize, count: usize) -> Document {
    let mut d = Document::with_version("1.4");
    let font = d.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
    let (root, groups) = (d.new_object_id(), [d.new_object_id(), d.new_object_id()]);
    let ids: Vec<_> = (0..count).map(|_| d.new_object_id()).collect();
    let outline = d.new_object_id();
    let marks: Vec<_> = (0..count).map(|_| d.new_object_id()).collect();
    let (mut kids, mut names, mut fields) = ([vec![], vec![]], vec![], vec![]);
    for i in 0..count {
        let n = first + i;
        let mut c = String::from("0 g ");
        for bit in 0..8 {
            if n >> bit & 1 == 1 {
                c += &format!("{} 720 40 40 re f ", 50 + bit * 50);
            }
        }
        // Red in the top left corner, blue at the bottom.
        c += "1 0 0 rg 0 780 20 20 re f 0 0 1 rg 0 0 600 20 re f ";
        c += &format!("0 g BT /F1 24 Tf 50 400 Td (Secret{n}) Tj ET");
        let content = d.add_object(Stream::new(dictionary! {}, c.into_bytes()));
        let link = d.add_object(dictionary! {
            "Type" => "Annot", "Subtype" => "Link", "Rect" => vec![0.into(), 0.into(), 9.into(), 9.into()],
            "A" => dictionary! { "S" => "GoTo", "D" => Object::string_literal(format!("p{}", (i + 1) % count)) },
        });
        let field = d.add_object(dictionary! {
            "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx", "T" => Object::string_literal(format!("name{i}")),
            "V" => Object::string_literal(format!("Typed{n}")), "P" => ids[i],
            "Rect" => vec![100.into(), 100.into(), 200.into(), 120.into()],
        });
        fields.push(field.into());
        let group = (i >= count.div_ceil(2)) as usize;
        kids[group].push(ids[i].into());
        d.objects.insert(ids[i], dictionary! {
            "Type" => "Page", "Parent" => groups[group], "Contents" => content,
            "Annots" => vec![link.into(), field.into()],
        }.into());
        names.push(Object::string_literal(format!("p{i}")));
        names.push(vec![ids[i].into(), "Fit".into()].into());
        let mut mark = dictionary! {
            "Title" => Object::string_literal(format!("Mark{n}")), "Parent" => outline,
            "Dest" => Object::string_literal(format!("p{i}")),
        };
        if i > 0 {
            mark.set("Prev", marks[i - 1]);
        }
        if i + 1 < count {
            mark.set("Next", marks[i + 1]);
        }
        d.objects.insert(marks[i], mark.into());
    }
    for (g, kids) in kids.into_iter().enumerate() {
        let mut group = dictionary! { "Type" => "Pages", "Parent" => root, "Count" => kids.len() as i64, "Kids" => kids };
        if g == 1 {
            group.set("Rotate", 90);
        }
        d.objects.insert(groups[g], group.into());
    }
    d.objects.insert(root, dictionary! {
        "Type" => "Pages", "Count" => count as i64, "Kids" => vec![groups[0].into(), groups[1].into()],
        "MediaBox" => vec![0.into(), 0.into(), (W as i64).into(), (H as i64).into()],
        "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
    }.into());
    d.objects.insert(outline, dictionary! {
        "Type" => "Outlines", "First" => marks[0], "Last" => marks[count - 1], "Count" => count as i64,
    }.into());
    let catalog = d.add_object(dictionary! {
        "Type" => "Catalog", "Pages" => root, "Outlines" => outline,
        "Names" => dictionary! { "Dests" => dictionary! { "Names" => names } },
        "AcroForm" => dictionary! { "Fields" => fields, "DR" => dictionary! { "Font" => dictionary! { "Helv" => font } } },
    });
    d.trailer.set("Root", catalog);
    d
}

/// The number on a drawn page and how it is turned, whatever its size.
pub fn read(width: usize, height: usize, rgba: &[u8]) -> (usize, u8) {
    let at = |x: usize, y: usize| <[u8; 3]>::try_from(&rgba[(y * width + x) * 4..][..3]).unwrap();
    // A point of the page the right way up, as parts of its size.
    let point = |turns: u8, x: f32, y: f32| {
        let (x, y) = match turns { 0 => (x, y), 1 => (1.0 - y, x), 2 => (1.0 - x, 1.0 - y), _ => (y, 1.0 - x) };
        at((x * width as f32) as usize, (y * height as f32) as usize)
    };
    let red = |c: [u8; 3]| c[0] > 180 && c[1] < 90 && c[2] < 90;
    let turns = (0..4).find(|&t| red(point(t, 10.0 / 600.0, 10.0 / 800.0))).expect("no red corner");
    let bit = |i: usize| (point(turns, (70 + i * 50) as f32 / 600.0, 60.0 / 800.0)[1] < 128) as usize;
    ((0..8).map(|i| bit(i) << i).sum(), turns)
}
