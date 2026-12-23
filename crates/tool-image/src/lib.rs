//! Image conversion tool. Pure logic: no printing, no argument parsing,
//! so it can be reused by the CLI now and the GUI later.

use std::path::{Path, PathBuf};
use std::str::FromStr;

use fares_core::{Result, Tool, ToolError};

mod mark;
pub use mark::{Mark, MarkShape, Point};

/// Supported output formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Webp,
    Bmp,
    Gif,
    Tiff,
}

impl ImageFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
            Self::Bmp => "bmp",
            Self::Gif => "gif",
            Self::Tiff => "tiff",
        }
    }

    pub const ALL: [Self; 6] = [
        Self::Png,
        Self::Jpeg,
        Self::Webp,
        Self::Bmp,
        Self::Gif,
        Self::Tiff,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPG",
            Self::Webp => "WebP",
            Self::Bmp => "BMP",
            Self::Gif => "GIF",
            Self::Tiff => "TIFF",
        }
    }

    fn to_image_crate(self) -> image::ImageFormat {
        match self {
            Self::Png => image::ImageFormat::Png,
            Self::Jpeg => image::ImageFormat::Jpeg,
            Self::Webp => image::ImageFormat::WebP,
            Self::Bmp => image::ImageFormat::Bmp,
            Self::Gif => image::ImageFormat::Gif,
            Self::Tiff => image::ImageFormat::Tiff,
        }
    }
}

impl FromStr for ImageFormat {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "png" => Ok(Self::Png),
            "jpg" | "jpeg" => Ok(Self::Jpeg),
            "webp" => Ok(Self::Webp),
            "bmp" => Ok(Self::Bmp),
            "gif" => Ok(Self::Gif),
            "tif" | "tiff" => Ok(Self::Tiff),
            other => Err(format!(
                "unsupported format '{other}' (try png, jpg, webp, bmp, gif, tiff)"
            )),
        }
    }
}

/// Pixels for a UI preview, see [`ImageConverter::load_preview`].
pub struct Preview {
    pub width: u32,
    pub height: u32,
    pub preview_size: [usize; 2],
    pub rgba: Vec<u8>,
}

/// `<name>_<suffix>.<ext>` next to `input`, numbered if that file already
/// exists, so saving never replaces an earlier result.
pub fn unused_output(input: &Path, suffix: &str, format: ImageFormat) -> PathBuf {
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
    let ext = format.extension();
    let mut path = input.with_file_name(format!("{stem}_{suffix}.{ext}"));
    let mut n = 2;
    while path.exists() {
        path = input.with_file_name(format!("{stem}_{suffix}_{n}.{ext}"));
        n += 1;
    }
    path
}

/// The "class": holds settings and knows how to convert images.
#[derive(Debug, Default)]
pub struct ImageConverter;

impl ImageConverter {
    pub fn new() -> Self {
        Self
    }

    /// Check whether a file extension is supported as an input image.
    pub fn is_supported_image(path: &Path) -> bool {
        path.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.parse::<ImageFormat>().is_ok())
    }

    /// Load an image for display, scaled down so no side exceeds `max_side`
    /// (graphics cards limit texture size). `width`/`height` are the real size.
    pub fn load_preview(input: &Path, max_side: u32) -> Result<Preview> {
        let img = load(input)?;
        let (width, height) = (img.width(), img.height());
        let img = if width.max(height) > max_side {
            img.thumbnail(max_side, max_side)
        } else {
            img
        };
        let rgba = img.to_rgba8();
        Ok(Preview {
            width,
            height,
            preview_size: [rgba.width() as usize, rgba.height() as usize],
            rgba: rgba.into_raw(),
        })
    }

    /// Convert `input` to `format`. If `output` is None, the input path with
    /// the new extension is used. Returns the path written.
    pub fn convert(
        &self,
        input: &Path,
        format: ImageFormat,
        output: Option<&Path>,
    ) -> Result<PathBuf> {
        let out_path = match output {
            Some(p) => p.to_path_buf(),
            None => input.with_extension(format.extension()),
        };
        let img = load(input)?;
        save(img, input, &out_path, format.to_image_crate())
    }

    /// Resize an image. With only one of `width`/`height`, the other is
    /// computed to keep the aspect ratio. With both, the image is fitted
    /// inside the box (aspect kept) unless `exact` is true (may distort).
    /// Output format follows the output file extension; default output is
    /// `<name>_resized.<ext>`.
    pub fn resize(
        &self,
        input: &Path,
        width: Option<u32>,
        height: Option<u32>,
        exact: bool,
        output: Option<&Path>,
    ) -> Result<PathBuf> {
        let img = load(input)?;
        let (w, h) = (img.width(), img.height());
        let (nw, nh) = match (width, height) {
            (None, None) => {
                return Err(ToolError::InvalidInput(
                    "specify at least one of width or height".into(),
                ))
            }
            (Some(nw), None) => (nw, scaled(h, nw, w)),
            (None, Some(nh)) => (scaled(w, nh, h), nh),
            (Some(nw), Some(nh)) => (nw, nh),
        };
        if nw == 0 || nh == 0 {
            return Err(ToolError::InvalidInput("size must be greater than 0".into()));
        }
        let filter = image::imageops::FilterType::Lanczos3;
        let resized = if exact {
            img.resize_exact(nw, nh, filter)
        } else {
            img.resize(nw, nh, filter)
        };
        let out_path = output_or_suffixed(input, output, "resized");
        let fmt = format_from_path(&out_path)?;
        save(resized, input, &out_path, fmt)
    }

    /// Paint `marks` on the image, the last one on top. The output format
    /// follows the output file extension.
    pub fn annotate(&self, input: &Path, marks: &[Mark], output: &Path) -> Result<PathBuf> {
        let mut img = load(input)?.to_rgba8();
        for mark in marks {
            mark.draw(&mut img);
        }
        save(img.into(), input, output, format_from_path(output)?)
    }

    /// Write raw RGBA pixels, such as a screenshot.
    pub fn write_png(path: &Path, width: u32, height: u32, rgba: Vec<u8>) -> Result<()> {
        let img = image::RgbaImage::from_raw(width, height, rgba)
            .ok_or_else(|| ToolError::InvalidInput("wrong number of pixels".into()))?;
        img.save_with_format(path, image::ImageFormat::Png)
            .map_err(|e| ToolError::Other(format!("cannot write {}: {e}", path.display())))
    }

    /// Crop the rectangle starting at (`x`, `y`) with size `width` x `height`.
    /// Default output is `<name>_cropped.<ext>`.
    pub fn crop(
        &self,
        input: &Path,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        output: Option<&Path>,
    ) -> Result<PathBuf> {
        let img = load(input)?;
        if width == 0 || height == 0 {
            return Err(ToolError::InvalidInput("size must be greater than 0".into()));
        }
        let fits_x = x.checked_add(width).is_some_and(|r| r <= img.width());
        let fits_y = y.checked_add(height).is_some_and(|b| b <= img.height());
        if !fits_x || !fits_y {
            return Err(ToolError::InvalidInput(format!(
                "crop area exceeds image bounds ({}x{})",
                img.width(),
                img.height()
            )));
        }
        let cropped = img.crop_imm(x, y, width, height);
        let out_path = output_or_suffixed(input, output, "cropped");
        let fmt = format_from_path(&out_path)?;
        save(cropped, input, &out_path, fmt)
    }
}

/// `value * num / den`, rounded, at least 1.
fn scaled(value: u32, num: u32, den: u32) -> u32 {
    ((value as u64 * num as u64 + den as u64 / 2) / den as u64).max(1) as u32
}

fn load(input: &Path) -> Result<image::DynamicImage> {
    image::open(input)
        .map_err(|e| ToolError::Other(format!("cannot read {}: {e}", input.display())))
}

fn format_from_path(path: &Path) -> Result<image::ImageFormat> {
    image::ImageFormat::from_path(path).map_err(|_| {
        ToolError::InvalidInput(format!("cannot infer format from {}", path.display()))
    })
}

fn output_or_suffixed(input: &Path, output: Option<&Path>, suffix: &str) -> PathBuf {
    if let Some(p) = output {
        return p.to_path_buf();
    }
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
    let name = match input.extension().and_then(|e| e.to_str()) {
        Some(ext) => format!("{stem}_{suffix}.{ext}"),
        None => format!("{stem}_{suffix}"),
    };
    input.with_file_name(name)
}

fn save(
    mut img: image::DynamicImage,
    input: &Path,
    out_path: &Path,
    format: image::ImageFormat,
) -> Result<PathBuf> {
    if out_path == input {
        return Err(ToolError::InvalidInput(
            "output would overwrite the input file".into(),
        ));
    }
    // JPEG has no alpha channel; drop it to avoid an encoding error.
    if format == image::ImageFormat::Jpeg {
        img = image::DynamicImage::ImageRgb8(img.to_rgb8());
    }
    img.save_with_format(out_path, format)
        .map_err(|e| ToolError::Other(format!("cannot write {}: {e}", out_path.display())))?;
    Ok(out_path.to_path_buf())
}

impl Tool for ImageConverter {
    fn name(&self) -> &'static str {
        "image"
    }
    fn description(&self) -> &'static str {
        "Convert images between formats"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_formats() {
        assert_eq!("JPEG".parse::<ImageFormat>().unwrap(), ImageFormat::Jpeg);
        assert!("xyz".parse::<ImageFormat>().is_err());
    }

    #[test]
    fn scales_keeping_ratio() {
        assert_eq!(scaled(1080, 540, 1920), 304);
        assert_eq!(scaled(1, 1, 1000), 1);
    }

    #[test]
    fn default_output_name() {
        let p = output_or_suffixed(Path::new("a/b.png"), None, "resized");
        assert_eq!(p, PathBuf::from("a/b_resized.png"));
    }

    #[test]
    fn output_never_replaces_a_file() {
        let dir = std::env::temp_dir().join(format!("fares-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("a.jpg");
        assert_eq!(unused_output(&input, "cropped", ImageFormat::Png), dir.join("a_cropped.png"));
        std::fs::write(dir.join("a_cropped.png"), b"").unwrap();
        assert_eq!(unused_output(&input, "cropped", ImageFormat::Png), dir.join("a_cropped_2.png"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
