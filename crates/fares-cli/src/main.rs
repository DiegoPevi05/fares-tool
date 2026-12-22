//! Command-line frontend. Each tool is a subcommand.
//! Usage:
//!   fares image convert photo.png --to jpg [-o out.jpg]
//!   fares image resize photo.png --width 800 [--height 600] [--exact]
//!   fares image crop photo.png --x 10 --y 10 --width 200 --height 200

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use tool_image::{ImageConverter, ImageFormat};

#[derive(Parser)]
#[command(name = "fares", about = "A suite of small tools")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Image tools: convert, resize, crop
    Image {
        #[command(subcommand)]
        action: ImageAction,
    },
}

#[derive(Subcommand)]
enum ImageAction {
    /// Convert an image to another format
    Convert {
        /// Input image file
        input: PathBuf,
        /// Target format (png, jpg, webp, bmp, gif, tiff)
        #[arg(long, short)]
        to: ImageFormat,
        /// Output path (default: input name with new extension)
        #[arg(long, short)]
        output: Option<PathBuf>,
    },
    /// Resize an image (keeps aspect ratio unless --exact)
    Resize {
        input: PathBuf,
        #[arg(long, short)]
        width: Option<u32>,
        #[arg(long, short = 'H')]
        height: Option<u32>,
        /// Force exact width x height, ignoring aspect ratio
        #[arg(long)]
        exact: bool,
        /// Output path (default: <name>_resized.<ext>)
        #[arg(long, short)]
        output: Option<PathBuf>,
    },
    /// Crop a rectangle out of an image
    Crop {
        input: PathBuf,
        #[arg(long)]
        x: u32,
        #[arg(long)]
        y: u32,
        #[arg(long, short)]
        width: u32,
        #[arg(long, short = 'H')]
        height: u32,
        /// Output path (default: <name>_cropped.<ext>)
        #[arg(long, short)]
        output: Option<PathBuf>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let tool = ImageConverter::new();
    let result = match cli.command {
        Command::Image { action } => match action {
            ImageAction::Convert { input, to, output } => {
                tool.convert(&input, to, output.as_deref())
            }
            ImageAction::Resize { input, width, height, exact, output } => {
                tool.resize(&input, width, height, exact, output.as_deref())
            }
            ImageAction::Crop { input, x, y, width, height, output } => {
                tool.crop(&input, x, y, width, height, output.as_deref())
            }
        }
        .map(|p| println!("Wrote {}", p.display())),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
