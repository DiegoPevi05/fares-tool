#![cfg(windows)]
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use tool_clipboard::{read, thumbnail, watch, write, write_private, Content, Store};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::StationsAndDesktops::*;

/// A clipboard of our own, so that the one of the user is not touched.
fn own_clipboard() {
    unsafe {
        let station = CreateWindowStationW(PCWSTR::null(), 0, 0x37F, None).expect("window station");
        SetProcessWindowStation(station).expect("own window station");
        own_desktop();
    }
}

fn own_desktop() {
    unsafe {
        let access = 0x1FF;
        let desktop = CreateDesktopW(w!("fares-test"), None, None, Default::default(), access, None).expect("desktop");
        SetThreadDesktop(desktop).expect("own desktop");
    }
}

fn picture(w: u32, h: u32, alpha: bool) -> image::RgbaImage {
    image::RgbaImage::from_fn(w, h, |x, y| {
        image::Rgba([(x * 5) as u8, (y * 7) as u8, (x * y) as u8, if alpha && x < 3 { 0 } else { 255 }])
    })
}

fn png(img: &image::RgbaImage) -> Vec<u8> {
    let mut out = vec![];
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

unsafe fn put(items: &[(u32, Vec<u8>)]) {
    OpenClipboard(HWND::default()).unwrap();
    EmptyClipboard().unwrap();
    for (format, bytes) in items {
        let m = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).unwrap();
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), GlobalLock(m) as *mut u8, bytes.len());
        let _ = GlobalUnlock(m);
        SetClipboardData(*format, HANDLE(m.0)).unwrap();
    }
    CloseClipboard().unwrap();
}

fn text(t: &str) -> Vec<u8> {
    t.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// One test, as there is only one clipboard.
#[test]
fn copies_and_notices_copies() {
    own_clipboard();
    let (tx, seen) = mpsc::channel();
    std::thread::spawn(move || {
        own_desktop();
        watch(|c| tx.send(c).unwrap());
    });
    std::thread::sleep(Duration::from_millis(300));
    let next = || seen.recv_timeout(Duration::from_secs(5)).expect("not noticed");
    let nothing = || assert!(seen.recv_timeout(Duration::from_millis(400)).is_err());

    write(&Content::Text("ñandú 😀\nsecond".into())).unwrap();
    assert_eq!(next(), Content::Text("ñandú 😀\r\nsecond".into()));

    let img = picture(37, 21, true);
    write(&Content::Image(png(&img))).unwrap();
    assert_eq!(next(), Content::Image(png(&img)), "the same file, with transparency");

    unsafe {
        // Only a bitmap, as other programs offer it.
        OpenClipboard(HWND::default()).unwrap();
        let m = windows::Win32::Foundation::HGLOBAL(GetClipboardData(8).unwrap().0);
        let dib = std::slice::from_raw_parts(GlobalLock(m) as *const u8, GlobalSize(m)).to_vec();
        let _ = GlobalUnlock(m);
        CloseClipboard().unwrap();
        put(&[(8, dib)]);
        let Content::Image(got) = next() else { panic!() };
        let got = image::load_from_memory(&got).unwrap().to_rgba8();
        for (x, y, p) in picture(37, 21, false).enumerate_pixels() {
            let wanted = if x < 3 { [255; 4] } else { p.0 };
            assert_eq!(got.get_pixel(x, y).0, wanted, "{x} {y}");
        }

        // Passwords are not remembered.
        let private = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        let allowed = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        put(&[(13, text("secret")), (private, vec![1])]);
        nothing();
        put(&[(13, text("secret")), (allowed, vec![0; 4])]);
        nothing();
        assert_eq!(read(), None);
        write_private("secret".into()).unwrap();
        nothing();
        assert!(IsClipboardFormatAvailable(13).is_ok(), "but it can be pasted");
        put(&[(13, text("fine")), (allowed, vec![1, 0, 0, 0])]);
        assert_eq!(next(), Content::Text("fine".into()));
        put(&[(13, text("  "))]);
        nothing();
    }
}

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn remembers_in_order_and_keeps_pinned() {
    let d = Dir(std::env::temp_dir().join(format!("fares-clipboard-{}", std::process::id())));
    let store = Store::open(&d.0).unwrap();
    let t = |s: &str| Content::Text(s.into());
    let all = |s: &Store| s.list().iter().map(|e| s.read(e).unwrap()).collect::<Vec<_>>();
    let img = Content::Image(png(&picture(300, 200, false)));
    for c in [t("one"), t("two"), img.clone(), t("one")] {
        store.add(&c).unwrap();
    }
    assert_eq!(all(&store), [t("one"), img.clone(), t("two")], "copied again moves up");
    let two = store.list()[2];
    store.pin(&two, true);
    assert_eq!(all(&store)[0], t("two"));
    for i in 0..60 {
        store.add(&t(&format!("number {i}"))).unwrap();
    }
    store.add(&t("two")).unwrap();
    let list = all(&store);
    assert_eq!((list.len(), &list[0], &list[1]), (51, &t("two"), &t("number 59")));
    // Nobody can read the files.
    for f in std::fs::read_dir(&d.0).unwrap() {
        let bytes = std::fs::read(f.unwrap().path()).unwrap();
        assert!(!bytes.windows(6).any(|w| w == b"number"));
    }
    // Old ones go, pinned ones stay.
    let files = |s: &Store| s.list().len();
    let newest = store.list()[1];
    std::fs::rename(d.0.join(format!("{}.txt", newest.id)), d.0.join("1000.txt")).unwrap();
    store.tidy();
    assert_eq!(files(&store), 50);
    store.clear();
    assert_eq!(all(&store), [t("two")]);
    store.remove(&store.list()[0]);
    assert_eq!(std::fs::read_dir(&d.0).unwrap().count(), 0);
    let Content::Image(p) = img else { panic!() };
    let small = thumbnail(&p, [150, 90]).unwrap();
    assert_eq!((small.full, small.size), ([300, 200], [135, 90]));
}
