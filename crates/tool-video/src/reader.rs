//! Frame-exact reading with a Media Foundation source reader.

use std::path::Path;

use fares_core::{Result, ToolError};
use windows::core::{Interface, GUID, HSTRING, PROPVARIANT};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
    D3D11_SDK_VERSION,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

use crate::ffmpeg;

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const ALL: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
const SOURCE: u32 = MF_SOURCE_READER_MEDIASOURCE.0 as u32;
/// Media Foundation counts in units of 100 ns.
const TICKS: f64 = 1e7;
/// Reading on is quicker than seeking when the wanted frame is this close.
const NEAR: i64 = 5_000_000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Info {
    /// Seconds
    pub duration: f64,
    /// As shown, after rotation
    pub width: u32,
    pub height: u32,
    pub fps: f64,
}

pub struct Frame {
    /// Seconds from the start of the video.
    pub time: f64,
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

struct Sample {
    time: i64,
    data: IMFSample,
}

/// How to turn the decoder's output into a picture.
#[derive(Clone, Copy, Default)]
pub(crate) struct Layout {
    /// Size of the buffer, which can be larger than the picture.
    pub coded: [usize; 2],
    /// Visible part: x, y, width, height
    pub visible: [usize; 4],
    pub bt709: bool,
    pub full_range: bool,
    /// Clockwise quarter turns needed to show it upright.
    pub turns: u32,
}

pub(crate) struct WindowsReader {
    reader: IMFSourceReader,
    layout: Layout,
    info: Info,
    current: Option<Sample>,
    next: Option<Sample>,
    ended: bool,
}

pub(crate) fn failed(what: &str) -> impl Fn(windows::core::Error) -> ToolError + '_ {
    move |e| ToolError::Other(format!("{what}: {}", e.message()))
}

/// Media Foundation stays started until the process ends.
pub(crate) fn start_media_foundation() -> Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(failed("Windows media support is missing"))
    }
}

unsafe fn graphics_card() -> windows::core::Result<IMFDXGIDeviceManager> {
    let mut device = None;
    let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
    let (kind, none) = (D3D_DRIVER_TYPE_HARDWARE, HMODULE::default());
    D3D11CreateDevice(None, kind, none, flags, None, D3D11_SDK_VERSION, Some(&mut device), None, None)?;
    let device = device.ok_or_else(windows::core::Error::empty)?;
    // The decoder uses it from its own threads.
    let _ = device.cast::<ID3D10Multithread>()?.SetMultithreadProtected(true);
    let (mut token, mut manager) = (0, None);
    MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
    let manager = manager.ok_or_else(windows::core::Error::empty)?;
    manager.ResetDevice(&device, token)?;
    Ok(manager)
}

/// Name of the formats Windows has no decoder for, to explain the error.
unsafe fn format_name(path: &Path) -> Option<&'static str> {
    let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), None).ok()?;
    let native = reader.GetNativeMediaType(VIDEO, 0).ok()?;
    let code = native.GetGUID(&MF_MT_SUBTYPE).ok()?.data1.to_le_bytes();
    match &code {
        b"apcn" | b"apch" | b"apcs" | b"apco" | b"ap4h" | b"ap4x" | b"ncpa" | b"hcpa" | b"scpa"
        | b"ocpa" | b"h4pa" | b"x4pa" => Some("Apple ProRes"),
        b"H264" => match native.GetUINT32(&MF_MT_MPEG2_PROFILE).ok()? {
            110 => Some("H.264 10-bit"),
            122 => Some("H.264 4:2:2"),
            244 => Some("H.264 4:4:4"),
            _ => None,
        },
        _ => None,
    }
}

fn pair(t: &IMFMediaType, key: &GUID) -> Option<[u32; 2]> {
    let v = unsafe { t.GetUINT64(key) }.ok()?;
    Some([(v >> 32) as u32, v as u32])
}

/// Belongs to the thread that opened it.
pub struct VideoReader(Engine);

enum Engine {
    Windows(WindowsReader),
    Ffmpeg(ffmpeg::Reader),
}

impl VideoReader {
    /// With Windows' own decoders if possible, otherwise with FFmpeg.
    pub fn open(path: &Path) -> Result<Self> {
        match WindowsReader::open(path) {
            Ok(r) => Ok(Self(Engine::Windows(r))),
            Err(_) if ffmpeg::available() => Self::open_with_ffmpeg(path),
            Err(e) => Err(ToolError::Other(format!("{e}. {}", ffmpeg::HINT))),
        }
    }

    #[doc(hidden)]
    pub fn open_with_ffmpeg(path: &Path) -> Result<Self> {
        ffmpeg::Reader::open(path).map(|r| Self(Engine::Ffmpeg(r)))
    }

    pub fn uses_ffmpeg(&self) -> bool {
        matches!(self.0, Engine::Ffmpeg(_))
    }

    pub fn info(&self) -> Info {
        match &self.0 {
            Engine::Windows(r) => r.info(),
            Engine::Ffmpeg(r) => r.info(),
        }
    }

    /// The frame shown at `seconds`. With `max_side`, larger pictures are
    /// reduced for display.
    pub fn frame_at(&mut self, seconds: f64, max_side: Option<usize>) -> Result<Frame> {
        self.go(seconds)?;
        self.picture(max_side)
    }

    /// Move to the frame shown at `seconds` and return when it starts.
    pub fn go(&mut self, seconds: f64) -> Result<f64> {
        match &mut self.0 {
            Engine::Windows(r) => r.go(seconds),
            Engine::Ffmpeg(r) => r.go(seconds),
        }
    }

    /// Start time of the frame after the current one, if there is one.
    pub fn next_time(&self) -> Option<f64> {
        match &self.0 {
            Engine::Windows(r) => r.next_time(),
            Engine::Ffmpeg(r) => r.next_time(),
        }
    }

    /// The current frame.
    pub fn picture(&self, max_side: Option<usize>) -> Result<Frame> {
        match &self.0 {
            Engine::Windows(r) => r.picture(max_side),
            Engine::Ffmpeg(r) => r.picture(max_side),
        }
    }
}

impl WindowsReader {
    pub fn open(path: &Path) -> Result<Self> {
        start_media_foundation()?;
        // The graphics card is much faster with large videos, but does not
        // know every format; Windows' own decoders are the second choice.
        let attempt = |hardware| unsafe {
            let mut reader = Self::open_in(path, hardware)?;
            reader.go_to(0)?;
            // Many videos begin a few frames late, which the stated duration
            // leaves out. Without this the last frames could not be reached.
            let late = reader.current.as_ref().map_or(0, |c| c.time.max(0));
            reader.info.duration += late as f64 / TICKS;
            Ok(reader)
        };
        attempt(true).or_else(|_| attempt(false)).map_err(|e| {
            match unsafe { format_name(path) } {
                Some(name) => ToolError::Other(format!("Windows cannot read this kind of video ({name})")),
                None => failed("Windows cannot read this video")(e),
            }
        })
    }

    unsafe fn open_in(path: &Path, hardware: bool) -> windows::core::Result<Self> {
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 1)?;
        if let Some(a) = &attributes {
            // Lets it convert 10-bit video too.
            a.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            if hardware {
                a.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &graphics_card()?)?;
                a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            }
        }
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), attributes.as_ref())?;
        reader.SetStreamSelection(ALL, false)?;
        reader.SetStreamSelection(VIDEO, true)?;
        let native = reader.GetNativeMediaType(VIDEO, 0)?;
        let wanted = MFCreateMediaType()?;
        wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        reader.SetCurrentMediaType(VIDEO, None, &wanted)?;

        let duration = reader.GetPresentationAttribute(SOURCE, &MF_PD_DURATION)?;
        let duration = u64::try_from(&duration).unwrap_or(0) as f64 / TICKS;
        let fps = match pair(&native, &MF_MT_FRAME_RATE) {
            Some([n, d]) if n > 0 && d > 0 => n as f64 / d as f64,
            _ => 30.0,
        };
        let mut out = Self {
            reader,
            layout: Layout::default(),
            info: Info { duration, width: 0, height: 0, fps },
            current: None,
            next: None,
            ended: false,
        };
        out.read_layout()?;
        Ok(out)
    }

    unsafe fn read_layout(&mut self) -> windows::core::Result<()> {
        let t = self.reader.GetCurrentMediaType(VIDEO)?;
        let [w, h] = pair(&t, &MF_MT_FRAME_SIZE).unwrap_or_default().map(|v| v as usize);
        let mut visible = [0, 0, w, h];
        let mut area = MFVideoArea::default();
        let bytes = std::slice::from_raw_parts_mut(
            (&mut area as *mut MFVideoArea).cast::<u8>(),
            size_of::<MFVideoArea>(),
        );
        if t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None).is_ok() {
            let (x, y) = (area.OffsetX.value.max(0) as usize, area.OffsetY.value.max(0) as usize);
            let (vw, vh) = (area.Area.cx.max(0) as usize, area.Area.cy.max(0) as usize);
            if vw > 0 && vh > 0 && x + vw <= w && y + vh <= h {
                visible = [x, y, vw, vh];
            }
        }
        let matrix = t.GetUINT32(&MF_MT_YUV_MATRIX).unwrap_or(0) as i32;
        let turns = t.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0) / 90 % 4;
        self.layout = Layout {
            coded: [w, h],
            visible,
            bt709: match matrix {
                m if m == MFVideoTransferMatrix_BT601.0 => false,
                m if m == MFVideoTransferMatrix_BT709.0 => true,
                _ => h >= 720,
            },
            full_range: t.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE).unwrap_or(0) as i32
                == MFNominalRange_0_255.0,
            turns,
        };
        let [_, _, vw, vh] = visible.map(|v| v as u32);
        (self.info.width, self.info.height) = if turns % 2 == 1 { (vh, vw) } else { (vw, vh) };
        Ok(())
    }

    pub fn info(&self) -> Info {
        self.info
    }

    unsafe fn read(&mut self) -> windows::core::Result<Option<Sample>> {
        while !self.ended {
            let (mut flags, mut time, mut data) = (0u32, 0i64, None);
            self.reader.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut time), Some(&mut data))?;
            if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                self.read_layout()?;
            }
            self.ended = flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0;
            if let Some(data) = data {
                return Ok(Some(Sample { time, data }));
            }
        }
        Ok(None)
    }

    unsafe fn seek(&mut self, ticks: i64) -> windows::core::Result<()> {
        (self.current, self.next, self.ended) = (None, None, false);
        self.reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(ticks.max(0)))
    }

    /// Move to the frame shown at `ticks`: the last one that starts by then.
    unsafe fn go_to(&mut self, ticks: i64) -> windows::core::Result<()> {
        let near = self.current.as_ref().is_some_and(|c| c.time <= ticks && ticks - c.time < NEAR);
        if !near {
            // Seeking can end up too late or, near the end, fail: then try earlier.
            for back in [0, 20_000_000, 100_000_000, i64::MAX] {
                let from = ticks.saturating_sub(back).max(0);
                match self.seek(from) {
                    Err(e) if from == 0 => return Err(e),
                    Err(_) => continue,
                    Ok(()) => self.current = self.read()?,
                }
                if from == 0 || self.current.as_ref().is_some_and(|c| c.time <= ticks) {
                    break;
                }
            }
        }
        loop {
            if self.next.is_none() {
                self.next = self.read()?;
            }
            match &self.next {
                Some(n) if n.time <= ticks => self.current = self.next.take(),
                _ => return Ok(()),
            }
        }
    }

    /// Move to the frame shown at `seconds` and return when it starts.
    pub fn go(&mut self, seconds: f64) -> Result<f64> {
        // Times are rounded in files, so allow for a little less than exact.
        let ticks = (seconds.clamp(0.0, self.info.duration.max(0.0)) * TICKS) as i64 + 5_000;
        unsafe { self.go_to(ticks) }.map_err(failed("Cannot read this part of the video"))?;
        Ok(self.current.as_ref().map_or(0.0, |s| s.time as f64 / TICKS))
    }

    /// Start time of the frame after the current one, if there is one.
    pub fn next_time(&self) -> Option<f64> {
        self.next.as_ref().map(|s| s.time as f64 / TICKS)
    }

    /// The current frame.
    pub fn picture(&self, max_side: Option<usize>) -> Result<Frame> {
        let sample = self
            .current
            .as_ref()
            .ok_or_else(|| ToolError::Other("There is no picture at this point".into()))?;
        unsafe {
            let buffer = sample.data.ConvertToContiguousBuffer().map_err(failed("Cannot read the picture"))?;
            let (mut data, mut len) = (std::ptr::null_mut(), 0);
            buffer.Lock(&mut data, None, Some(&mut len)).map_err(failed("Cannot read the picture"))?;
            let bytes = std::slice::from_raw_parts(data, len as usize);
            let picture = convert(bytes, &self.layout, max_side);
            let _ = buffer.Unlock();
            let (width, height, rgba) =
                picture.ok_or_else(|| ToolError::Other("Unexpected picture format".into()))?;
            Ok(Frame { time: sample.time as f64 / TICKS, width, height, rgba })
        }
    }
}

/// NV12 to upright RGBA, taking every n-th pixel if it exceeds `max_side`.
pub(crate) fn convert(nv12: &[u8], l: &Layout, max_side: Option<usize>) -> Option<(usize, usize, Vec<u8>)> {
    let [cw, ch] = l.coded;
    let [vx, vy, vw, vh] = l.visible;
    if vw == 0 || vh == 0 || nv12.len() < cw * ch * 3 / 2 {
        return None;
    }
    let (luma, chroma) = nv12.split_at(cw * ch);
    let step = max_side.map_or(1, |m| vw.max(vh).div_ceil(m.max(1)));
    let (sw, sh) = (vw / step, vh / step);
    let (w, h) = if l.turns % 2 == 1 { (sh, sw) } else { (sw, sh) };

    // Fixed point with 16 bits
    let fix = |v: f64| (v * 65536.0).round() as i32;
    let (offset, ky, kc) =
        if l.full_range { (0, 1.0, 1.0) } else { (16, 255.0 / 219.0, 255.0 / 224.0) };
    let (kr, kb) = if l.bt709 { (0.2126, 0.0722) } else { (0.299, 0.114) };
    let kg = 1.0 - kr - kb;
    let ky = fix(ky);
    let rv = fix(2.0 * (1.0 - kr) * kc);
    let bu = fix(2.0 * (1.0 - kb) * kc);
    let gu = fix(2.0 * kb * (1.0 - kb) / kg * kc);
    let gv = fix(2.0 * kr * (1.0 - kr) / kg * kc);

    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let (sx, sy) = match l.turns {
                1 => (y, sh - 1 - x),
                2 => (sw - 1 - x, sh - 1 - y),
                3 => (sw - 1 - y, x),
                _ => (x, y),
            };
            let (px, py) = (vx + sx * step, vy + sy * step);
            let c = (py / 2) * cw + (px & !1);
            let l = (luma[py * cw + px] as i32 - offset) * ky + 32768;
            let (u, v) = (chroma[c] as i32 - 128, chroma[c + 1] as i32 - 128);
            let byte = |v: i32| (v >> 16).clamp(0, 255) as u8;
            rgba.extend([byte(l + rv * v), byte(l - gu * u - gv * v), byte(l + bu * u), 255]);
        }
    }
    Some((w, h, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_the_picture_clockwise() {
        // 4x2, brightness rises to the right in the first row.
        let mut nv12 = vec![16, 50, 90, 130, 170, 190, 210, 235];
        nv12.extend([128; 4]);
        let at = |turns| {
            let l = Layout { coded: [4, 2], visible: [0, 0, 4, 2], turns, ..Default::default() };
            let (w, h, p) = convert(&nv12, &l, None).unwrap();
            (w, h, p[0], p[(w - 1) * 4])
        };
        let (w, h, left, right) = at(0);
        assert_eq!((w, h, left), (4, 2, 0));
        let (w1, h1, left1, right1) = at(1);
        // The lower left corner goes to the upper left, the upper left to the right.
        assert_eq!((w1, h1, right1), (2, 4, left));
        assert!(left1 > right);
        assert_eq!(at(2).2, 255);
        assert_eq!((at(3).2, at(3).0), (right, 2));
    }
}
