//! Converting to other formats, with FFmpeg.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use fares_core::{Result, ToolError};

use crate::cut::write_safely;
use crate::ffmpeg;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Mp4,
    Mov,
    Mkv,
    Webm,
    Avi,
    Wmv,
    Gif,
    Mp3,
    Wav,
}

impl Format {
    pub const ALL: [Self; 9] = [
        Self::Mp4, Self::Mov, Self::Mkv, Self::Webm, Self::Avi, Self::Wmv, Self::Gif, Self::Mp3, Self::Wav,
    ];

    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mov => "mov",
            Self::Mkv => "mkv",
            Self::Webm => "webm",
            Self::Avi => "avi",
            Self::Wmv => "wmv",
            Self::Gif => "gif",
            Self::Mp3 => "mp3",
            Self::Wav => "wav",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mp4 => "MP4",
            Self::Mov => "MOV",
            Self::Mkv => "MKV",
            Self::Webm => "WebM",
            Self::Avi => "AVI",
            Self::Wmv => "WMV",
            Self::Gif => "GIF",
            Self::Mp3 => "MP3",
            Self::Wav => "WAV",
        }
    }

    pub fn purpose(self) -> &'static str {
        match self {
            Self::Mp4 => "plays everywhere",
            Self::Mov => "Apple programs",
            Self::Mkv => "Matroska",
            Self::Webm => "web pages",
            Self::Avi => "older programs",
            Self::Wmv => "older Windows",
            Self::Gif => "short, no sound",
            Self::Mp3 => "only the sound",
            Self::Wav => "only the sound, full quality",
        }
    }
}

/// Write `input`, or only `part` of it (start and end in seconds), as `format`
/// to `output`. For errors, `cancel` and `progress` see `cut`.
pub fn convert(
    input: &Path,
    part: Option<(f64, f64)>,
    format: Format,
    output: &Path,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f32),
) -> Result<()> {
    if part.is_some_and(|(start, end)| !(start >= 0.0 && end > start)) {
        return Err(ToolError::InvalidInput("the end must be after the start".into()));
    }
    if !ffmpeg::available() {
        return Err(ToolError::Other(ffmpeg::CONVERT_HINT.into()));
    }
    write_safely(input, output, format.extension(), |input, unfinished| {
        ffmpeg::convert(input, part, format, unfinished, cancel, &mut progress)
    })
}
