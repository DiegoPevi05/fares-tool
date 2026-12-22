//! Usage:
//!   fares-gui                       stay in the background, open the menu with the shortcut
//!   fares-gui FILE                  show the image tools for FILE once
//!   fares-gui --tool crop [FILE]    open the editor (asks for a file if none is given)
//!   fares-gui --settings            choose the shortcut
//!
//! The menu and the shortcut need Windows; elsewhere only the editor is available.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod editor;
mod geometry;
#[cfg(windows)]
mod launcher;
#[cfg(windows)]
mod platform;
mod radial;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod shortcut;
mod theme;

use std::path::PathBuf;

/// Image tools reachable from the menu and from `--tool`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Convert,
    Resize,
    Crop,
}

impl Tool {
    fn id(self) -> &'static str {
        match self {
            Self::Convert => "convert",
            Self::Resize => "resize",
            Self::Crop => "crop",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        [Self::Convert, Self::Resize, Self::Crop].into_iter().find(|t| t.id() == id)
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let first = args.first().and_then(|a| a.to_str());

    if first == Some("--tool") {
        let Some(tool) = args.get(1).and_then(|a| a.to_str()).and_then(Tool::from_id) else {
            eprintln!("usage: fares-gui --tool convert|resize|crop [FILE]");
            std::process::exit(2);
        };
        let file = args.get(2).map(PathBuf::from).or_else(pick_image);
        return match file {
            Some(file) => editor::run(Some(file), Some(tool)),
            None => Ok(()), // cancelled
        };
    }

    #[cfg(windows)]
    {
        if first == Some("--settings") {
            return settings::run(args.iter().any(|a| a == "--taken"));
        }
        launcher::run(args.first().map(PathBuf::from))
    }
    #[cfg(not(windows))]
    editor::run(args.first().map(PathBuf::from), None)
}

fn pick_image() -> Option<PathBuf> {
    let extensions = ["png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff"];
    rfd::FileDialog::new()
        .set_title("Choose an image")
        .add_filter("Images", &extensions)
        .pick_file()
}
