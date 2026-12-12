//! The tool surface an agent can reach.
//!
//! The server deliberately knows nothing about processes. It asks a [`ToolHost`] what tools exist and hands it calls,
//! which keeps every rule about starting, limiting and killing a program in one place outside the wire layer, and
//! lets the routes below be tested without a tool binary anywhere near them.
//!
//! What the server does own is the order. A tool call is refused before the host is touched if the session is not
//! admitted, if the policy does not allow what the tool declares it does, if an argument is missing, or if a path
//! argument leaves the workspace. That order is the whole reason this file exists rather than the host checking
//! things itself: the host runs untrusted code, so it must never be the first to see a bad request.

use proxtrace_core::errors::ToolError;
use proxtrace_core::policy::Cap;
use proxtrace_core::tool::{Access, Manifest};
use serde_json::{Map, Value};

pub trait ToolHost: Send {
    fn list(&self) -> Vec<Manifest>;
    fn call(&mut self, tool: &str, command: &str, args: &Map<String, Value>) -> Result<Value, ToolError>;
}

/// What a manifest's access level means for the policy. A tool that says it reads needs the read capability, and
/// a tool that says it writes needs the write capability, which is the only place the declaration is believed at
/// all.
pub fn capability(access: Access) -> Cap {
    match access {
        Access::Read => Cap::Read,
        Access::Write => Cap::Write,
    }
}
