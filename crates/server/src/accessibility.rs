//! UIA runs outside the server; a hung provider is killed by Controlled's deadline.
use crate::host::Spec;
pub const SCRIPT: &str = include_str!("accessibility.ps1");
pub fn specification(window: u64, target: Option<&[i32]>) -> Result<Spec, String> {
    #[cfg(windows)] {
        let root = std::env::var_os("SystemRoot").ok_or("SystemRoot unavailable")?;
        let cwd = std::path::PathBuf::from(root);
        let program = cwd.join("System32/WindowsPowerShell/v1.0/powershell.exe").canonicalize().map_err(|_| "Windows PowerShell unavailable")?;
        Ok(Spec { program, cwd, args: vec!["-NoProfile".into(), "-NonInteractive".into(), "-Mta".into(), "-Command".into(), SCRIPT.replace("__PX_HANDLE__", &window.to_string()).replace("__PX_MODE__", if target.is_some() { "invoke" } else { "observe" }).replace("__PX_TARGET__", &target.unwrap_or(&[]).iter().map(i32::to_string).collect::<Vec<_>>().join(","))], timeout_ms: 5000, explain: if target.is_some() { "Bounded UIA invoke; effect unverified" } else { "Bounded UIA observation; no field values" }.into(), interactive: false })
    }
    #[cfg(not(windows))] { let _ = (window, target); Err("UI Automation observation requires Windows; no simulated tree is returned".into()) }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn observation_script_has_no_value_pattern_reads_and_has_a_fixed_budget() {
        assert!(SCRIPT.contains("$scheduled -ge 24"));
        assert!(SCRIPT.contains("IsPasswordProperty"));
        assert!(!SCRIPT.contains("ValuePattern"));
        assert!(!SCRIPT.contains("FindAll"));
        assert!(!SCRIPT.contains("Write-Error"));
    }
}
