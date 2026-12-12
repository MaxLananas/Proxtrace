//! System calls. One platform per file, chosen at compile time.

#[cfg(windows)]
pub mod windows;

#[cfg(windows)]
pub use windows::*;
