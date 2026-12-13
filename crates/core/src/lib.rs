//! The kernel of Proxtrace, with no platform code and no I/O of its own.
//!
//! Nine boundaries live here, in dependency order:
//! 1. `jail`     the folder line: an agent given name becomes a real path, or a refusal
//! 2. `kernel`   the operation set: open, read, write, list, walk, spawn, kill, clock
//! 3. `policy`   one pure function returning allow, deny or ask, and `perm` what a tool does unasked
//! 4. `audit`    a record written and flushed before the act
//! 5. `session`  states and the inputs that move between them
//! 6. `wire`     envelopes, error codes, jobs, cursors
//! 7. `errors`   code, message, hint, usage, a ready to run correction
//! 8. `time` and `rng`, behind traits so tests can move time and repeat chance
//! 9. `iface`    intents in, events out
//!
//! Nothing here calls Win32. The one place that must, resolving a final path from an open handle, is a trait
//! method on `kernel::Platform` so the boundary is visible instead of assumed.

#![forbid(unsafe_code)]

pub mod access;
pub mod audit;
pub mod caps;
pub mod env;
pub mod auth;
pub mod errors;
pub mod ids;
pub mod iface;
pub mod jail;
pub mod kernel;
pub mod pairing;
pub mod perm;
pub mod policy;
pub mod rng;
pub mod session;
pub mod time;
pub mod tool;
pub mod wire;
