//! Drawing pages with the PDF reader built into Windows.

use std::path::{Path, PathBuf};

use fares_core::Result;
use image::DynamicImage;
use windows::core::HSTRING;
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Graphics::Imaging::BitmapEncoder;
use windows::Storage::StorageFile;
use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

use crate::{is_pdf, other, picture};

/// Larger pictures would need gigabytes.
const LARGEST: u32 = 12_000;

pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// An open PDF or image. Belongs to the thread that opened it.
pub struct Viewer {
    kind: Kind,
    sizes: Vec<[f32; 2]>,
    locked: bool,
}

enum Kind {
    Pdf(PdfDocument),
    Image(PathBuf),
}

impl Viewer {
    pub fn open(path: &Path) -> Result<Self> {
        if !is_pdf(path) {
            let size = picture::page_size(picture::facts(path)?.size);
            return Ok(Self { kind: Kind::Image(path.to_owned()), sizes: vec![size], locked: false });
        }
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let full = std::path::absolute(path)?;
        let locked = has_protection(&std::fs::read(&full)?);
        let open = || -> windows::core::Result<_> {
            let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(full.as_path()))?.get()?;
            let pdf = PdfDocument::LoadFromFileAsync(&file)?.get()?;
            let sizes = (0..pdf.PageCount()?).map(|i| {
                // In units of 1/96 inch, as the page is shown.
                let s = pdf.GetPage(i)?.Size()?;
                Ok([s.Width, s.Height].map(|v| (v * 75.0).round() / 100.0))
            });
            let sizes = sizes.collect::<windows::core::Result<Vec<_>>>()?;
            Ok((pdf, sizes))
        };
        match open() {
            Ok((_, sizes)) if sizes.is_empty() => Err(other("This PDF has no pages")),
            Ok((pdf, sizes)) => Ok(Self { kind: Kind::Pdf(pdf), sizes, locked }),
            Err(_) if locked => Err(other("This PDF needs a password. Fares cannot open those yet.")),
            Err(e) => Err(other(format!("Cannot read this PDF: {}", e.message()))),
        }
    }

    /// Width and height of each page in points (1/72 inch).
    pub fn sizes(&self) -> &[[f32; 2]] {
        &self.sizes
    }

    /// Whether the PDF is protected, so that no new PDF can be made of it.
    pub fn locked(&self) -> bool {
        self.locked
    }

    /// The page with its longer side `long` pixels, turned clockwise.
    pub fn draw(&self, page: usize, turns: u8, long: u32) -> Result<Picture> {
        let size = *self.sizes.get(page).ok_or_else(|| other("There is no such page"))?;
        let scale = long.clamp(1, LARGEST) as f32 / size[0].max(size[1]).max(0.01);
        let [w, h] = size.map(|v| ((v * scale).round() as u32).max(1));
        let img = match &self.kind {
            Kind::Pdf(pdf) => {
                let bytes = draw(pdf, page as u32, w, h)
                    .map_err(|e| other(format!("Cannot draw page {}: {}", page + 1, e.message())))?;
                image::load_from_memory_with_format(&bytes, image::ImageFormat::Bmp)
                    .map_err(|e| other(e.to_string()))?
            }
            Kind::Image(path) => {
                let img = picture::load(path)?;
                match long {
                    _ if long > 1000 => img.resize_exact(w, h, image::imageops::FilterType::CatmullRom),
                    _ => img.thumbnail_exact(w, h),
                }
            }
        };
        let img = match turns % 4 {
            0 => img,
            1 => img.rotate90(),
            2 => img.rotate180(),
            _ => img.rotate270(),
        };
        let mut rgba = match img {
            DynamicImage::ImageRgba8(i) => i,
            other => other.to_rgba8(),
        };
        // Paper is white, and Windows leaves the transparency undefined.
        let pdf = matches!(self.kind, Kind::Pdf(_));
        for p in rgba.pixels_mut().filter(|p| p[3] != 255) {
            if !pdf {
                let a = p[3] as u32;
                for c in &mut p.0[..3] {
                    *c = ((*c as u32 * a + 255 * (255 - a)) / 255) as u8;
                }
            }
            p[3] = 255;
        }
        Ok(Picture { width: rgba.width() as usize, height: rgba.height() as usize, rgba: rgba.into_raw() })
    }
}

fn draw(pdf: &PdfDocument, page: u32, w: u32, h: u32) -> windows::core::Result<Vec<u8>> {
    let options = PdfPageRenderOptions::new()?;
    options.SetDestinationWidth(w)?;
    options.SetDestinationHeight(h)?;
    options.SetIsIgnoringHighContrast(true)?;
    options.SetBitmapEncoderId(BitmapEncoder::BmpEncoderId()?)?;
    let stream = InMemoryRandomAccessStream::new()?;
    pdf.GetPage(page)?.RenderWithOptionsToStreamAsync(&stream, &options)?.get()?;
    let size = stream.Size()? as u32;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    reader.LoadAsync(size)?.get()?;
    let mut bytes = vec![0; size as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(bytes)
}

fn has_protection(file: &[u8]) -> bool {
    let name = b"/Encrypt";
    let end = |b: Option<&u8>| b.map_or(true, |b| !b.is_ascii_alphanumeric());
    file.windows(name.len()).enumerate().any(|(i, w)| w == name && end(file.get(i + name.len())))
}
