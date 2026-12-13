//! Authenticated desktop request validation. Pixel/text contents never enter the audit log.
use proxtrace_core::access::Capability;
use proxtrace_platform::desktop::Action;
use serde_json::Value;
#[derive(Clone, Debug)]
pub struct Request { pub action: Action, pub capability: Capability, pub expected_window: Option<u64> }
impl Request {
    pub fn parse(body: &[u8]) -> Result<Self, &'static str> {
        let v: Value = serde_json::from_slice(body).map_err(|_| "invalid JSON")?;
        let action = match v.get("action").and_then(Value::as_str) {
            Some("capture") => Action::Capture,
            Some(name @ ("move" | "click" | "right_click" | "double_click" | "region")) => {
                let coordinate = |key| v.get(key).and_then(Value::as_i64).filter(|n| (-32768..=32767).contains(n)).map(|n| n as i32).ok_or("invalid screen coordinate");
                let (x, y) = (coordinate("x")?, coordinate("y")?);
                match name {
                    "move" => Action::Move(x, y), "right_click" => Action::RightClick(x, y), "double_click" => Action::DoubleClick(x, y),
                    "region" => { let w = coordinate("width")?; let h = coordinate("height")?; if w <= 0 || h <= 0 { return Err("positive region dimensions required"); } Action::Region(x, y, w, h) }
                    _ => Action::Click(x, y),
                }
            }
            Some("accessibility_invoke") => {
                let window = v.get("window").and_then(Value::as_u64).filter(|id| *id > 0 && *id <= i64::MAX as u64).ok_or("positive window handle required")?;
                let ids = v.get("runtime_id").and_then(Value::as_array).filter(|a| !a.is_empty() && a.len() <= 16).ok_or("bounded runtime_id array required")?;
                let ids: Result<Vec<i32>, _> = ids.iter().map(|n| n.as_i64().and_then(|n| i32::try_from(n).ok()).ok_or("runtime_id must contain 32-bit integers")).collect();
                Action::AccessibilityInvoke(window, ids?)
            }
            Some("accessibility") => Action::Accessibility(v.get("window").and_then(Value::as_u64).filter(|id| *id > 0 && *id <= i64::MAX as u64).ok_or("positive window handle required")?),
            Some("windows") => Action::Windows,
            Some("focus") => Action::Focus(v.get("window").and_then(Value::as_u64).filter(|id| *id > 0 && *id <= usize::MAX as u64).ok_or("valid window id required")?),
            Some("scroll") => Action::Scroll(v.get("delta").and_then(Value::as_i64).filter(|n| *n != 0 && (-12000..=12000).contains(n)).ok_or("scroll delta must be nonzero and within +/-12000")? as i32),
            Some("shortcut") => {
                let text = v.get("keys").and_then(Value::as_str).ok_or("keys required, e.g. ctrl+l")?;
                let parts: Vec<_> = text.split('+').collect();
                if !(2..=4).contains(&parts.len()) { return Err("shortcut requires modifiers and one key"); }
                let mut codes = Vec::new();
                for modifier in &parts[..parts.len()-1] {
                    let code = match *modifier { "ctrl" => 0x11, "alt" => 0x12, "shift" => 0x10, _ => return Err("modifiers: ctrl,alt,shift") };
                    if codes.contains(&code) { return Err("duplicate modifier"); } codes.push(code);
                }
                let last = parts[parts.len()-1];
                let code = if last.len() == 1 && last.as_bytes()[0].is_ascii_alphanumeric() { last.as_bytes()[0].to_ascii_uppercase() as u16 }
                    else { match last { "enter" => 0x0d, "tab" => 0x09, "escape" => 0x1b, "f4" => 0x73, "delete" => 0x2e, _ => return Err("unsupported shortcut key") } };
                codes.push(code); Action::Shortcut(codes)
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
        let capability = if matches!(action, Action::Capture | Action::Region(..) | Action::Windows | Action::Accessibility(..)) { Capability::Observe } else { Capability::Input };
        let expected_window = match v.get("expected_window") {
            None => None,
            Some(value) => Some(value.as_u64().filter(|id| *id > 0 && *id <= usize::MAX as u64).ok_or("valid expected_window id required")?),
        };
        if expected_window.is_some() && matches!(action, Action::Accessibility(_) | Action::AccessibilityInvoke(..)) { return Err("UIA uses window/runtime identity, not foreground guards"); }
        Ok(Self { action, capability, expected_window })
    }
    pub fn summary(&self) -> &'static str {
        match self.action { Action::AccessibilityInvoke(..) => "Invoquer un élément UIA par identité ; effet applicatif non vérifié", Action::Accessibility(_) => "Observation UI Automation isolée ; noms privés, valeurs omises", Action::Windows => "Liste des fenêtres visibles (titres privés)", Action::Focus(..) => "Activation de fenêtre avec vérification du premier plan", Action::Region(..) => "Capture de région du bureau", Action::RightClick(..) => "Clic droit", Action::DoubleClick(..) => "Double clic", Action::Scroll(..) => "Défilement", Action::Shortcut(..) => "Raccourci clavier", Action::Capture => "Capture du bureau entier (secrets visibles inclus)", Action::Move(..) => "Déplacement du pointeur", Action::Click(..) => "Clic gauche sur le bureau", Action::Text(..) => "Saisie de texte dans la fenêtre active (contenu non journalisé)", Action::Key(..) => "Touche clavier dans la fenêtre active" }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn richer_observation_input_and_focus_guards_are_classified() {
        for body in [r#"{"action":"windows"}"#, r#"{"action":"region","x":-100,"y":0,"width":200,"height":100}"#] {
            assert_eq!(Request::parse(body.as_bytes()).unwrap().capability, Capability::Observe);
        }
        for action in [r#"{"action":"focus","window":123}"#, r#"{"action":"scroll","delta":-120}"#, r#"{"action":"shortcut","keys":"ctrl+shift+s"}"#, r#"{"action":"right_click","x":0,"y":0,"expected_window":123}"#] {
            assert_eq!(Request::parse(action.as_bytes()).unwrap().capability, Capability::Input);
        }
        for body in [r#"{"action":"region","x":0,"y":0,"width":0,"height":2}"#, r#"{"action":"shortcut","keys":"ctrl+ctrl+a"}"#, r#"{"action":"scroll","delta":999999}"#, r#"{"action":"text","text":"a","expected_window":0}"#] { assert!(Request::parse(body.as_bytes()).is_err()); }
    }
    #[test]
    fn uia_actions_keep_observe_and_invoke_separate_and_reject_injection() {
        assert_eq!(Request::parse(br#"{"action":"accessibility","window":123}"#).unwrap().capability, Capability::Observe);
        assert_eq!(Request::parse(br#"{"action":"accessibility_invoke","window":123,"runtime_id":[42,-5]}"#).unwrap().capability, Capability::Input);
        for input in [br#"{"action":"accessibility_invoke","window":123,"runtime_id":["1;Stop-Process"]}"#.as_slice(), br#"{"action":"accessibility","window":123,"expected_window":1}"#.as_slice()] { assert!(Request::parse(input).is_err()); }
    }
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
