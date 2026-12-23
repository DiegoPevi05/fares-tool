#![cfg(windows)]

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use tool_video::sample::{self, FPS, FRAMES, H, TONE, W};
use tool_video::{convert, cut, ffmpeg, unused_output, Format, VideoReader};

fn number(reader: &mut VideoReader, time: f64) -> usize {
    let f = reader.frame_at(time, None).unwrap();
    assert_eq!((f.width, f.height), (W, H));
    sample::number(f.width, f.height, &f.rgba)
}

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir(name: &str, rotation: u32) -> (Dir, PathBuf) {
    let d = std::env::temp_dir().join(format!("fares-video-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let file = d.join("numbers.mp4");
    sample::make(&file, rotation).unwrap();
    (Dir(d), file)
}

#[test]
fn finds_every_frame() {
    let (_dir, file) = dir("frames", 0);
    let mut r = VideoReader::open(&file).unwrap();
    let info = r.info();
    assert_eq!((info.width, info.height, info.fps.round()), (W as u32, H as u32, FPS as f64));
    assert!((info.duration - 6.0).abs() < 0.1, "{info:?}");
    // Forwards, then jumping around, asking for the middle and the start of frames.
    for n in (0..FRAMES).chain([170, 3, 99, 98, 100, 0, 179, 74, 75, 76]) {
        assert_eq!(number(&mut r, (n as f64 + 0.5) / FPS as f64), n);
        assert_eq!(number(&mut r, n as f64 / FPS as f64), n);
    }
    assert_eq!(number(&mut r, 99.0), FRAMES - 1, "past the end");
    assert_eq!(r.next_time(), None);
}

#[test]
fn cuts_exactly_between_key_frames() {
    let (d, file) = dir("cut", 0);
    for (from, to) in [(40, 160), (75, 101), (0, 95)] {
        let out = d.0.join("out.mp4");
        let (start, end) = (from as f64 / FPS as f64, to as f64 / FPS as f64);
        cut(&file, start, end, &out, &AtomicBool::new(false), |_| {}).unwrap();
        let mut r = VideoReader::open(&out).unwrap();
        assert_eq!(number(&mut r, 0.0), from);
        assert_eq!(number(&mut r, 99.0), to - 1);
        assert!((r.info().duration - (end - start)).abs() < 0.05);
        if start < TONE && end > TONE {
            let tone = sample::tone_start(&out).unwrap();
            assert!((tone - (TONE - start)).abs() < 0.02, "sound off: {tone}");
        }
    }
}

#[test]
fn videos_recorded_upright_are_shown_and_cut_upright() {
    let (d, file) = dir("upright", 90);
    // What the file itself says: 0 1 / -1 0 is a quarter turn clockwise.
    let bytes = std::fs::read(&file).unwrap();
    let at = bytes.windows(4).position(|w| w == b"tkhd").unwrap();
    let word = |i: usize| i32::from_be_bytes(bytes[at + 44 + 4 * i..][..4].try_into().unwrap()) >> 16;
    let matrix = [word(0), word(1), word(3), word(4)];
    let out = d.0.join("out.mp4");
    cut(&file, 1.0, 2.0, &out, &AtomicBool::new(false), |_| {}).unwrap();
    for (file, wanted) in [(&file, 37), (&out, 7)] {
        let mut r = VideoReader::open(file).unwrap();
        assert_eq!((r.info().width, r.info().height), (H as u32, W as u32));
        let f = r.frame_at((wanted as f64 + 0.5) / FPS as f64, None).unwrap();
        // The stripes now lie across, the first one on top.
        let bright = |b: usize| f.rgba[((b * W / 8 + W / 16) * f.width + f.width / 2) * 4] > 128;
        let bits: Vec<_> = (0..8).map(bright).collect();
        let n: usize = (0..8).filter(|&b| bits[b]).map(|b| 1 << b).sum();
        assert_eq!((matrix, n), ([0, 1, -1, 0], 37), "{bits:?}");
    }
}

#[test]
fn a_failed_or_cancelled_cut_leaves_nothing() {
    let (d, file) = dir("fail", 0);
    let run = |a, b, out: &PathBuf, stop| cut(&file, a, b, out, &AtomicBool::new(stop), |_| {});
    assert!(run(2.0, 1.0, &d.0.join("x.mp4"), false).is_err());
    assert!(run(0.0, 1.0, &file, false).is_err(), "must not replace the original");
    assert!(run(0.0, 5.0, &d.0.join("x.mp4"), true).is_err());
    let left: Vec<_> = std::fs::read_dir(&d.0).unwrap().map(|f| f.unwrap().file_name()).collect();
    assert_eq!(left, ["numbers.mp4"]);
    assert_eq!(unused_output(&d.0.join("numbers.mov"), "cut", "mp4"), d.0.join("numbers_cut.mp4"));
}

/// Formats Windows cannot read, made from the numbered video.
fn professional(dir: &Dir, file: &PathBuf) -> Vec<(&'static str, PathBuf)> {
    if !ffmpeg::available() {
        println!("FFmpeg is not installed: skipped");
        return vec![];
    }
    let formats: [(&str, &[&str]); 4] = [
        ("prores.mov", &["-c:v", "prores_ks", "-profile:v", "2", "-c:a", "pcm_s16le"]),
        ("prores4444.mov", &["-c:v", "prores_ks", "-profile:v", "4", "-pix_fmt", "yuva444p10le", "-c:a", "pcm_s24le"]),
        ("h264-422.mp4", &["-c:v", "libx264", "-pix_fmt", "yuv422p", "-g", "90", "-bf", "3", "-c:a", "aac"]),
        // Starts counting at 1.4 s, as TV recordings do.
        ("tv.ts", &["-c:v", "libx264", "-pix_fmt", "yuv422p10le", "-g", "60", "-c:a", "aac"]),
    ];
    let made = |(name, options): (&'static str, &[&str])| {
        let out = dir.0.join(name);
        assert!(ffmpeg::make(file, options, &out), "{name}");
        (name, out)
    };
    formats.into_iter().map(made).collect()
}

#[test]
fn ffmpeg_reads_and_cuts_what_windows_cannot() {
    let (d, file) = dir("professional", 0);
    for (name, file) in professional(&d, &file) {
        let mut r = VideoReader::open(&file).unwrap();
        assert!(r.uses_ffmpeg(), "{name}");
        // Where the picture starts; the sound can be a little earlier.
        let zero = r.go(0.0).unwrap();
        assert!(zero < 0.1 && (r.info().duration - 6.0).abs() < 0.12 && r.info().fps.round() == FPS as f64, "{name} {:?}", r.info());
        for n in [0, 1, 2, 50, 100, 99, 98, 179, 91, 89, 90] {
            assert_eq!(number(&mut r, zero + (n as f64 + 0.5) / FPS as f64), n, "{name}");
            let small = r.picture(Some(320)).unwrap();
            assert_eq!((small.width, small.height), (320, 180));
            assert_eq!(sample::number(320, 180, &small.rgba), n, "{name} reduced");
        }
        assert_eq!(number(&mut r, 99.0), FRAMES - 1, "{name}");
        assert_eq!(r.next_time(), None);

        let out = d.0.join("out.mp4");
        let mut last = 0.0;
        cut(&file, zero + 40.0 / 30.0, zero + 160.0 / 30.0, &out, &AtomicBool::new(false), |p| last = p).unwrap();
        assert_eq!(last, 1.0);
        let mut r = VideoReader::open(&out).unwrap();
        assert!(!r.uses_ffmpeg(), "the result opens everywhere");
        assert_eq!((number(&mut r, 0.0), number(&mut r, 99.0)), (40, 159), "{name}");
        let tone = sample::tone_start(&out).unwrap();
        assert!((tone - (TONE - 40.0 / 30.0)).abs() < 0.03, "{name}: sound off, {tone}");

        let sound = ffmpeg::sound(&file).unwrap();
        let tone = sample::tone_start(&sound).unwrap();
        assert!((tone - TONE - zero).abs() < 0.03, "{name}: sound off, {tone}");
        std::fs::remove_file(sound).unwrap();
        assert!(cut(&file, 0.0, 5.0, &d.0.join("x.mp4"), &AtomicBool::new(true), |_| {}).is_err());
        assert!(!d.0.join("x.mp4").exists());
    }
}

#[test]
fn the_last_frames_are_not_lost() {
    let (d, file) = dir("late", 0);
    let late = d.0.join("late.mp4");
    // Frames stored out of order, as in most videos from phones and the web.
    let options = ["-c:v", "libx264", "-bf", "2", "-pix_fmt", "yuv420p", "-c:a", "aac"];
    if !ffmpeg::available() || !ffmpeg::make(&file, &options, &late) {
        return;
    }
    let mut r = VideoReader::open(&late).unwrap();
    assert!(!r.uses_ffmpeg());
    let mut seen = vec![number(&mut r, 0.0)];
    while let Some(next) = r.next_time() {
        assert!((r.go(next).unwrap() - next).abs() < 0.001, "stuck at {next}");
        seen.push(number(&mut r, next));
    }
    assert_eq!(seen, (0..FRAMES).collect::<Vec<_>>());
    let start = r.go(1.0).unwrap();
    let first = number(&mut r, start);
    let out = d.0.join("out.mp4");
    cut(&late, start, r.info().duration, &out, &AtomicBool::new(false), |_| {}).unwrap();
    let mut r = VideoReader::open(&out).unwrap();
    assert_eq!((number(&mut r, 0.0), number(&mut r, 99.0)), (first, FRAMES - 1));
}

#[test]
fn converts_to_every_format() {
    let (d, file) = dir("convert", 0);
    if !ffmpeg::available() {
        return;
    }
    let go = AtomicBool::new(false);
    let check = &|format: Format| {
        for part in [None, Some((40.0 / 30.0, 160.0 / 30.0))] {
            let out = d.0.join(format!("out.{}", format.extension()));
            let mut last = 0.0;
            convert(&file, part, format, &out, &go, |p| last = p).unwrap();
            assert_eq!(last, 1.0);
            let (first, end) = part.map_or((0, FRAMES), |_| (40, 160));
            if format != Format::Gif {
                let tone = sample::tone_start(&out).unwrap();
                let wanted = TONE - first as f64 / 30.0;
                assert!((tone - wanted).abs() < 0.06, "{format:?} {part:?}: sound at {tone}, not {wanted}");
            }
            if matches!(format, Format::Mp3 | Format::Wav) {
                continue;
            }
            let mut r = VideoReader::open(&out).unwrap();
            let seen = (number(&mut r, 0.0), number(&mut r, 1.01), number(&mut r, 99.0));
            // GIF has only every second frame.
            let slack = if format == Format::Gif { 2 } else { 0 };
            let close = |a: usize, b: usize| a.abs_diff(b) <= slack;
            assert!(
                close(seen.0, first) && close(seen.1, first + 30) && close(seen.2, end - 1),
                "{format:?} {part:?} {seen:?}"
            );
        }
    };
    // A few at a time.
    for some in Format::ALL.chunks(3) {
        std::thread::scope(|s| some.iter().for_each(|&f| drop(s.spawn(move || check(f)))));
    }
    // Only another container: the picture is exactly the same.
    let (mkv, mp4) = (d.0.join("out.mkv"), d.0.join("again.mp4"));
    convert(&file, None, Format::Mkv, &mkv, &go, |_| {}).unwrap();
    convert(&mkv, None, Format::Mp4, &mp4, &go, |_| {}).unwrap();
    let pixels = |f: &PathBuf| VideoReader::open_with_ffmpeg(f).unwrap().frame_at(3.01, None).unwrap().rgba;
    assert!(pixels(&file) == pixels(&mp4));

    let x = d.0.join("x.webm");
    assert!(convert(&file, None, Format::Webm, &x, &AtomicBool::new(true), |_| {}).is_err());
    assert!(convert(&file, None, Format::Mp4, &file, &go, |_| {}).is_err());
    let silent = d.0.join("silent.mp4");
    assert!(ffmpeg::make(&file, &["-an", "-c:v", "copy"], &silent));
    let e = convert(&silent, None, Format::Mp3, &d.0.join("x.mp3"), &go, |_| {}).unwrap_err();
    assert!(e.to_string().contains("no sound"), "{e}");
    let left = std::fs::read_dir(&d.0).unwrap().flatten().map(|f| f.file_name().into_string().unwrap());
    assert!(left.into_iter().all(|n| !n.starts_with("x.") && !n.starts_with("fares-")));
}

#[test]
fn both_engines_show_the_same_picture() {
    let (_d, file) = dir("same", 90);
    if !ffmpeg::available() {
        return;
    }
    let (mut a, mut b) = (VideoReader::open(&file).unwrap(), VideoReader::open_with_ffmpeg(&file).unwrap());
    assert_eq!((a.info().width, a.info().height), (b.info().width, b.info().height));
    for t in [0.0, 1.234, 5.0] {
        for side in [None, Some(2000)] {
            let (x, y) = (a.frame_at(t, side).unwrap(), b.frame_at(t, side).unwrap());
            assert!((x.time - y.time).abs() < 0.001, "{} {}", x.time, y.time);
            let off: u64 = x.rgba.iter().zip(&y.rgba).map(|(a, b)| a.abs_diff(*b) as u64).sum();
            assert!(off as f64 / (x.rgba.len() as f64) < 2.0, "pictures differ at {t}");
        }
    }
}
