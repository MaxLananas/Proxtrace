//! The set of tools this session may call.
//!
//! One runner per tool, started once and kept alive, because starting a process per call is slower and gives a tool
//! a chance to be interrupted halfway through its own work. A tool that fails to start is reported and skipped
//! rather than taking the session down with it: one broken tool should not cost you the folder.
//!
//! This implements the server's [`ToolHost`], which is how the wire layer asks questions without ever learning that
//! a process is involved.

use crate::runner::ToolRunner;
use proxtrace_core::errors::ToolError;
use proxtrace_core::tool::Manifest;
use proxtrace_platform::limits::JobLimits;
use proxtrace_server::tools::ToolHost;
use serde_json::{Map, Value};
use std::path::Path;

pub struct ToolBox {
    runners: Vec<ToolRunner>,
}

impl ToolBox {
    /// Start every tool given. Returns the problems as well, so the caller can say which one did not come up and
    /// why, because a tool that silently is not there is worse than one that is missing loudly.
    pub fn start(programs: &[String], root: &Path, limits: JobLimits) -> (ToolBox, Vec<String>) {
        let mut runners = Vec::new();
        let mut problems = Vec::new();
        for program in programs {
            match ToolRunner::start(Path::new(program), root, limits.clone()) {
                Ok(runner) => runners.push(runner),
                Err(reason) => problems.push(reason),
            }
        }
        (ToolBox { runners }, problems)
    }

}

impl ToolHost for ToolBox {
    fn list(&self) -> Vec<Manifest> {
        self.runners.iter().map(|runner| runner.manifest().clone()).collect()
    }

    fn call(&mut self, tool: &str, command: &str, args: &Map<String, Value>) -> Result<Value, ToolError> {
        let name = tool.to_string();
        let Some(runner) = self.runners.iter_mut().find(|runner| runner.manifest().name == name) else {
            return Err(ToolError::new("px1.tool.unknown_tool", format!("there is no tool called '{}'", tool)));
        };
        // The tool's own deadline, from its manifest, within the ceiling: a tool that says it needs twenty seconds
        // gets twenty, and one that asks for an hour gets a minute.
        let deadline = runner.manifest().call_timeout_ms();
        runner.call(command, args, deadline)
    }
}
