//! The tunnel: a public address, and the rules for keeping one without lying to the user.
//!
//! Three parts, each with one job.
//!
//! - [`address`] finds the public address in the helper's output. It recognises a host suffix, not a log format,
//!   so a helper version that rewords its message does not break it.
//! - [`verify`] decides whether the helper binary is the one we shipped a pin for. Two checks, hash and signature,
//!   because a pinned hash alone only proves the file matches whatever the pin says.
//! - [`supervisor`] owns the child process's life from a distance: restart with backoff, give up loudly after a
//!   bounded number of tries, and treat a new address as a new thing rather than editing the old one.
//!
//! Where the child is actually started lives in [`spawn`], behind a trait, so none of the rules above need a real
//! process to be tested.

pub mod address;
pub mod spawn;
pub mod supervisor;
pub mod verify;

pub use spawn::ProcessLauncher;
pub use supervisor::{Launcher, Supervisor, TunnelEvent, TunnelState};
pub use verify::{Pin, VerifyError};
