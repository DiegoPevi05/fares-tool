//! Second choice for videos Windows has no decoder for: the FFmpeg programs,
//! if they are installed.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, OnceLock};
use std::time::Duration;

use fares_core::{Result, ToolError};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::JobObjects::*;

use crate::convert::Format;
use crate::reader::{self, Frame, Info, Layout};

pub const HINT: &str = "Installing FFmpeg may help: winget install Gyan.FFmpeg.Essentials";
pub const CONVERT_HINT: &str = "Converting needs FFmpeg: winget install Gyan.FFmpeg.Essentials";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// How much earlier to begin in TV formats, in seconds: jumping lands between
/// key frames there, and pictures are damaged until the next one.
const LEAD: f64 = 6.0;
/// Reading on is quicker than starting again when the frame is this close.
const NEAR: f64 = 1.0;

fn error(what: &str, detail: &str) -> ToolError {
    ToolError::Other(format!("{what}: {}", detail.trim()))
}

/// Folder with ffmpeg.exe and ffprobe.exe.
fn folder() -> Option<&'static Path> {
    static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOLDER
        .get_or_init(|| {
            let mut places = vec![];
            if let Some(own) = std::env::current_exe().ok().as_deref().and_then(Path::parent) {
                places.push(own.to_owned());
            }
            places.extend(std::env::var_os("PATH").iter().flat_map(std::env::split_paths));
            // winget changes PATH, but programs already running do not notice.
            if let Some(local) = std::env::var_os("LOCALAPPDATA") {
                let packages = Path::new(&local).join("Microsoft/WinGet/Packages");
                let inside = |d: PathBuf| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path());
                for package in inside(packages) {
                    let name = package.file_name().unwrap_or_default().to_string_lossy();
                    if name.contains("FFmpeg") {
                        places.extend(inside(package).map(|version| version.join("bin")));
                    }
                }
            }
            places.into_iter().find(|p| {
                p.is_absolute() && p.join("ffmpeg.exe").is_file() && p.join("ffprobe.exe").is_file()
            })
        })
        .as_deref()
}

pub fn available() -> bool {
    folder().is_some()
}

fn command(program: &str) -> Result<Command> {
    let folder = folder().ok_or_else(|| ToolError::Other("FFmpeg is not installed".into()))?;
    let mut c = Command::new(folder.join(program));
    c.creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null());
    Ok(c)
}

/// Makes Windows end our FFmpeg processes when this program ends, however it ends.
fn tie_to_us(child: &Child) {
    static JOB: OnceLock<Option<isize>> = OnceLock::new();
    unsafe {
        let job = JOB.get_or_init(|| {
            let job = CreateJobObjectW(None, None).ok()?;
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = size_of_val(&limits) as u32;
            let limits = std::ptr::from_ref(&limits).cast();
            SetInformationJobObject(job, JobObjectExtendedLimitInformation, limits, size).ok()?;
            Some(job.0 as isize)
        });
        if let Some(job) = job {
            let _ = AssignProcessToJobObject(HANDLE(*job as *mut _), HANDLE(child.as_raw_handle()));
        }
    }
}

struct Running(Child);

impl Running {
    fn start(command: &mut Command) -> Result<Self> {
        let child = command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        tie_to_us(&child);
        Ok(Self(child))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Facts from ffprobe, such as `streams.stream.0.width`.
fn probe(path: &Path) -> Result<HashMap<String, String>> {
    let entries = "stream=codec_name,pix_fmt,height,avg_frame_rate,r_frame_rate,duration,color_space:format=duration,start_time,format_name";
    let out = command("ffprobe.exe")?
        .args(["-v", "error", "-select_streams", "V:0", "-show_entries", entries, "-of", "flat"])
        .arg("-i")
        .arg(path)
        .output()?;
    if !out.status.success() {
        return Err(error("Cannot read this video", last_line(&String::from_utf8_lossy(&out.stderr))));
    }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let facts: HashMap<_, _> = text
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.trim_matches('"').to_owned()))
        .collect();
    if !facts.contains_key("streams.stream.0.height") {
        return Err(ToolError::Other("There is no picture in this file".into()));
    }
    Ok(facts)
}

/// FFmpeg puts the file path before the reason.
fn last_line(text: &str) -> &str {
    let line = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("unknown reason");
    line.rsplit(": ").next().unwrap_or(line)
}

/// Square pixels, even sizes, and the usual colors for files that do not say.
fn filter(facts: &HashMap<String, String>) -> String {
    let get = |k: &str| facts.get(k).map(String::as_str).unwrap_or_default();
    let known = !matches!(get("streams.stream.0.color_space"), "" | "unknown" | "N/A");
    let large = get("streams.stream.0.height").parse().unwrap_or(0) >= 720;
    let colors = match (known, large) {
        (true, _) => "",
        (false, true) => ":in_color_matrix=bt709",
        (false, false) => ":in_color_matrix=bt601",
    };
    format!("scale=w=trunc(iw*sar/2)*2:h=trunc(ih/2)*2{colors}:out_color_matrix=bt709:out_range=tv,setsar=1")
}

fn lead(facts: &HashMap<String, String>) -> f64 {
    let format = facts.get("format.format_name").map_or("", String::as_str);
    if matches!(format, "mpegts" | "mpeg" | "mpegvideo") { LEAD } else { 0.0 }
}

/// Options before and after the input to begin at `start` exactly.
fn begin(start: f64, lead: f64) -> [String; 2] {
    // Slightly early: times are rounded, and the first frame must be in.
    let start = (start - 0.0005).max(0.0);
    let jump = (start - lead).max(0.0);
    [format!("{jump:.6}"), format!("{:.6}", start - jump)]
}

/// One FFmpeg process delivering frames one after the other.
struct Stream {
    // Before the process, so that it stops waiting for us to read.
    pictures: ChildStdout,
    /// Start time and size of each frame, in the order of `pictures`
    times: mpsc::Receiver<(f64, [usize; 2])>,
    _process: Running,
}

struct Picture {
    time: f64,
    size: [usize; 2],
    nv12: Vec<u8>,
}

impl Stream {
    fn start(path: &Path, filter: &str, from: f64) -> Result<Self> {
        let mut process = Running::start(
            command("ffmpeg.exe")?
                .args(["-hide_banner", "-nostats", "-copyts", "-ss", &format!("{from:.6}"), "-i"])
                .arg(path)
                .args(["-map", "0:V:0", "-an", "-fps_mode", "passthrough"])
                .args(["-vf", &format!("{filter},format=nv12,showinfo=checksum=0")])
                .args(["-f", "rawvideo", "pipe:1"]),
        )?;
        let pictures = process.0.stdout.take().ok_or_else(|| error("FFmpeg", "no output"))?;
        let notes = process.0.stderr.take().ok_or_else(|| error("FFmpeg", "no output"))?;
        let (tx, times) = mpsc::channel();
        std::thread::spawn(move || {
            // Read to the end even if nobody listens, or FFmpeg would wait.
            for line in BufReader::new(notes).split(b'\n').map_while(|l| l.ok()) {
                if let Some(frame) = parse_note(&String::from_utf8_lossy(&line)) {
                    let _ = tx.send(frame);
                }
            }
        });
        Ok(Self { pictures, times, _process: process })
    }

    /// None at the end of the video.
    fn next(&mut self) -> Result<Option<Picture>> {
        let Ok((time, size)) = self.times.recv() else { return Ok(None) };
        let mut nv12 = vec![0; size[0] * size[1] * 3 / 2];
        match self.pictures.read_exact(&mut nv12) {
            Ok(()) => Ok(Some(Picture { time, size, nv12 })),
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}

/// `[Parsed_showinfo...] n: 0 pts: 512 pts_time:0.04 ... s:1920x1080 ...`
fn parse_note(line: &str) -> Option<(f64, [usize; 2])> {
    if !line.contains("showinfo") {
        return None;
    }
    let after = |key: &str| line.split_once(key)?.1.split_whitespace().next();
    let time = after(" pts_time:")?.parse().ok()?;
    let (w, h) = after(" s:")?.split_once('x')?;
    Some((time, [w.parse().ok()?, h.parse().ok()?]))
}

pub struct Reader {
    path: PathBuf,
    filter: String,
    lead: f64,
    info: Info,
    /// Files can count from another time than 0.
    zero: f64,
    stream: Option<Stream>,
    current: Option<Picture>,
    next: Option<Picture>,
}

impl Reader {
    pub fn open(path: &Path) -> Result<Self> {
        let path = std::path::absolute(path)?;
        let facts = probe(&path)?;
        let number = |k: &str| facts.get(k).and_then(|v| v.parse::<f64>().ok());
        let rate = |k: &str| {
            let (n, d) = facts.get(k)?.split_once('/')?;
            let fps = n.parse::<f64>().ok()? / d.parse::<f64>().ok()?;
            (fps.is_finite() && fps > 0.0 && fps < 1000.0).then_some(fps)
        };
        let fps = rate("streams.stream.0.avg_frame_rate").or(rate("streams.stream.0.r_frame_rate"));
        let duration = number("format.duration").or(number("streams.stream.0.duration"));
        let mut reader = Self {
            filter: filter(&facts),
            lead: lead(&facts),
            info: Info { duration: duration.unwrap_or(0.0), width: 0, height: 0, fps: fps.unwrap_or(30.0) },
            zero: number("format.start_time").unwrap_or(0.0),
            path,
            stream: None,
            current: None,
            next: None,
        };
        reader.go(0.0)?;
        let first = reader.current.as_ref().ok_or_else(|| ToolError::Other("Cannot read this video".into()))?;
        [reader.info.width, reader.info.height] = first.size.map(|v| v as u32);
        Ok(reader)
    }

    pub fn info(&self) -> Info {
        self.info
    }

    fn read(&mut self) -> Result<Option<Picture>> {
        let zero = self.zero;
        let picture = self.stream.as_mut().map_or(Ok(None), Stream::next)?;
        Ok(picture.map(|p| Picture { time: p.time - zero, ..p }))
    }

    /// See `VideoReader::go`.
    pub fn go(&mut self, seconds: f64) -> Result<f64> {
        let mut wanted = seconds.max(0.0) + 0.0005;
        if self.info.duration > 0.0 {
            wanted = wanted.min(self.info.duration);
        }
        let near = self.current.as_ref().is_some_and(|c| c.time <= wanted && wanted - c.time < NEAR);
        if !near {
            // FFmpeg starts with the first frame after the given time, so ask
            // for a little earlier, and more if frames are far apart.
            for back in [2.5 / self.info.fps + self.lead, 2.0 + self.lead, 15.0, f64::MAX] {
                let from = (wanted - back).max(0.0);
                (self.current, self.next) = (None, None);
                self.stream = Some(Stream::start(&self.path, &self.filter, from)?);
                self.current = self.read()?;
                if from == 0.0 || self.current.as_ref().is_some_and(|c| c.time <= wanted) {
                    break;
                }
            }
        }
        loop {
            if self.next.is_none() {
                self.next = self.read()?;
            }
            match &self.next {
                Some(n) if n.time <= wanted => self.current = self.next.take(),
                _ => break,
            }
        }
        let current = self.current.as_ref();
        current.map(|c| c.time).ok_or_else(|| ToolError::Other("Cannot read this part of the video".into()))
    }

    pub fn next_time(&self) -> Option<f64> {
        self.next.as_ref().map(|n| n.time)
    }

    pub fn picture(&self, max_side: Option<usize>) -> Result<Frame> {
        let c = self.current.as_ref().ok_or_else(|| ToolError::Other("There is no picture at this point".into()))?;
        if max_side.is_none() {
            return self.full_picture(c);
        }
        let layout = Layout { coded: c.size, visible: [0, 0, c.size[0], c.size[1]], bt709: true, ..Default::default() };
        let (width, height, rgba) =
            reader::convert(&c.nv12, &layout, max_side).ok_or_else(|| ToolError::Other("Unexpected picture format".into()))?;
        Ok(Frame { time: c.time, width, height, rgba })
    }

    /// Read once more without going through NV12, which halves the color detail.
    fn full_picture(&self, c: &Picture) -> Result<Frame> {
        let [jump, _] = begin(c.time, self.lead);
        // By the time in the file, as FFmpeg counts anew without the sound.
        let wanted = c.time + self.zero - 0.0005;
        let filter = format!("select=gte(t\\,{wanted:.6}),{},format=yuv444p,format=rgba", self.filter);
        let out = command("ffmpeg.exe")?
            .args(["-v", "error", "-copyts", "-ss", &jump, "-i"])
            .arg(&self.path)
            .args(["-map", "0:V:0", "-frames:v", "1", "-fps_mode", "passthrough", "-vf", &filter])
            .args(["-f", "rawvideo", "pipe:1"])
            .output()?;
        let [width, height] = c.size;
        if out.stdout.len() != width * height * 4 {
            return Err(error("Cannot read the picture", last_line(&String::from_utf8_lossy(&out.stderr))));
        }
        Ok(Frame { time: c.time, width, height, rgba: out.stdout })
    }
}

/// Encode a part as H.264 MP4. See `crate::cut`.
pub fn cut(
    input: &Path,
    start: f64,
    end: f64,
    part: &Path,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(f32),
) -> Result<()> {
    let facts = probe(input)?;
    let (filter, [jump, skip]) = (filter(&facts), begin(start, lead(&facts)));
    let length = end - start;
    let mut c = command("ffmpeg.exe")?;
    c.args(["-ss", &jump, "-i"])
        .arg(input)
        .args(["-ss", &skip, "-t", &format!("{length:.6}"), "-map", "0:V:0", "-map", "0:a:0?", "-vf", &filter])
        .args(H264)
        .args(["-crf", "16", "-c:a", "aac", "-b:a", "256k", "-movflags", "+faststart", "-f", "mp4"]);
    write(c, part, length, cancel, progress)
}

// Windows shows the picture late if frames are stored out of order (-bf).
const H264: [&str; 10] =
    ["-c:v", "libx264", "-preset", "medium", "-pix_fmt", "yuv420p", "-bf", "0", "-colorspace", "bt709"];

fn sound_codec(path: &Path) -> Result<Option<String>> {
    let out = command("ffprobe.exe")?
        .args(["-v", "error", "-select_streams", "a:0", "-show_entries", "stream=codec_name", "-of", "csv=p=0", "-i"])
        .arg(path)
        .output()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let name = text.lines().next().unwrap_or_default().trim_matches([',', ' ']);
    Ok((!name.is_empty()).then(|| name.to_owned()))
}

/// See `crate::convert`.
pub fn convert(
    input: &Path,
    part: Option<(f64, f64)>,
    format: Format,
    output: &Path,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(f32),
) -> Result<()> {
    use Format::*;
    let facts = probe(input)?;
    let fact = |k: &str| facts.get(k).map_or("", String::as_str);
    let sound = sound_codec(input)?;
    let only_sound = matches!(format, Mp3 | Wav);
    if only_sound && sound.is_none() {
        return Err(ToolError::Other("This video has no sound".into()));
    }
    let mut c = command("ffmpeg.exe")?;
    let length = match part {
        Some((start, end)) => {
            let [jump, skip] = begin(start, lead(&facts));
            c.args(["-ss", &jump, "-i"]).arg(input).args(["-ss", &skip, "-t", &format!("{:.6}", end - start)]);
            end - start
        }
        None => {
            c.arg("-i").arg(input);
            fact("format.duration").parse().unwrap_or(f64::INFINITY)
        }
    };
    if only_sound {
        // Silence first if the sound begins later than the picture.
        c.args(["-map", "0:a:0", "-af", "aresample=async=1:first_pts=0"]);
    } else {
        c.args(["-map", "0:V:0"]);
        if format != Gif {
            c.args(["-map", "0:a:0?"]);
        }
    }
    let filter = filter(&facts);
    if matches!(format, Avi | Wmv) {
        // Their sound begins with some silence. Do not move the picture for it.
        c.args(["-avoid_negative_ts", "disabled"]);
    }
    match format {
        Mp4 | Mov | Mkv => {
            // Already the right kind of picture: only the container changes.
            let fits = fact("streams.stream.0.codec_name") == "h264"
                && matches!(fact("streams.stream.0.pix_fmt"), "yuv420p" | "yuvj420p");
            if part.is_none() && fits {
                c.args(["-c:v", "copy"]);
            } else {
                c.args(["-vf", &filter]).args(H264).args(["-crf", "18"]);
            }
            if part.is_none() && sound.as_deref() == Some("aac") {
                c.args(["-c:a", "copy"]);
            } else {
                c.args(["-c:a", "aac", "-b:a", "256k"]);
            }
            if format != Mkv {
                c.args(["-movflags", "+faststart"]);
            }
        }
        Webm => {
            c.args(["-vf", &filter, "-c:v", "libvpx-vp9", "-crf", "30", "-b:v", "0", "-pix_fmt", "yuv420p"])
                .args(["-row-mt", "1", "-deadline", "good", "-cpu-used", "4", "-colorspace", "bt709"])
                .args(["-c:a", "libopus", "-b:a", "160k", "-ac", "2", "-ar", "48000"]);
        }
        Avi => {
            c.args(["-vf", &filter, "-c:v", "mpeg4", "-q:v", "3", "-vtag", "xvid", "-pix_fmt", "yuv420p"])
                .args(["-c:a", "libmp3lame", "-b:a", "192k", "-ac", "2", "-ar", "48000"]);
        }
        Wmv => {
            c.args(["-vf", &filter, "-c:v", "wmv2", "-q:v", "3", "-pix_fmt", "yuv420p"])
                .args(["-c:a", "wmav2", "-b:a", "192k", "-ac", "2", "-ar", "48000"]);
        }
        Gif => {
            // Smaller and with fewer frames, or files become enormous. Colors
            // are chosen for each frame: for all at once, FFmpeg would keep
            // the whole video in memory.
            let filter = format!(
                "fps=min(15\\,source_fps),{filter},\
                 scale=w=min(640\\,iw):h=min(640\\,ih):force_original_aspect_ratio=decrease:force_divisible_by=2:flags=lanczos,\
                 split[a][b];[a]palettegen=stats_mode=single[p];[b][p]paletteuse=new=1:dither=bayer:bayer_scale=4"
            );
            c.args(["-vf", &filter, "-loop", "0"]);
        }
        Mp3 => {
            c.args(["-c:a", "libmp3lame", "-q:a", "0", "-ac", "2", "-ar", "48000"]);
        }
        Wav => {
            c.args(["-c:a", "pcm_s16le"]);
        }
    }
    write(c, output, length, cancel, progress)
}

/// Run `command` with `output` as its last argument.
fn write(
    mut command: Command,
    output: &Path,
    length: f64,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(f32),
) -> Result<()> {
    let mut process =
        Running::start(command.args(["-v", "error", "-nostats", "-progress", "pipe:1", "-y"]).arg(output))?;
    let report = process.0.stdout.take().ok_or_else(|| error("FFmpeg", "no output"))?;
    let mut errors = process.0.stderr.take().ok_or_else(|| error("FFmpeg", "no output"))?;
    let errors = std::thread::spawn(move || {
        let mut all = vec![];
        let _ = errors.read_to_end(&mut all);
        String::from_utf8_lossy(&all).into_owned()
    });
    let (tx, done) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(report).lines().map_while(|l| l.ok()) {
            if let Some(us) = line.strip_prefix("out_time_us=").and_then(|v| v.parse::<f64>().ok()) {
                let _ = tx.send(us / 1e6);
            }
        }
    });
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(ToolError::Other("Cancelled".into()));
        }
        if let Some(status) = process.0.try_wait()? {
            break status;
        }
        if let Ok(seconds) = done.recv_timeout(Duration::from_millis(30)) {
            progress((seconds / length).clamp(0.0, 1.0) as f32);
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    if !status.success() {
        return Err(error("Could not write the video", last_line(&errors.join().unwrap_or_default())));
    }
    progress(1.0);
    Ok(())
}

/// The sound as a file Windows can play. The caller deletes it.
pub fn sound(input: &Path) -> Result<PathBuf> {
    let folder = std::env::temp_dir().join("fares");
    std::fs::create_dir_all(&folder)?;
    // Left over from windows that were closed while this was running.
    for old in std::fs::read_dir(&folder)?.flatten() {
        let day = Duration::from_secs(24 * 3600);
        let age = old.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if old.file_name().to_string_lossy().starts_with("sound-") && age.is_some_and(|a| a > day) {
            let _ = std::fs::remove_file(old.path());
        }
    }
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let file = folder.join(format!("sound-{}-{n}.flac", std::process::id()));
    let mut process = Running::start(
        command("ffmpeg.exe")?
            .args(["-v", "error", "-nostats", "-y", "-i"])
            .arg(input)
            // Silence first if the sound begins later than the picture.
            .args(["-map", "0:a:0", "-af", "aresample=async=1:first_pts=0", "-ac", "2", "-ar", "48000"])
            .args(["-sample_fmt", "s16", "-c:a", "flac"])
            .arg(&file),
    )?;
    let mut errors = String::new();
    if let Some(mut e) = process.0.stderr.take() {
        let _ = e.read_to_string(&mut errors);
    }
    if process.0.wait()?.success() {
        Ok(file)
    } else {
        let _ = std::fs::remove_file(&file);
        Err(error("There is no sound", last_line(&errors)))
    }
}

/// For tests: let FFmpeg turn a video into another format.
#[doc(hidden)]
pub fn make(input: &Path, options: &[&str], output: &Path) -> bool {
    let run = |mut c: Command| c.args(["-v", "error", "-y", "-i"]).arg(input).args(options).arg(output).status();
    command("ffmpeg.exe").is_ok_and(|c| run(c).is_ok_and(|s| s.success()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_notes_of_ffmpeg() {
        let line = "[Parsed_showinfo_3 @ 0000] n:   0 pts:  12800 pts_time:1.0333 duration:    512 fmt:nv12 sar:1/1 s:1920x1072 i:P iskey:1";
        assert_eq!(parse_note(line), Some((1.0333, [1920, 1072])));
        assert_eq!(parse_note("[Parsed_showinfo_3 @ 0000] config in time_base: 1/12800"), None);
        assert_eq!(last_line("C:\\a: b.mp4: Invalid data found\n"), "Invalid data found");
    }
}
