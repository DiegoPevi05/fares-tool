//! Things for programmers: projects and how to open them, ports in use, and
//! values that are often needed. On Windows it looks both there and in WSL. On Linux
//! the system itself takes the place of the one distribution.
#![cfg_attr(not(windows), allow(dead_code))]

pub mod generate;
pub mod ports;
#[cfg(windows)]
mod ports_windows;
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
