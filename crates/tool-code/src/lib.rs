//! Things for programmers: projects and how to open them, ports in use, and
//! values that are often needed. Looks both in Windows and in WSL.
#![cfg(windows)]

pub mod generate;
pub mod ports;
pub mod projects;
mod wsl;

use std::fmt;

/// Where a project or a program is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Place {
    Windows,
    /// Name of the distribution
    Wsl(String),
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Windows => "Windows",
            Self::Wsl(name) => name,
        })
    }
}
