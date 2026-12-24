//! Between PNG files and the bitmaps ("DIB") most Windows programs use.

use std::io::Cursor;

use image::{DynamicImage, ImageFormat};

pub struct Thumbnail {
    /// Of the whole image
    pub full: [u32; 2],
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
}

/// The image reduced to fit into `max` pixels.
pub fn thumbnail(png: &[u8], max: [u32; 2]) -> Option<Thumbnail> {
    let img = image::load_from_memory_with_format(png, ImageFormat::Png).ok()?;
    let full = [img.width(), img.height()];
    let small = if full[0] > max[0] || full[1] > max[1] { img.thumbnail(max[0], max[1]) } else { img };
    let rgba = small.to_rgba8();
    Some(Thumbnail { full, size: [rgba.width() as usize, rgba.height() as usize], rgba: rgba.into_raw() })
}

/// Without what the clipboard adds at the end. None if it is no PNG.
pub fn exact_png(bytes: &[u8]) -> Option<Vec<u8>> {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let mut at = 8;
    loop {
        let length = u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize;
        let end = at.checked_add(length)?.checked_add(12)?;
        if bytes.get(at + 4..at + 8)? == b"IEND" {
            return bytes.get(..end).map(<[u8]>::to_vec);
        }
        at = end;
    }
}

pub fn dib_to_png(dib: &[u8]) -> Option<Vec<u8>> {
    let number = |at: usize| Some(u32::from_le_bytes(dib.get(at..at + 4)?.try_into().ok()?));
    let header = number(0)?;
    let bits = number(12)? >> 16;
    let (compression, colors) = (number(16)?, number(32)?);
    // Three color masks follow the old, short header.
    let masks = if header == 40 && compression == 3 { 12 } else { 0 };
    let palette = if colors == 0 && bits <= 8 { 1 << bits } else { colors };
    let start = 14 + header + masks + palette.checked_mul(4)?;
    let mut bmp = b"BM".to_vec();
    bmp.extend((dib.len() as u32 + 14).to_le_bytes());
    bmp.extend([0; 4]);
    bmp.extend(start.to_le_bytes());
    bmp.extend(dib);
    let img = image::load_from_memory_with_format(&bmp, ImageFormat::Bmp).ok()?;
    // Transparency is not reliable here; programs that mean it also offer PNG.
    let mut png = vec![];
    DynamicImage::from(img.to_rgb8()).write_to(&mut Cursor::new(&mut png), ImageFormat::Png).ok()?;
    Some(png)
}

pub fn png_to_dib(png: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory_with_format(png, ImageFormat::Png).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    let row = (w as usize * 3).next_multiple_of(4);
    let mut dib = vec![];
    for v in [40, w, h, 1 | 24 << 16, 0, (row * h as usize) as u32, 3780, 3780, 0, 0] {
        dib.extend(v.to_le_bytes());
    }
    for y in (0..h).rev() {
        let start = dib.len();
        for x in 0..w {
            let [r, g, b, a] = img.get_pixel(x, y).0.map(u32::from);
            // Transparent parts become white.
            dib.extend([b, g, r].map(|c| ((c * a + 255 * (255 - a) + 127) / 255) as u8));
        }
        dib.resize(start + row, 0);
    }
    Some(dib)
}
