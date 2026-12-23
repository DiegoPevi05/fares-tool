//! Usage:
//!   fares-gui                       stay in the background, open the menu with the shortcut
//!   fares-gui FILE                  show the image tools for FILE once
//!   fares-gui --tool crop [FILE]    open the editor (asks for a file if none is given)
//!   fares-gui --video cut [FILE]    cut a video; also "frame" to save a picture, or "convert"
//!   fares-gui --screenshot          choose an area of the screen and open it in the editor
//!   fares-gui --background          like no arguments, without opening the menu now
//!   fares-gui --settings            choose the shortcut
//!
//! The menu and the shortcut need Windows; elsewhere only the editor is available.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod draw;
mod editor;
mod geometry;
#[cfg(windows)]
mod launcher;
#[cfg(windows)]
mod platform;
mod radial;
#[cfg(windows)]
mod screenshot;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod shortcut;
mod theme;
#[cfg(windows)]
mod video;
mod window;

use std::path::PathBuf;

/// Image tools reachable from the menu and from `--tool`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Convert,
    Resize,
    Crop,
    Draw,
}

impl Tool {
    fn id(self) -> &'static str {
        match self {
            Self::Convert => "convert",
            Self::Resize => "resize",
            Self::Crop => "crop",
            Self::Draw => "draw",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        [Self::Convert, Self::Resize, Self::Crop, Self::Draw].into_iter().find(|t| t.id() == id)
    }
}

/// Video tools reachable from the menu and from `--video`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoTool {
    Cut,
    Frame,
    Convert,
}

impl VideoTool {
    fn id(self) -> &'static str {
        match self {
            Self::Cut => "cut",
            Self::Frame => "frame",
            Self::Convert => "convert",
        }
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let first = args.first().and_then(|a| a.to_str());

    if first == Some("--tool") {
        let Some(tool) = args.get(1).and_then(|a| a.to_str()).and_then(Tool::from_id) else {
            eprintln!("usage: fares-gui --tool convert|resize|crop|draw [FILE]");
            std::process::exit(2);
        };
        let file = args.get(2).map(PathBuf::from).or_else(|| pick("image", &IMAGES));
        // Screenshots start as a temporary file, removed when the editor closes.
        let temp = args.iter().skip(3).any(|a| a == "--temp");
        return match file {
            Some(file) => editor::run(Some(file), Some(tool), temp),
            None => Ok(()), // cancelled
        };
    }

    #[cfg(windows)]
    {
        if first == Some("--settings") {
            return settings::run(args.iter().any(|a| a == "--taken"));
        }
        if first == Some("--video") {
            let id = args.get(1).and_then(|a| a.to_str());
            let Some(tool) = [VideoTool::Cut, VideoTool::Frame, VideoTool::Convert].into_iter().find(|t| Some(t.id()) == id) else {
                eprintln!("usage: fares-gui --video cut|frame|convert [FILE]");
                std::process::exit(2);
            };
            return match args.get(2).map(PathBuf::from).or_else(|| pick("video", &tool_video::EXTENSIONS)) {
                Some(file) => video::run(file, tool),
                None => Ok(()), // cancelled
            };
        }
        if first == Some("--screenshot") {
            return screenshot::run();
        }
        if first == Some("--background") {
            return launcher::run(None, false);
        }
        launcher::run(args.first().map(PathBuf::from), true)
    }
    #[cfg(not(windows))]
    editor::run(args.first().map(PathBuf::from), None, false)
}

const IMAGES: [&str; 8] = ["png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff"];

fn pick(what: &str, extensions: &[&str]) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title(format!("Choose a file ({what})"))
        .add_filter(what, extensions)
        .pick_file()
}
