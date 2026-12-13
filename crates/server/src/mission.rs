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
