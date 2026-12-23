//! Makes a video for tests: every frame shows its own number, and the sound
//! starts at a known time.

use std::path::Path;

use windows::core::{Result, GUID, HSTRING};
use windows::Win32::Media::MediaFoundation::*;

use crate::reader::start_media_foundation;

pub const W: usize = 640;
pub const H: usize = 360;
pub const FPS: usize = 30;
pub const FRAMES: usize = 180;
const RATE: usize = 48_000;
/// The tone begins here, in seconds.
pub const TONE: f64 = 3.0;

fn media_type(major: &GUID, sub: &GUID, numbers: &[(&GUID, u32)], pairs: &[(&GUID, u32, u32)]) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, major)?;
        t.SetGUID(&MF_MT_SUBTYPE, sub)?;
        for (key, v) in numbers {
            t.SetUINT32(*key, *v)?;
        }
        for (key, a, b) in pairs {
            t.SetUINT64(*key, (*a as u64) << 32 | *b as u64)?;
        }
        Ok(t)
    }
}

fn sample(bytes: &[u8], time: i64, duration: i64) -> Result<IMFSample> {
    unsafe {
        let buffer = MFCreateMemoryBuffer(bytes.len() as u32)?;
        let mut to = std::ptr::null_mut();
        buffer.Lock(&mut to, None, None)?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(bytes.len() as u32)?;
        let s = MFCreateSample()?;
        s.AddBuffer(&buffer)?;
        s.SetSampleTime(time)?;
        s.SetSampleDuration(duration)?;
        Ok(s)
    }
}

/// Eight stripes, black or white, are the bits of the frame number.
fn picture(n: usize) -> Vec<u8> {
    let mut p = vec![128u8; W * H * 3 / 2];
    for y in 0..H {
        for x in 0..W {
            p[y * W + x] = if n >> (x * 8 / W) & 1 == 1 { 235 } else { 16 };
        }
    }
    p
}

/// Frame number shown by an upright picture of this video.
pub fn number(width: usize, height: usize, rgba: &[u8]) -> usize {
    let middle = height / 2 * width;
    (0..8).filter(|b| rgba[(middle + b * width / 8 + width / 16) * 4] > 128).map(|b| 1 << b).sum()
}

/// `rotation` is the note phones add to videos recorded upright, in degrees.
pub fn make(path: &Path, rotation: u32) -> Result<()> {
    unsafe {
        let _ = start_media_foundation();
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, None)?;
        let size = [(&MF_MT_FRAME_SIZE, W as u32, H as u32), (&MF_MT_FRAME_RATE, FPS as u32, 1), (&MF_MT_PIXEL_ASPECT_RATIO, 1, 1)];
        let progressive = (&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32);
        // Few key frames, as in real videos: cuts must work between them.
        let coded = [progressive, (&MF_MT_AVG_BITRATE, 2_000_000), (&MF_MT_MAX_KEYFRAME_SPACING, 75), (&MF_MT_VIDEO_ROTATION, rotation)];
        let video = writer.AddStream(&media_type(&MFMediaType_Video, &MFVideoFormat_H264, &coded, &size)?)?;
        writer.SetInputMediaType(video, &media_type(&MFMediaType_Video, &MFVideoFormat_NV12, &[progressive], &size)?, None)?;
        let sound = [(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE as u32), (&MF_MT_AUDIO_NUM_CHANNELS, 1), (&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)];
        let mut coded = sound.to_vec();
        coded.push((&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 16_000));
        let audio = writer.AddStream(&media_type(&MFMediaType_Audio, &MFAudioFormat_AAC, &coded, &[])?)?;
        writer.SetInputMediaType(audio, &media_type(&MFMediaType_Audio, &MFAudioFormat_PCM, &sound, &[])?, None)?;
        writer.BeginWriting()?;
        let at = |n: usize| (n * 10_000_000 / FPS) as i64;
        for n in 0..FRAMES {
            writer.WriteSample(video, &sample(&picture(n), at(n), at(n + 1) - at(n))?)?;
            let per = RATE / FPS;
            let pcm: Vec<u8> = (n * per..(n + 1) * per)
                .flat_map(|i| {
                    let t = i as f64 / RATE as f64;
                    let v = if t < TONE { 0.0 } else { (t * 440.0 * std::f64::consts::TAU).sin() * 12000.0 };
                    (v as i16).to_le_bytes()
                })
                .collect();
            writer.WriteSample(audio, &sample(&pcm, at(n), at(n + 1) - at(n))?)?;
        }
        writer.Finalize()
    }
}

/// When the sound becomes loud, in seconds.
pub fn tone_start(path: &Path) -> Result<f64> {
    const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
    unsafe {
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), None)?;
        let pcm = [(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16), (&MF_MT_AUDIO_NUM_CHANNELS, 1), (&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE as u32)];
        reader.SetCurrentMediaType(AUDIO, None, &media_type(&MFMediaType_Audio, &MFAudioFormat_PCM, &pcm, &[])?)?;
        loop {
            let (mut flags, mut time, mut s) = (0, 0, None);
            reader.ReadSample(AUDIO, 0, None, Some(&mut flags), Some(&mut time), Some(&mut s))?;
            if let Some(s) = s {
                let b = s.ConvertToContiguousBuffer()?;
                let (mut p, mut len) = (std::ptr::null_mut(), 0);
                b.Lock(&mut p, None, Some(&mut len))?;
                let v = std::slice::from_raw_parts(p.cast::<i16>(), len as usize / 2);
                let loud = v.iter().position(|v| v.unsigned_abs() > 4000);
                b.Unlock()?;
                if let Some(i) = loud {
                    return Ok(time as f64 / 1e7 + i as f64 / RATE as f64);
                }
            }
            assert_eq!(flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32, 0, "no sound");
        }
    }
}

