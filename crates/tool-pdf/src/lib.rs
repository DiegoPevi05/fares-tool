//! PDF tool: show pages, and write new PDFs with chosen pages of PDFs and
//! images. Text and pictures are copied as they are, never drawn again.
#![cfg_attr(not(windows), allow(dead_code))]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use fares_core::{Result, ToolError};

mod picture;
#[doc(hidden)]
pub mod sample;
mod write;
#[cfg(windows)]
mod view;
#[cfg(windows)]
pub use view::{Picture, Viewer};
use write::Files;

/// A page of the file number `source` in a list of files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Page {
    pub source: usize,
    pub page: usize,
    /// Quarter turns clockwise, added to how the page is stored
    pub turns: u8,
}

pub fn is_pdf(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// PDFs, and images, which become one page each.
pub fn is_supported(path: &Path) -> bool {
    is_pdf(path) || tool_image::ImageConverter::is_supported_image(path)
}

pub(crate) fn other(text: impl Into<String>) -> ToolError {
    ToolError::Other(text.into())
}

fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) { Err(other("Cancelled")) } else { Ok(()) }
}

/// Write `pages`, in this order, as one PDF.
pub fn save(files: &[PathBuf], pages: &[Page], output: &Path) -> Result<()> {
    Files::load(files, pages)?.write(pages, output)
}

/// Write each page to its own PDF. After an error or when `cancel` becomes
/// true, the files written so far are removed. `progress` receives 0 to 1.
pub fn split(
    files: &[PathBuf],
    pages: &[Page],
    outputs: &[PathBuf],
    cancel: &AtomicBool,
    progress: impl FnMut(f32),
) -> Result<()> {
    let loaded = Files::load(files, pages)?;
    each(pages, outputs, cancel, progress, |page, out| loaded.write(&[page], out))
}

/// Write each page as a picture, in the format told by the file extension.
#[cfg(windows)]
pub fn export(
    files: &[PathBuf],
    pages: &[Page],
    outputs: &[PathBuf],
    dots_per_inch: u32,
    cancel: &AtomicBool,
    progress: impl FnMut(f32),
) -> Result<()> {
    let mut open: std::collections::HashMap<usize, Viewer> = Default::default();
    each(pages, outputs, cancel, progress, |page, out| {
        let viewer = match open.entry(page.source) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => e.insert(Viewer::open(&files[page.source])?),
        };
        let size = viewer.sizes()[page.page];
        let long = size[0].max(size[1]) / 72.0 * dots_per_inch as f32;
        let p = viewer.draw(page.page, page.turns, long.round() as u32)?;
        tool_image::ImageConverter::write_pixels(out, p.width as u32, p.height as u32, p.rgba)
    })
}

fn each(
    pages: &[Page],
    outputs: &[PathBuf],
    cancel: &AtomicBool,
    mut progress: impl FnMut(f32),
    mut write: impl FnMut(Page, &Path) -> Result<()>,
) -> Result<()> {
    if pages.len() != outputs.len() || pages.is_empty() {
        return Err(ToolError::InvalidInput("no pages".into()));
    }
    for (i, (page, out)) in pages.iter().zip(outputs).enumerate() {
        if let Err(e) = check_cancel(cancel).and_then(|()| write(*page, out)) {
            for written in &outputs[..i] {
                let _ = std::fs::remove_file(written);
            }
            return Err(e);
        }
        progress((i + 1) as f32 / pages.len() as f32);
    }
    Ok(())
}
