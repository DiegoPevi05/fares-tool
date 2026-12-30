//! Usage:
//!   fares-gui                       stay in the background, open the menu with the shortcut
//!   fares-gui FILE                  show the image tools for FILE once
//!   fares-gui --tool crop [FILE]    open the editor (asks for a file if none is given)
//!   fares-gui --video cut [FILE]    cut a video; also "frame" to save a picture, or "convert"
//!   fares-gui --pdf pages [FILES]   arrange pages; also "merge", "split" and "images"
//!   fares-gui --clipboard           everything that was copied lately
//!   fares-gui --screenshot          choose an area of the screen and open it in the editor
//!   fares-gui --color               copy the color of a pixel
//!   fares-gui --projects            repositories in Windows and WSL, and how to open them
//!   fares-gui --ports               which program uses which port
//!   fares-gui --background          like no arguments, without opening the menu now
//!   fares-gui --settings            choose the shortcuts
//!
//! On Linux nothing stays in the background: the desktop starts it for its own shortcut, it
//! shows the menu once, and `--menu` is the same as no arguments. There are no video, PDF,
//! clipboard and screen tools yet.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// Some tools wait for their Linux version.
#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

mod clip;
#[cfg(windows)]
mod clipboard;
mod copy_path;
mod draw;
mod editor;
mod geometry;
#[cfg(windows)]
mod launcher;
#[cfg(not(windows))]
mod linux;
#[cfg(windows)]
mod pdf;
mod ports;
mod projects;
#[cfg(windows)]
mod platform;
mod nav;
mod notes;
mod options;
mod radial;
#[cfg(windows)]
mod screenshot;
mod settings;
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

/// PDF tools reachable from the menu and from `--pdf`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfTool {
    Pages,
    Merge,
    Split,
    Images,
}

impl PdfTool {
    fn id(self) -> &'static str {
        match self {
            Self::Pages => "pages",
            Self::Merge => "merge",
            Self::Split => "split",
            Self::Images => "images",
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

    if first == Some("--projects") {
        return projects::run();
    }
    if first == Some("--ports") {
        return ports::run();
    }
    if first == Some("--notes") {
        return notes::run();
    }
    if first == Some("--options") {
        return options::run();
    }

    #[cfg(windows)]
    {
        if first == Some("--settings") {
            let taken = [("--taken", false), ("--back-taken", true)];
            return settings::run(taken.into_iter().find(|t| args.iter().any(|a| a == t.0)).map(|t| t.1));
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
        if first == Some("--pdf") {
            let id = args.get(1).and_then(|a| a.to_str());
            let all = [PdfTool::Pages, PdfTool::Merge, PdfTool::Split, PdfTool::Images];
            let Some(tool) = all.into_iter().find(|t| Some(t.id()) == id) else {
                eprintln!("usage: fares-gui --pdf pages|merge|split|images [FILES]");
                std::process::exit(2);
            };
            let mut files: Vec<_> = args.iter().skip(2).map(PathBuf::from).collect();
            if files.is_empty() {
                files = pick_pdfs(tool == PdfTool::Merge);
            }
            return if files.is_empty() { Ok(()) } else { pdf::run(files, tool) };
        }
        if first == Some("--clipboard") {
            return clipboard::run();
        }
        if first == Some("--screenshot") {
            return screenshot::run(false, args.iter().any(|a| a == "--keys"));
        }
        if first == Some("--color") {
            return screenshot::run(true, args.iter().any(|a| a == "--keys"));
        }
        if first == Some("--background") {
            return launcher::run(None, false);
        }
        launcher::run(args.first().map(PathBuf::from), true)
    }
    #[cfg(not(windows))]
    match first {
        Some("--settings") => settings::run(None),
        Some("--copy") => {
            linux::keep_copied();
            Ok(())
        }
        None | Some("--menu") => linux::run(),
        _ => editor::run(args.first().map(PathBuf::from), None, false),
    }
}

const IMAGES: [&str; 8] = ["png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff"];

fn pick(what: &str, extensions: &[&str]) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title(format!("Choose a file ({what})"))
        .add_filter(what, extensions)
        .pick_file()
}

/// PDFs, and with `several` also images to put into a PDF. Empty = cancelled.
#[cfg(windows)]
fn pick_pdfs(several: bool) -> Vec<PathBuf> {
    if !several {
        return pick("PDF", &["pdf"]).into_iter().collect();
    }
    let extensions = [&["pdf"][..], &IMAGES].concat();
    rfd::FileDialog::new()
        .set_title("Choose PDFs or images (several with Ctrl)")
        .add_filter("PDFs and images", &extensions)
        .pick_files()
        .unwrap_or_default()
}
