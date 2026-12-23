//! Video tool: read single frames, cut a part of a video, convert it. Uses the
//! decoders and encoders of Windows, and FFmpeg for what Windows cannot read.

use std::path::{Path, PathBuf};

#[cfg(windows)]
mod convert;
#[cfg(windows)]
mod cut;
#[cfg(windows)]
#[doc(hidden)]
pub mod ffmpeg;
#[cfg(windows)]
mod player;
#[cfg(windows)]
mod reader;
#[cfg(windows)]
#[doc(hidden)]
pub mod sample;
#[cfg(windows)]
pub use convert::{convert, Format};
#[cfg(windows)]
pub use cut::cut;
#[cfg(windows)]
pub use player::Player;
#[cfg(windows)]
pub use reader::{Frame, Info, VideoReader};

pub const EXTENSIONS: [&str; 18] = [
    "mp4", "mov", "mkv", "m4v", "webm", "avi", "wmv", "mxf", "flv", "f4v", "mpg", "mpeg", "ts", "mts",
    "m2ts", "vob", "3gp", "ogv",
];

pub fn is_supported_video(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    ext.is_some_and(|e| EXTENSIONS.contains(&e.as_str()))
}

/// `<name>_<suffix>.<ext>` next to `input`, numbered if it already exists.
pub fn unused_output(input: &Path, suffix: &str, ext: &str) -> PathBuf {
    let stem = input.file_stem().unwrap_or_default().to_string_lossy();
    let mut path = input.with_file_name(format!("{stem}_{suffix}.{ext}"));
    let mut n = 2;
    while path.exists() {
        path = input.with_file_name(format!("{stem}_{suffix}_{n}.{ext}"));
        n += 1;
    }
    path
}
