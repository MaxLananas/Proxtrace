//! The tool side of proxtrace: a manifest, a line protocol, and the tools that implement it.
//!
//! A tool is a separate program. The app starts it once, keeps it running, and speaks to it one line at a time.
//! Nothing about a tool is configured in a file the app reads; the tool says what it can do, and the app checks the
//! claim before using it. That is the difference between a tool and a script with opinions.

pub mod place;
pub mod process;
pub mod shell;
pub mod protocol;

pub use protocol::{answer, serve, Request, Response, Tool, DESCRIBE, PROTOCOL};
