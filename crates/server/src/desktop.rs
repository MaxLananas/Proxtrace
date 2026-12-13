//! Authenticated desktop request validation. Pixel/text contents never enter the audit log.
use proxtrace_core::access::Capability;
use proxtrace_platform::desktop::Action;
use serde_json::Value;
#[derive(Clone, Debug)]
pub struct Request { pub action: Action, pub capability: Capability }
impl Request {
    pub fn parse(body: &[u8]) -> Result<Self, &'static str> {
        let v: Value = serde_json::from_slice(body).map_err(|_| "invalid JSON")?;
        let action = match v.get("action").and_then(Value::as_str) {
            Some("capture") => Action::Capture,
            Some(name @ ("move" | "click")) => {
                let coordinate = |key| v.get(key).and_then(Value::as_i64).filter(|n| (-32768..=32767).contains(n)).map(|n| n as i32).ok_or("invalid screen coordinate");
                let (x, y) = (coordinate("x")?, coordinate("y")?);
                if name == "move" { Action::Move(x, y) } else { Action::Click(x, y) }
            }
            Some("text") => {
                let text = v.get("text").and_then(Value::as_str).ok_or("text required")?;
                if text.is_empty() || text.encode_utf16().count() > 256 || text.chars().any(char::is_control) { return Err("text must be 1..256 UTF-16 units without controls"); }
                Action::Text(text.into())
            }
            Some("key") => {
                let code = match v.get("key").and_then(Value::as_str) {
                    Some("enter") => 0x0d, Some("tab") => 0x09, Some("escape") => 0x1b,
                    Some("backspace") => 0x08, Some("delete") => 0x2e,
                    Some("left") => 0x25, Some("up") => 0x26, Some("right") => 0x27, Some("down") => 0x28,
                    Some("home") => 0x24, Some("end") => 0x23,
                    _ => return Err("unsupported key"),
                };
                Action::Key(code)
            }
            _ => return Err("unknown desktop action"),
        };
        let capability = if matches!(action, Action::Capture) { Capability::Observe } else { Capability::Input };
        Ok(Self { action, capability })
    }
    pub fn summary(&self) -> &'static str {
        match self.action { Action::Capture => "Capture du bureau entier (secrets visibles inclus)", Action::Move(..) => "Déplacement du pointeur", Action::Click(..) => "Clic gauche sur le bureau", Action::Text(..) => "Saisie de texte dans la fenêtre active (contenu non journalisé)", Action::Key(..) => "Touche clavier dans la fenêtre active" }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_actions_and_separate_capabilities() {
        assert_eq!(Request::parse(br#"{"action":"capture"}"#).unwrap().capability, Capability::Observe);
        assert_eq!(Request::parse(br#"{"action":"click","x":-10,"y":20}"#).unwrap().capability, Capability::Input);
        assert!(Request::parse(br#"{"action":"click","x":999999,"y":0}"#).is_err());
        assert!(Request::parse(br#"{"action":"text","text":"\u001b"}"#).is_err());
        assert!(Request::parse(br#"{"action":"key","key":"hold"}"#).is_err());
        assert!(Request::parse(format!("{{\"action\":\"text\",\"text\":\"{}\"}}", "a".repeat(257)).as_bytes()).is_err());
    }
}
