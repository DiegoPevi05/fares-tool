#![cfg(windows)]

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use tool_video::sample::{self, FPS, FRAMES, H, TONE, W};
use tool_video::{cut, unused_output, VideoReader};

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
