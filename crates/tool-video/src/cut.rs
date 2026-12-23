//! Cutting with the Windows transcoder, or FFmpeg if Windows cannot read the video.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fares_core::{Result, ToolError};
use windows::core::{Interface, HSTRING};
use windows::Foundation::{AsyncActionProgressHandler, AsyncStatus, IAsyncInfo, TimeSpan};
use windows::Media::MediaProperties::{
    MediaEncodingProfile, MediaEncodingSubtypes, VideoEncodingQuality,
};
use windows::Media::Transcoding::MediaTranscoder;
use windows::Storage::{CreationCollisionOption, StorageFile, StorageFolder};

use crate::ffmpeg;
use crate::reader::{failed, start_media_foundation, VideoReader, WindowsReader};

/// Write the part from `start` to `end` (seconds) of `input` as MP4 to
/// `output`, replacing it. Nothing is left behind on errors or when `cancel`
/// becomes true. `progress` receives 0 to 1.
pub fn cut(
    input: &Path,
    start: f64,
    end: f64,
    output: &Path,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f32),
) -> Result<()> {
    if !(start >= 0.0 && end > start) {
        return Err(ToolError::InvalidInput("the end must be after the start".into()));
    }
    start_media_foundation()?;
    write_safely(input, output, "mp4", |input, part| cut_to(input, start, end, part, cancel, &mut progress))
}

/// Let `work` write to an unfinished file next to `output` (both paths in
/// full) and rename it when done. Nothing is left behind if it fails.
pub(crate) fn write_safely(
    input: &Path,
    output: &Path,
    extension: &str,
    work: impl FnOnce(&Path, &Path) -> Result<()>,
) -> Result<()> {
    let same = matches!((input.canonicalize(), output.canonicalize()), (Ok(a), Ok(b)) if a == b);
    if same {
        return Err(ToolError::InvalidInput("output would overwrite the input file".into()));
    }
    // Windows' storage functions only accept full paths with backslashes.
    let (input, output) = (&std::path::absolute(input)?, &std::path::absolute(output)?);
    let folder = output.parent().ok_or_else(|| ToolError::InvalidInput("no output folder".into()))?;
    let part = folder.join(format!("fares-cutting-{}.{extension}", std::process::id()));
    let result = work(input, &part).and_then(|()| std::fs::rename(&part, output).map_err(ToolError::from));
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

fn cut_to(
    input: &Path,
    start: f64,
    end: f64,
    part: &Path,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(f32),
) -> Result<()> {
    // Without a decoder Windows might keep only the sound, so ask first.
    let readable = WindowsReader::open(input).map(|r| r.info());
    // Up to the end is safer said by not giving an end.
    let stop = readable.as_ref().ok().map_or(Some(end), |i| (end < i.duration - 0.5 / i.fps).then_some(end));
    // Keeping the format is quick and keeps the quality, but does not work with
    // every file (MKV, for one). Encoding it again does.
    let mut result = Err(ToolError::Other(format!("Windows cannot cut this video. {}", ffmpeg::HINT)));
    for encode in [false, true] {
        if readable.is_ok() && result.is_err() && !cancel.load(Ordering::Relaxed) {
            result = transcode(input, start, stop, part, encode, cancel, progress);
        }
    }
    if result.is_err() && !cancel.load(Ordering::Relaxed) && ffmpeg::available() {
        result = ffmpeg::cut(input, start, end, part, cancel, progress);
    }
    result
}

fn transcode(
    input: &Path,
    start: f64,
    end: Option<f64>,
    part: &Path,
    encode: bool,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(f32),
) -> Result<()> {
    let mut run = || -> windows::core::Result<std::result::Result<(), String>> {
        let source = StorageFile::GetFileFromPathAsync(&HSTRING::from(input))?.get()?;
        let profile = MediaEncodingProfile::CreateFromFileAsync(&source)?.get()?;
        let profile = if encode {
            common_format(&profile, input)?
        } else {
            profile.Container()?.SetSubtype(&MediaEncodingSubtypes::Mpeg4()?)?;
            profile
        };
        let folder = part.parent().unwrap_or(Path::new("."));
        let name = HSTRING::from(part.file_name().unwrap_or_default());
        let target = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(folder))?
            .get()?
            .CreateFileAsync(&name, CreationCollisionOption::ReplaceExisting)?
            .get()?;

        let ticks = |s: f64| TimeSpan { Duration: (s * 1e7).round() as i64 };
        let transcoder = MediaTranscoder::new()?;
        transcoder.SetAlwaysReencode(encode)?;
        transcoder.SetTrimStartTime(ticks(start))?;
        if let Some(end) = end {
            transcoder.SetTrimStopTime(ticks(end))?;
        }
        let prepared = transcoder.PrepareFileTranscodeAsync(&source, &target, &profile)?.get()?;
        if !prepared.CanTranscode()? {
            return Ok(Err(format!("Windows cannot cut this video ({:?})", prepared.FailureReason()?)));
        }
        let work = prepared.TranscodeAsync()?;
        let done = Arc::new(AtomicU32::new(0));
        let percent = done.clone();
        work.SetProgress(&AsyncActionProgressHandler::new(move |_, p: &f64| {
            percent.store(*p as u32, Ordering::Relaxed);
            Ok(())
        }))?;
        let info: IAsyncInfo = work.cast()?;
        while info.Status()? == AsyncStatus::Started {
            if cancel.load(Ordering::Relaxed) {
                info.Cancel()?;
                while info.Status()? == AsyncStatus::Started {
                    std::thread::sleep(Duration::from_millis(10));
                }
                return Ok(Err("Cancelled".into()));
            }
            progress(done.load(Ordering::Relaxed) as f32 / 100.0);
            std::thread::sleep(Duration::from_millis(30));
        }
        info.ErrorCode()?.ok()?;
        progress(1.0);
        Ok(Ok(()))
    };
    run().map_err(failed("Could not cut the video"))?.map_err(ToolError::Other)
}

/// H.264 with AAC, in the size and frame rate of `source`.
fn common_format(
    source: &MediaEncodingProfile,
    input: &Path,
) -> windows::core::Result<MediaEncodingProfile> {
    let old = source.Video()?;
    // H.264 needs even sizes.
    let (w, h) = (old.Width()? & !1, old.Height()? & !1);
    let rate = old.FrameRate()?;
    let (n, d) = match (rate.Numerator()?, rate.Denominator()?) {
        (n, d) if n > 0 && d > 0 => (n, d),
        _ => (30, 1),
    };
    // Not every file says how much data it uses, so take the average.
    let bytes = std::fs::metadata(input).map_or(0, |m| m.len());
    let seconds = VideoReader::open(input).map_or(0.0, |r| r.info().duration).max(0.1);
    let enough = w as f64 * h as f64 * n as f64 / d as f64 * 0.12;
    let bits = (bytes as f64 * 8.0 / seconds).clamp(enough, 100e6_f64.max(enough));

    let large = w.max(h) > 1920;
    let quality = if large { VideoEncodingQuality::Uhd2160p } else { VideoEncodingQuality::HD1080p };
    let profile = MediaEncodingProfile::CreateMp4(quality)?;
    let video = profile.Video()?;
    video.SetWidth(w)?;
    video.SetHeight(h)?;
    video.SetBitrate(bits as u32)?;
    video.FrameRate()?.SetNumerator(n)?;
    video.FrameRate()?.SetDenominator(d)?;
    if source.Audio().is_err() {
        profile.SetAudio(None)?;
    }
    Ok(profile)
}
