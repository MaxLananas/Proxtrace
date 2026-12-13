//! Conversation-first panel, retaining the existing permission and audit screens.
use crate::live::Live;
use proxtrace_screen::{cells, Frame, Key, Panel, Screen, Size, Tab};
use proxtrace_server::chat::{Chat, TEXT_LIMIT};
use std::sync::{Arc, Mutex};

const COMMANDS: &[&str] = &["/help", "/status", "/folder", "/pair", "/permissions", "/journal", "/clear", "/quit", "/panels"];

#[derive(Default)]
struct Editor {
    input: String,
    history: Vec<String>,
    position: Option<usize>,
    draft: String,
}
impl Editor {
    fn previous(&mut self) {
        if self.history.is_empty() { return; }
        let index = match self.position { None => { self.draft = self.input.clone(); self.history.len() - 1 }, Some(i) => i.saturating_sub(1) };
        self.position = Some(index);
        self.input = self.history[index].clone();
    }
    fn next(&mut self) {
        if let Some(i) = self.position {
            if i + 1 < self.history.len() { self.position = Some(i + 1); self.input = self.history[i + 1].clone(); }
            else { self.position = None; self.input = std::mem::take(&mut self.draft); }
        }
    }
    fn submit(&mut self) -> String {
        let text = std::mem::take(&mut self.input);
        if !text.trim().is_empty() {
            if self.history.len() == 128 { self.history.remove(0); }
            self.history.push(text.clone());
        }
        self.position = None;
        text
    }
    fn complete(&mut self) {
        let matches: Vec<_> = COMMANDS.iter().filter(|c| c.starts_with(&self.input)).collect();
        if matches.len() == 1 { self.input = matches[0].to_string(); }
    }
}

pub struct Conversation<'a> {
    live: &'a mut Live,
    chat: Arc<Mutex<Chat>>,
    editor: Editor,
    lines: Vec<String>,
    scroll: usize,
    panels: bool,
    seen_feed: Vec<(String, String, String)>,
}

/// Never allow remote text or file names to become terminal escape sequences.
fn safe(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut rows = Vec::new();
    let mut row = String::new();
    let mut used = 0;
    for c in text.chars() {
        let n = cells::width(&c.to_string());
        if used + n > width && !row.is_empty() { rows.push(std::mem::take(&mut row)); used = 0; }
        row.push(c); used += n;
    }
    rows.push(row);
    rows
}
impl<'a> Conversation<'a> {
    pub fn new(live: &'a mut Live) -> Self {
        let chat = live.server.lock().unwrap_or_else(|p| p.into_inner()).chat();
        Self { live, chat, editor: Editor::default(), lines: vec![
            "Proxtrace — conversation sécurisée et actions distantes".into(),
            "Système · Aucun modèle intégré. L’agent doit utiliser chat-v1 (poll/send).".into(),
            "Système · Ne saisissez aucun secret. /help pour les commandes ; Échap pour les panneaux.".into(),
        ], scroll: 0, panels: false, seen_feed: Vec::new() }
    }
    fn say(&mut self, text: String) {
        for (index, line) in text.lines().enumerate() {
            self.lines.push(if index == 0 { safe(line) } else { format!("  │ {}", safe(line)) });
        }
        if self.lines.len() > 1000 { self.lines.drain(..self.lines.len() - 1000); }
    }
    fn execute(&mut self, text: String) {
        let text = text.trim();
        if text.is_empty() { return; }
        self.scroll = 0;
        match text {
            "/help" => self.say(format!("Système · {}\nEntrée envoyer · ↑/↓ historique · Tab compléter · ←/→ défiler\nÉchap panneaux/retour · Ctrl-C fermer.\nApprobation : saisie suspendue ; y accepter, n refuser, t motiver.\nMessages en mémoire seulement ; aucun accusé de lecture implicite.", COMMANDS.join("  "))),
            "/status" => { let v = self.live.view(); let polled = self.chat.lock().unwrap_or_else(|p| p.into_inner()).polled; self.say(format!("Système · État : {} · agent : {} · tunnel : {} · chat interrogé : {} (pas une garantie de présence)", v.state, v.agent.unwrap_or_else(|| "aucun".into()), v.tunnel, polled)); }
            "/folder" => self.say(format!("Dossier · {}", self.live.workspace)),
            "/pair" => { self.panels = true; self.live.tab = Tab::Session; self.say("Système · L’agent doit démarrer pair/begin ; le code reste dans le panneau Session, jamais dans le chat.".into()); }
            "/permissions" => { self.panels = true; self.live.tab = Tab::Policy; self.live.selected = 0; }
            "/journal" | "/panels" => { self.panels = true; self.live.tab = Tab::Session; self.live.selected = 0; }
            "/clear" => { self.lines.clear(); self.say("Système · Affichage effacé ; journal de sécurité et messages en attente conservés.".into()); }
            "/quit" => self.live.done = true,
            _ if text.starts_with('/') => self.say("Erreur · Commande inconnue ; /help.".into()),
            _ => {
                if self.live.view().state != "admitted" {
                    self.say("Erreur · Agent non admis ou session suspendue : message non envoyé.".into()); return;
                }
                let sent = self.chat.lock().unwrap_or_else(|p| p.into_inner()).send(text.to_string());
                match sent {
                    Ok(id) => self.say(format!("Vous · {}\nSystème · Message #{} en attente de lecture via chat-v1 ; aucune réponse simulée.", text, id)),
                    Err(error) => self.say(format!("Erreur · {}", error)),
                }
            }
        }
    }
}
impl Panel for Conversation<'_> {
    fn frame(&self, size: Size, tick: u64) -> Frame {
        if self.panels || self.live.typing.is_some() { return proxtrace_screen::render::render(&self.live.view(), size, tick); }
        let (w, h) = (size.columns as usize, size.rows as usize);
        let mut f = Frame::new(w, h);
        if w < 48 || h < 12 { f.set(0, "Agrandissez le terminal (48 × 12 minimum)."); return f; }
        let v = self.live.view();
        f.set(0, &format!("\x1b[38;5;173m Proxtrace\x1b[0m  {}  · {}", safe(&v.state), safe(v.agent.as_deref().unwrap_or("en attente d’agent"))));
        f.set(1, &format!(" {} · tunnel {}", safe(&v.workspace), safe(&v.tunnel)));
        f.rule(2);
        let rows: Vec<_> = self.lines.iter().flat_map(|line| wrap(line, w.saturating_sub(2))).collect();
        let count = h - 9;
        let end = rows.len().saturating_sub(self.scroll.min(rows.len().saturating_sub(count)));
        let start = end.saturating_sub(count);
        for (i, line) in rows[start..end].iter().enumerate() { f.set(i + 3, &format!(" {}", line)); }
        let status = if let Some(ask) = v.ask { format!("APPROBATION · {} · y oui / n non / t motif", safe(&ask.line())) }
            else if let Some(busy) = v.busy { format!("En cours · {}", safe(&busy)) }
            else { format!("{} · {}", safe(&v.state), safe(&v.hint)) };
        f.set(h - 6, &status);
        f.rule(h - 5);
        // Keep the end of long input visible, measured in terminal cells.
        let mut input = self.editor.input.as_str();
        while cells::width(input) > w - 5 { input = &input[input.chars().next().map(char::len_utf8).unwrap_or(0)..]; }
        let waiting = self.live.desk.head().is_some();
        if waiting { f.set(h - 4, " Approbation : saisie suspendue, brouillon conservé."); }
        else { f.set(h - 4, &format!(" ❯ {}_", safe(input))); }
        f.rule(h - 3);
        f.set(h - 2, if waiting { " y accepter · n refuser · t motiver le refus" }
            else { " /help · Tab compléter · ↑↓ historique · ←→ défiler" });
        f.set(h - 1, " Échap panneaux · Ctrl-C quitter · chat-v1 requis côté agent");
        f
    }
    fn key(&mut self, key: Key) {
        if key == Key::Interrupt { self.live.done = true; return; }
        // A pending approval is a modal interaction, never a character in the message draft.
        if self.live.typing.is_some() { self.live.key(key); return; }
        if self.live.desk.head().is_some() {
            if matches!(key, Key::Character('y' | 'n' | 't')) || self.panels { self.live.key(key); }
            return;
        }
        if key == Key::Escape { self.panels = !self.panels; return; }
        if self.panels { self.live.key(key); return; }
        match key {
            Key::Character(c) if !c.is_control() && self.editor.input.len() + c.len_utf8() <= TEXT_LIMIT => self.editor.input.push(c),
            Key::Backspace => { self.editor.input.pop(); }
            Key::Up => self.editor.previous(), Key::Down => self.editor.next(),
            Key::Tab => self.editor.complete(),
            Key::Left => self.scroll = self.scroll.saturating_add(5),
            Key::Right => self.scroll = self.scroll.saturating_sub(5),
            Key::Enter => { let text = self.editor.submit(); self.execute(text); }
            _ => {}
        }
    }
    fn tick(&mut self) {
        self.live.tick();
        let incoming = self.chat.lock().unwrap_or_else(|p| p.into_inner()).drain();
        for text in incoming { self.say(format!("Agent · {}", text)); }
        let current: Vec<_> = self.live.feed.iter().map(|f| (f.at.clone(), f.kind.clone(), f.detail.clone())).collect();
        for row in &current {
            if !self.seen_feed.contains(row) { self.say(format!("Action · {} · {} · {}", row.0, row.1, row.2)); }
        }
        self.seen_feed = current;
    }
    fn done(&self) -> bool { self.live.done }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_draft_completion_unicode() {
        let mut e = Editor::default();
        e.input = "/sta".into(); e.complete(); assert_eq!(e.input, "/status");
        assert_eq!(e.submit(), "/status");
        e.input = "écriture".into(); e.previous(); assert_eq!(e.input, "/status");
        e.next(); assert_eq!(e.input, "écriture"); e.input.pop(); assert_eq!(e.input, "écritur");
        assert_eq!(safe("a\x1b\r"), "a  ");
        for row in wrap("été 🦀 漢字", 4) { assert!(cells::width(&row) <= 4); }
    }
}
