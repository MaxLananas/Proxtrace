//! Volatile, bounded evidence ledger. No command, keystroke, title, URL or pixel content.
use serde_json::{json, Value};
use std::collections::VecDeque;
#[derive(Default)]
pub struct Mission { next: u64, events: VecDeque<Value> }
impl Mission {
    pub fn record(&mut self, action: &str, state: &str, verified: bool, job: Option<u64>) {
        self.next += 1;
        if self.events.len() == 128 { self.events.pop_front(); }
        self.events.push_back(json!({"sequence":self.next,"at_ms":crate::now_ms(),"action":action,"state":state,"verified":verified,"job":job}));
    }
    pub fn view(&self) -> Value {
        json!({"events":self.events,"total_events":self.next,"dropped_events":self.next.saturating_sub(self.events.len() as u64),"persistent":false,"meaning":"verified means a specific OS/process state was read back, never general task success","warning":"Revocation does not undo previous effects; this is not the security audit."})
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_export_is_explicit_and_never_overwrites() {
        let base = std::env::temp_dir().join(format!("px-mission-export-{}-{}", std::process::id(), crate::now_ms()));
        std::fs::create_dir_all(&base).unwrap(); let path = base.join("proof.json");
        let mut mission = Mission::default(); mission.record("command", "finished", true, Some(1));
        export_snapshot(&mission.view(), &path).unwrap();
        let content = std::fs::read_to_string(&path).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&content).unwrap()["total_events"], 1);
        assert!(export_snapshot(&mission.view(), &path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), content);
        assert!(export_snapshot(&mission.view(), std::path::Path::new("relative.json")).is_err());
        std::fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn evidence_is_bounded_and_never_turns_acceptance_into_verification() {
        let mut m = Mission::default();
        for _ in 0..140 { m.record("input", "os-accepted", false, None); }
        let v = m.view();
        assert_eq!(v["events"].as_array().unwrap().len(), 128);
        assert_eq!(v["dropped_events"], 12);
        assert_eq!(v["events"][0]["sequence"], 13);
        assert_eq!(v["events"][127]["verified"], false);
        assert!(!v.to_string().contains("stdout"));
    }
}

/// Explicit local export only. Exclusive creation; no overwrite, no automatic persistence.
pub fn export_snapshot(snapshot: &Value, path: &std::path::Path) -> std::io::Result<()> {
    use std::io::Write;
    if !path.is_absolute() { return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "choose an absolute private local path")); }
    let mut options = std::fs::OpenOptions::new(); options.write(true).create_new(true);
    #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; options.mode(0o600); }
    let mut file = options.open(path)?;
    let bytes = serde_json::to_vec_pretty(snapshot).map_err(std::io::Error::other)?;
    file.write_all(&bytes)?; file.write_all(b"\n")?; file.sync_all()
}
