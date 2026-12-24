//! Clipboard history: remembers copied text and images, and puts them back.
#![cfg(windows)]

mod picture;
mod store;
mod system;

pub use picture::{thumbnail, Thumbnail};
pub use store::{Entry, Store};
pub use system::{read, watch, write, write_private};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Text(String),
    /// A PNG file
    Image(Vec<u8>),
}
