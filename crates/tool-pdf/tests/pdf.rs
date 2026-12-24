#![cfg(windows)]
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use lopdf::{Document, Object};
use tool_pdf::{export, sample, save, split, Page, Viewer};

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("fares-pdf-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Self(d)
    }
    fn pdf(&self, name: &str, first: usize, count: usize) -> PathBuf {
        let p = self.0.join(name);
        sample::make(&p, first, count);
        p
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn page(source: usize, page: usize, turns: u8) -> Page {
    Page { source, page, turns }
}

/// Number and turn of every page, as Windows draws them.
fn seen(path: &Path) -> Vec<(usize, u8)> {
    let v = Viewer::open(path).unwrap();
    let read = |i| {
        let p = v.draw(i, 0, 400).unwrap();
        sample::read(p.width, p.height, &p.rgba)
    };
    (0..v.sizes().len()).map(read).collect()
}

/// Everything in the file as text, without compression.
fn inside(path: &Path) -> String {
    let mut d = Document::load(path).unwrap();
    d.decompress();
    let mut out = String::new();
    for o in d.objects.values() {
        out += &format!("{o:?}");
        if let Object::Stream(s) = o {
            out += &String::from_utf8_lossy(&s.content);
        }
    }
    out
}

fn bookmarks(path: &Path) -> Vec<(String, u32)> {
    let d = Document::load(path).unwrap();
    let pages = d.get_pages();
    let Ok(root) = d.catalog().unwrap().get(b"Outlines") else { return vec![] };
    let root = d.get_dictionary(root.as_reference().unwrap()).unwrap();
    let (mut next, mut all) = (root.get(b"First").ok().cloned(), vec![]);
    while let Some(id) = next {
        let item = d.get_dictionary(id.as_reference().unwrap()).unwrap();
        let to = item.get(b"Dest").unwrap().as_array().unwrap()[0].as_reference().unwrap();
        let number = *pages.iter().find(|p| *p.1 == to).unwrap().0;
        all.push((String::from_utf8(item.get(b"Title").unwrap().as_str().unwrap().to_vec()).unwrap(), number));
        next = item.get(b"Next").ok().cloned();
    }
    assert_eq!(root.get(b"Count").unwrap().as_i64().unwrap(), all.len() as i64);
    all
}

fn fields(path: &Path) -> Vec<String> {
    let d = Document::load(path).unwrap();
    let Ok(form) = d.catalog().unwrap().get(b"AcroForm") else { return vec![] };
    let list = form.as_dict().unwrap().get(b"Fields").unwrap().as_array().unwrap();
    let name = |f: &Object| {
        let f = d.get_dictionary(f.as_reference().unwrap()).unwrap();
        String::from_utf8(f.get(b"T").unwrap().as_str().unwrap().to_vec()).unwrap()
    };
    list.iter().map(name).collect()
}

#[test]
fn shows_pages_the_right_way() {
    let d = Dir::new("shows");
    let f = d.pdf("a.pdf", 10, 4);
    assert_eq!(seen(&f), [(10, 0), (11, 0), (12, 1), (13, 1)]);
    let v = Viewer::open(&f).unwrap();
    assert_eq!((v.sizes()[0], v.sizes()[2], v.locked()), ([600.0, 800.0], [800.0, 600.0], false));
    for turns in 0..4 {
        let p = v.draw(0, turns, 1600).unwrap();
        assert_eq!(p.width.max(p.height), 1600);
        assert_eq!(sample::read(p.width, p.height, &p.rgba), (10, turns));
    }
}

#[test]
fn reorders_turns_and_removes_pages() {
    let d = Dir::new("reorder");
    let f = [d.pdf("a.pdf", 10, 5)];
    let out = d.0.join("out.pdf");
    save(&f, &[page(0, 3, 0), page(0, 0, 1), page(0, 4, 3)], &out).unwrap();
    assert_eq!(seen(&out), [(13, 1), (10, 1), (14, 0)]);
    // Nothing of the other pages is left, and links work.
    let all = inside(&out);
    for n in [10, 13, 14] {
        assert!(all.contains(&format!("Secret{n}")) && all.contains(&format!("Typed{n}")), "{n}");
    }
    for n in [11, 12] {
        for word in ["Secret", "Typed", "Mark"] {
            assert!(!all.contains(&format!("{word}{n}")), "{word}{n} is still inside");
        }
    }
    assert_eq!(bookmarks(&out), [("Mark10".into(), 2), ("Mark13".into(), 1), ("Mark14".into(), 3)]);
    assert_eq!(fields(&out), ["name0", "name3", "name4"]);
    let doc = Document::load(&out).unwrap();
    let first = doc.get_page_annotations(doc.get_pages()[&1]).unwrap();
    let to = first[0].get(b"Dest").unwrap().as_array().unwrap()[0].as_reference().unwrap();
    assert_eq!(to, doc.get_pages()[&3], "the link of page 13 goes to 14");
    // The same page twice, and all pages.
    save(&f, &[page(0, 0, 0), page(0, 0, 2)], &out).unwrap();
    assert_eq!(seen(&out), [(10, 0), (10, 2)]);
    save(&f, &(0..5).map(|i| page(0, i, 0)).collect::<Vec<_>>(), &out).unwrap();
    assert_eq!(seen(&out), seen(&f[0]));
    assert_eq!((bookmarks(&out).len(), fields(&out).len()), (5, 5));
    assert!(out.metadata().unwrap().len() <= f[0].metadata().unwrap().len());
}

#[test]
fn merges_pdfs_and_images() {
    let d = Dir::new("merge");
    let photo = d.0.join("photo.jpg");
    // A landscape photo stored sideways, with the note that it has to be turned.
    let v = Viewer::open(&d.pdf("p.pdf", 77, 1)).unwrap();
    let p = v.draw(0, 3, 1600).unwrap();
    let pixels = image::RgbaImage::from_raw(p.width as u32, p.height as u32, p.rgba).unwrap();
    image::DynamicImage::from(pixels).to_rgb8().save(&photo).unwrap();
    let mut jpeg = std::fs::read(&photo).unwrap();
    let exif = b"\xFF\xE1\x00\x22Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    jpeg.splice(2..2, exif.iter().copied());
    std::fs::write(&photo, &jpeg).unwrap();
    let clear = d.0.join("clear.png");
    image::RgbaImage::from_pixel(40, 20, image::Rgba([255, 0, 0, 0])).save(&clear).unwrap();

    let f = [d.pdf("a.pdf", 10, 2), photo.clone(), d.pdf("b.pdf", 20, 2), clear];
    let out = d.0.join("out.pdf");
    let mine = [page(2, 0, 0), page(0, 0, 0), page(1, 0, 0), page(0, 1, 0), page(2, 1, 0), page(3, 0, 0)];
    save(&f, &mine, &out).unwrap();
    let v = Viewer::open(&out).unwrap();
    let last = v.draw(5, 0, 100).unwrap();
    assert!(last.rgba.iter().all(|&c| c == 255) && last.width == 2 * last.height);
    save(&f, &mine[..5], &out).unwrap();
    assert_eq!(seen(&out), [(20, 0), (10, 0), (77, 0), (11, 1), (21, 1)]);
    // The photo is inside byte by byte.
    let doc = Document::load(&out).unwrap();
    assert!(doc.objects.values().any(|o| matches!(o, Object::Stream(s) if s.content == jpeg)));
    let marks = [("Mark20", 1), ("Mark21", 5), ("Mark10", 2), ("Mark11", 4)];
    assert_eq!(bookmarks(&out), marks.map(|(a, b)| (a.to_string(), b)));
    // Same names in both files, but they must not share what is typed.
    let mut names = fields(&out);
    names.sort();
    names.dedup();
    assert_eq!(names.len(), 4, "{names:?}");
    // Images are shown like the pages made of them.
    let (a, b) = (Viewer::open(&photo).unwrap(), Viewer::open(&out).unwrap());
    let (x, y) = (a.sizes()[0], b.sizes()[2]);
    assert!((x[0] - y[0]).abs() < 1.0 && (x[1] - y[1]).abs() < 1.0, "{x:?} {y:?}");
    assert_eq!(seen(&photo), [(77, 0)]);
}

#[test]
fn splits_and_exports() {
    let d = Dir::new("split");
    let f = [d.pdf("a.pdf", 10, 4)];
    let pages = [page(0, 0, 0), page(0, 1, 1), page(0, 2, 0)];
    let go = AtomicBool::new(false);
    let names = |ext: &str| (1..=3).map(|i| d.0.join(format!("{i}.{ext}"))).collect::<Vec<_>>();
    let mut last = 0.0;
    split(&f, &pages, &names("pdf"), &go, |p| last = p).unwrap();
    assert_eq!(last, 1.0);
    let all: Vec<_> = names("pdf").iter().map(|n| seen(n)).collect();
    assert_eq!(all, [[(10, 0)], [(11, 1)], [(12, 1)]]);
    for ext in ["png", "jpg"] {
        export(&f, &pages, &names(ext), 144, &go, |_| {}).unwrap();
        let read = |n: &PathBuf| {
            let i = image::open(n).unwrap().to_rgba8();
            assert_eq!(i.width().max(i.height()), 1600);
            sample::read(i.width() as usize, i.height() as usize, &i)
        };
        assert_eq!(names(ext).iter().map(read).collect::<Vec<_>>(), [(10, 0), (11, 1), (12, 1)]);
    }
    // Cancelling leaves nothing.
    let stop = AtomicBool::new(false);
    let more: Vec<_> = (1..=3).map(|i| d.0.join(format!("x{i}.pdf"))).collect();
    let cancel = |_| stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(split(&f, &pages, &more, &stop, cancel).is_err());
    assert!(more.iter().all(|m| !m.exists()));
}

#[test]
fn refuses_what_it_cannot_do() {
    let d = Dir::new("refuse");
    let f = [d.pdf("a.pdf", 1, 2)];
    let before = std::fs::read(&f[0]).unwrap();
    assert!(save(&f, &[page(0, 0, 0)], &f[0]).is_err());
    assert!(save(&f, &[page(0, 7, 0)], &d.0.join("o.pdf")).is_err());
    assert!(save(&f, &[], &d.0.join("o.pdf")).is_err());
    assert_eq!(std::fs::read(&f[0]).unwrap(), before);
    let bad = d.0.join("bad.pdf");
    std::fs::write(&bad, "text").unwrap();
    assert!(Viewer::open(&bad).is_err());

    let locked = d.0.join("locked.pdf");
    let mut doc = sample::document(1, 2);
    doc.trailer.set("ID", vec![Object::string_literal("0123456789abcdef"), Object::string_literal("0123456789abcdef")]);
    for user in ["", "secret"] {
        let mut doc = doc.clone();
        let v = lopdf::EncryptionVersion::V2 {
            document: &doc, owner_password: "owner", user_password: user, key_length: 128,
            permissions: lopdf::Permissions::empty(),
        };
        let state = lopdf::EncryptionState::try_from(v).unwrap();
        doc.encrypt(&state).unwrap();
        doc.save(&locked).unwrap();
        match Viewer::open(&locked) {
            Ok(v) => assert!(user.is_empty() && v.locked()),
            Err(e) => assert!(!user.is_empty() && e.to_string().contains("password"), "{e}"),
        }
        let e = save(&[locked.clone()], &[page(0, 0, 0)], &d.0.join("o.pdf")).unwrap_err();
        println!("{user:?}: {e}");
    }
    let left: Vec<_> = std::fs::read_dir(&d.0).unwrap().map(|f| f.unwrap().file_name()).collect();
    assert_eq!(left.len(), 3, "{left:?}");
}
