//! Dependency-free checks of actual production modules, not mocks.
//!
//! This is a fallback only: it does NOT type-check the application or replace
//! `cargo build --workspace --all-targets --locked` and `cargo test --workspace --locked`.
//! Run from the repository root:
//!   rustc --edition 2021 --test spec/tools/std-tests.rs -D warnings -o std-tests
//!   ./std-tests

#[path = "../../crates/server/src/chat.rs"]
pub mod chat;
#[path = "../../crates/server/src/ask.rs"]
pub mod ask;
#[path = "../../crates/core/src/session.rs"]
pub mod session;
#[path = "../../crates/core/src/jail.rs"]
pub mod jail;
#[path = "../../crates/core/src/env.rs"]
pub mod env;
#[path = "../../crates/core/src/time.rs"]
pub mod time;
#[path = "../../crates/screen/src/cells.rs"]
pub mod cells;
#[path = "../../crates/screen/src/frame.rs"]
pub mod frame;
#[path = "../../crates/screen/src/layout.rs"]
pub mod layout;
#[path = "../../crates/screen/src/hint.rs"]
pub mod hint;
#[path = "../../crates/screen/src/marquee.rs"]
pub mod marquee;

#[path = "../../crates/screen/src/input.rs"]
pub mod input;
