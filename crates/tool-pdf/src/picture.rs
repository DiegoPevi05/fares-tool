//! Images as PDF pages.

use std::io::Cursor;
use std::path::Path;

use fares_core::Result;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageReader};
use lopdf::{dictionary, Document, Object, Stream};

use crate::other;

pub struct Facts {
    /// Pixels, the right way up
    pub size: [u32; 2],
    pub orientation: Orientation,
}

fn error(e: image::ImageError) -> fares_core::ToolError {
    other(format!("Cannot read this image: {e}"))
}

pub fn facts(path: &Path) -> Result<Facts> {
    let mut d = ImageReader::open(path)?.with_guessed_format()?.into_decoder().map_err(error)?;
    let orientation = d.orientation().unwrap_or(Orientation::NoTransforms);
    let (w, h) = d.dimensions();
    use Orientation::*;
    let turned = matches!(orientation, Rotate90 | Rotate270 | Rotate90FlipH | Rotate270FlipH);
    Ok(Facts { size: if turned { [h, w] } else { [w, h] }, orientation })
}

/// The right way up.
pub fn load(path: &Path) -> Result<DynamicImage> {
    let mut d = ImageReader::open(path)?.with_guessed_format()?.into_decoder().map_err(error)?;
    let orientation = d.orientation().unwrap_or(Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(d).map_err(error)?;
    img.apply_orientation(orientation);
    Ok(img)
}

/// Size of the page in points: at most A4, small pictures as on screen.
pub fn page_size([w, h]: [u32; 2]) -> [f32; 2] {
    let (w, h) = (w as f32, h as f32);
    let scale = (842.0 / w.max(h)).min(595.0 / w.min(h)).min(0.75);
    [w * scale, h * scale]
}

/// Add the image to `doc` and return its page, without parent.
pub fn add(doc: &mut Document, path: &Path) -> Result<lopdf::Dictionary> {
    let facts = facts(path)?;
    let bytes = std::fs::read(path)?;
    let turn = match facts.orientation {
        Orientation::NoTransforms => Some(0),
        Orientation::Rotate90 => Some(90),
        Orientation::Rotate180 => Some(180),
        Orientation::Rotate270 => Some(270),
        _ => None,
    };
    let (mut stream, stored, turn) = match (jpeg(&bytes), turn) {
        // JPEG files fit into a PDF as they are.
        (Some((size, parts)), Some(turn)) => {
            let space = color_space(doc, &bytes, parts);
            let dict = dictionary! {
                "ColorSpace" => space, "Filter" => "DCTDecode",
            };
            (Stream::new(dict, bytes).with_compression(false), size, turn)
        }
        _ => {
            let img = load(path)?.to_rgba8();
            let over_white = |c: u8, a: u8| ((c as u32 * a as u32 + 255 * (255 - a as u32) + 127) / 255) as u8;
            let rgb = img.pixels().flat_map(|p| [0, 1, 2].map(|i| over_white(p[i], p[3]))).collect();
            let mut s = Stream::new(dictionary! { "ColorSpace" => "DeviceRGB" }, rgb);
            s.compress().map_err(|e| other(e.to_string()))?;
            (s, [img.width(), img.height()], 0)
        }
    };
    for (key, value) in [("Width", stored[0]), ("Height", stored[1]), ("BitsPerComponent", 8)] {
        stream.dict.set(key, value as i64);
    }
    stream.dict.set("Type", "XObject");
    stream.dict.set("Subtype", "Image");
    let picture = doc.add_object(stream);
    let [w, h] = page_size(stored);
    let content = format!("q {w} 0 0 {h} 0 0 cm /Im0 Do Q");
    let content = doc.add_object(Stream::new(dictionary! {}, content.into_bytes()));
    Ok(dictionary! {
        "Type" => "Page",
        "MediaBox" => vec![0.into(), 0.into(), Object::Real(w.into()), Object::Real(h.into())],
        "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => picture } },
        "Contents" => content,
        "Rotate" => turn,
    })
}

/// With the color profile of the file, if it has one that fits.
fn color_space(doc: &mut Document, bytes: &[u8], parts: u8) -> Object {
    let (name, kind) = if parts == 1 { ("DeviceGray", b"GRAY") } else { ("DeviceRGB", b"RGB ") };
    let profile = image::codecs::jpeg::JpegDecoder::new(Cursor::new(bytes)).ok().and_then(|mut d| d.icc_profile().ok()?);
    match profile {
        Some(p) if p.get(16..20) == Some(kind) => {
            let dict = dictionary! { "N" => parts as i64, "Alternate" => name };
            vec!["ICCBased".into(), doc.add_object(Stream::new(dict, p)).into()].into()
        }
        _ => name.into(),
    }
}

/// Size and number of colors of a JPEG with 8 bits and 1 or 3 colors.
fn jpeg(b: &[u8]) -> Option<([u32; 2], u8)> {
    if b.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    let mut i = 2;
    loop {
        while *b.get(i)? == 0xFF && *b.get(i + 1)? == 0xFF {
            i += 1;
        }
        let (marker, length) = (*b.get(i + 1)?, u16::from_be_bytes([*b.get(i + 2)?, *b.get(i + 3)?]) as usize);
        if b[i] != 0xFF || marker == 0xDA {
            return None;
        }
        if matches!(marker, 0xC0..=0xC2) {
            let s = b.get(i + 4..i + 10)?;
            let two = |k: usize| u16::from_be_bytes([s[k], s[k + 1]]) as u32;
            return (s[0] == 8 && matches!(s[5], 1 | 3) && two(1) > 0).then(|| ([two(3), two(1)], s[5]));
        }
        i += 2 + length;
    }
}
