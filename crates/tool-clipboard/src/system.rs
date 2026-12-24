//! The clipboard of Windows.

use std::time::Duration;

use fares_core::{Result, ToolError};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::{picture, Content};

const TEXT: u32 = 13;
const BITMAP: u32 = 8;
/// Larger things are not remembered.
const LARGEST_TEXT: usize = 5 << 20;
const LARGEST_IMAGE: usize = 300 << 20;

/// Set by password managers and others that do not want to be remembered.
const PRIVATE: [PCWSTR; 2] =
    [w!("ExcludeClipboardContentFromMonitorProcessing"), w!("Clipboard Viewer Ignore")];
/// Here a 0 means the same.
const ALLOWED: PCWSTR = w!("CanIncludeInClipboardHistory");
const CLOUD: PCWSTR = w!("CanUploadToCloudClipboard");

/// Closes the clipboard at the end.
struct Open;

impl Open {
    fn new(owner: HWND) -> Option<Self> {
        // Another program may be using it for a moment.
        for _ in 0..30 {
            if unsafe { OpenClipboard(owner) }.is_ok() {
                return Some(Self);
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        None
    }

    fn get(&self, format: u32, largest: usize) -> Option<Vec<u8>> {
        unsafe {
            IsClipboardFormatAvailable(format).ok()?;
            let memory = HGLOBAL(GetClipboardData(format).ok()?.0);
            let size = GlobalSize(memory);
            let from = GlobalLock(memory);
            if from.is_null() {
                return None;
            }
            let bytes = (size <= largest).then(|| std::slice::from_raw_parts(from as *const u8, size).to_vec());
            let _ = GlobalUnlock(memory);
            bytes
        }
    }

    fn set(&self, format: u32, bytes: &[u8]) -> windows::core::Result<()> {
        unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
            let to = GlobalLock(memory);
            if to.is_null() {
                return Err(windows::core::Error::from_win32());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), to as *mut u8, bytes.len());
            let _ = GlobalUnlock(memory);
            // From here on it belongs to Windows, unless this fails.
            if let Err(e) = SetClipboardData(format, HANDLE(memory.0)) {
                let _ = GlobalFree(memory);
                return Err(e);
            }
            Ok(())
        }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

fn png_format() -> u32 {
    unsafe { RegisterClipboardFormatW(w!("PNG")) }
}

/// What was copied. None if it is something else, or private.
pub fn read() -> Option<Content> {
    let open = Open::new(HWND::default())?;
    let has = |name| unsafe { IsClipboardFormatAvailable(RegisterClipboardFormatW(name)).is_ok() };
    let allowed = open.get(unsafe { RegisterClipboardFormatW(ALLOWED) }, 64);
    if PRIVATE.into_iter().any(has) || allowed.is_some_and(|b| b.len() >= 4 && b[..4] == [0; 4]) {
        return None;
    }
    if let Some(bytes) = open.get(TEXT, LARGEST_TEXT) {
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
        let text = String::from_utf16_lossy(&units[..end]);
        if !text.trim().is_empty() {
            return Some(Content::Text(text));
        }
    }
    if let Some(png) = open.get(png_format(), LARGEST_IMAGE).and_then(|b| picture::exact_png(&b)) {
        return Some(Content::Image(png));
    }
    let dib = open.get(BITMAP, LARGEST_IMAGE)?;
    // Converting takes a while, and others may want the clipboard.
    drop(open);
    picture::dib_to_png(&dib).map(Content::Image)
}

/// Copy `content`.
pub fn write(content: &Content) -> Result<()> {
    put(content, false)
}

/// Copy a password: neither Fares nor Windows keep it in a history or send it
/// to other computers.
pub fn write_private(text: String) -> Result<()> {
    put(&Content::Text(text), true)
}

fn put(content: &Content, private: bool) -> Result<()> {
    let failed = |what: &str| ToolError::Other(format!("Cannot copy: {what}"));
    let mut parts = match content {
        Content::Text(t) => {
            // Lines end with both characters in Windows.
            let text = t.replace("\r\n", "\n").replace('\n', "\r\n");
            vec![(TEXT, text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>())]
        }
        Content::Image(png) => {
            let dib = picture::png_to_dib(png).ok_or_else(|| failed("the image is damaged"))?;
            vec![(png_format(), png.clone()), (BITMAP, dib)]
        }
    };
    if private {
        let name = |n| unsafe { RegisterClipboardFormatW(n) };
        // First, so that nobody sees the text without them.
        let marks = [(name(PRIVATE[0]), vec![1; 4]), (name(ALLOWED), vec![0; 4]), (name(CLOUD), vec![0; 4])];
        parts.splice(0..0, marks);
    }
    // Something has to own what is on the clipboard.
    let window = window().map_err(|e| failed(&e.message()))?;
    let result = (|| {
        let open = Open::new(window).ok_or_else(|| failed("another program is using the clipboard"))?;
        unsafe { EmptyClipboard() }.map_err(|e| failed(&e.message()))?;
        parts.iter().try_for_each(|(format, bytes)| open.set(*format, bytes)).map_err(|e| failed(&e.message()))
    })();
    let _ = unsafe { DestroyWindow(window) };
    result
}

/// A window that is never shown.
fn window() -> windows::core::Result<HWND> {
    let style = WINDOW_STYLE::default();
    unsafe { CreateWindowExW(Default::default(), w!("STATIC"), None, style, 0, 0, 0, 0, HWND_MESSAGE, None, None, None) }
}

/// Calls `copied` on this thread for everything that is copied from now on.
/// Only returns if Windows refuses.
pub fn watch(mut copied: impl FnMut(Content)) {
    unsafe {
        let Ok(window) = window() else { return };
        if AddClipboardFormatListener(window).is_err() {
            return;
        }
        let (mut msg, mut last) = (MSG::default(), 0);
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message != WM_CLIPBOARDUPDATE {
                DispatchMessageW(&msg);
                continue;
            }
            // Programs often write several formats one after the other.
            std::thread::sleep(Duration::from_millis(60));
            let now = GetClipboardSequenceNumber();
            if now != last {
                last = now;
                if let Some(content) = read() {
                    copied(content);
                }
            }
        }
    }
}
