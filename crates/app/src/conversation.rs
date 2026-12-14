//! Conversation-first panel, retaining the existing permission and audit screens.
use crate::live::Live;
use proxtrace_screen::{cells, Frame, Key, Panel, Screen, Size, Tab};
use proxtrace_server::chat::{Chat, TEXT_LIMIT};
use std::sync::{Arc, Mutex};

const COMMANDS: &[&str] = &["/help", "/setup", "/dashboard", "/recap", "/status", "/folder", "/pair", "/permissions", "/journal", "/clear", "/quit", "/panels", "/access", "/stop"];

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
    dashboard: bool,
    setup: Option<bool>,
    pending_execution: bool,
    pending_profile: Option<proxtrace_core::access::Grant>,
    approval_scroll: usize,
    approval_id: Option<u64>,
    seen_feed: Vec<(String, String, String)>,
    seen_host_job: String,
}

/// Never allow remote text or file names to become terminal escape sequences.
fn safe(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}
fn authority_banner(host: &serde_json::Value) -> String {
    let privilege = match host["privilege"].as_str() {
        Some("standard-user") => "standard", Some("elevated-execution-disabled") => "ELEVATED/DISABLED", _ => "UNKNOWN/DISABLED",
    };
    format!("PC {} exec={} {}s token={}", host["profile"].as_str().unwrap_or("folder"), host["rules"]["exec"].as_str().unwrap_or("deny"), host["remaining_seconds"], privilege)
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
            "Bienvenue · /setup pour démarrer pas à pas ; /dashboard pour suivre la session. Ctrl-X arrêt. Ne saisissez aucun secret.".into(),
        ], scroll: 0, panels: false, dashboard: false, setup: None, pending_execution: false, pending_profile: None, approval_scroll: 0, approval_id: None, seen_feed: Vec::new(), seen_host_job: String::new() }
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
        if text == "/stop" { self.live.emergency(); return; }
        if text == "/quit" { self.live.done = true; return; }
        if let Some(full) = self.setup {
            if text == "/setup cancel" || text == "/access revoke" { self.setup = None; self.say("Assistant annulé ; aucun droit ajouté.".into()); if text == "/access revoke" { self.pending_profile = None; self.pending_execution = false; self.live.revoke_host(); } return; }
            if text == "1" || text == "2" || text == "3" {
                if text == "1" { self.setup = None; self.live.revoke_host(); self.say("Dossier seulement. /dashboard pour suivre ; /pair pour appairer. Outils historiques : /permissions.".into()); return; }
                self.setup = Some(text == "3");
                self.say("Choisissez une durée en secondes (60 à 14400 conseillé). Entrez par exemple 900. /setup cancel pour annuler.".into()); return;
            }
            if let Ok(seconds) = text.parse::<u64>() {
                self.setup = None;
                self.execute(format!("/access {} {}", if full { "full" } else { "supervised" }, seconds));
                return;
            }
            self.say("Assistant · 1 dossier, 2 supervisé, 3 automatique ; puis durée en secondes. /setup cancel pour annuler. Aucun droit activé sans confirmation.".into()); return;
        }
        match text {
            "/setup" => {
                self.pending_profile = None; self.pending_execution = false;
                self.setup = Some(false);
                self.say(format!("Bienvenue · 1/3 Dossier partagé : {}\n2/3 Agent : {}. Appairage : /setup cancel puis /pair si nécessaire.\n3/3 Choisissez : 1 dossier seulement ; 2 supervisé (approbations) ; 3 automatique (droits larges du compte). Entrez 1, 2 ou 3 ; aucun droit n’est encore ajouté.", self.live.workspace, self.live.view().agent.unwrap_or_else(|| "aucun agent admis".into())));
            }
            "/dashboard" => { self.dashboard = true; }
            _ if text.starts_with("/recap export ") => {
                let path = text.trim_start_matches("/recap export ").trim().trim_matches('"');
                let snapshot = self.live.host.lock().unwrap_or_else(|p| p.into_inner()).mission();
                let audited = self.live.kernel.lock().unwrap_or_else(|p| p.into_inner()).note(crate::now_ms(), "mission.export.intent", "explicit local metadata export; path and content omitted").is_ok();
                if !audited { self.say("Export refusé : journal indisponible.".into()); return; }
                self.say(match proxtrace_server::mission::export_snapshot(&snapshot, std::path::Path::new(path)) {
                    Ok(()) => "Carnet exporté en JSON par création exclusive. Aucun écrasement ; aucun contenu de capture/frappe/sortie. Gardez ce fichier dans un emplacement privé.".into(),
                    Err(_) => "Export impossible : indiquez un chemin absolu privé dans un dossier existant et un nom neuf. Vérifiez les droits et l’espace disque ; un fichier partiel peut subsister si l’écriture a échoué.".into(),
                });
            }
            "/recap" => {
                let mission = self.live.host.lock().unwrap_or_else(|p| p.into_inner()).mission();
                self.say(format!("Récapitulatif de mission · {} événements ; {} anciens hors mémoire. Vérifié = état précis relu, PAS réussite globale. Aucun secret/capture conservé ici.", mission["total_events"], mission["dropped_events"]));
                for event in mission["events"].as_array().into_iter().flatten() {
                    self.say(format!("#{} {} · {} · preuve={}", event["sequence"], event["action"].as_str().unwrap_or("?"), event["state"].as_str().unwrap_or("?"), event["verified"]));
                }
                self.say("Révoquer n’annule pas les effets passés. Ce récapitulatif n’est pas le journal de sécurité.".into());
            }
            "/access" => {
                let status = self.live.host.lock().unwrap_or_else(|p| p.into_inner()).status();
                self.say(format!("Permissions PC · {}\n/access full SECONDES : exécution automatique très large ; /access supervised SECONDES [exec=ask,observe=ask,input=ask] : règles par capacité (ask/auto/deny). Durée 1..14400 s. Confirmer ensuite avec /access confirm-profile.\n/access revoke ou Ctrl-R : révoquer/interrompre ; Ctrl-X : arrêt session. Bureau Windows : capture/clic/saisie ; UAC non implémenté. Fichiers/réseau/applications accessibles par les commandes, pas une sandbox. Outils historiques indépendants : /permissions.", status));
            }
            _ if text.starts_with("/access full ") || text.starts_with("/access supervised ") => {
                self.pending_execution = false;
                self.pending_profile = None;
                let words: Vec<_> = text.split_whitespace().collect();
                let grant = words.get(2).and_then(|n| n.parse::<u64>().ok()).filter(|_| words.len() == 3 || (words.len() == 4 && words[1] == "supervised"))
                    .ok_or("Indiquez une durée en secondes.")
                    .and_then(|seconds| if words[1] == "full" { proxtrace_core::access::Grant::full(seconds, false) }
                        else { proxtrace_core::access::Grant::supervised(seconds, words.get(3).copied().unwrap_or("exec,observe,input"), false) });
                match grant {
                    Ok(grant) => {
                        let automatic = grant.profile == proxtrace_core::access::Profile::Full;
                        self.pending_profile = Some(grant);
                        self.say(format!("DANGER · droits du compte hors dossier : fichiers accessibles (secrets compris), création, écrasement, suppression, sessions, réseau et programmes arbitraires. Ce n’est pas une sandbox. Aucun retour arrière garanti. Mode {}. Vérifiez les règles avec /access après activation. Temporaire, non enregistré ; UAC non implémenté ; bureau Windows seulement. Tapez /access confirm-profile pour activer, /access revoke pour annuler.", if automatic { "AUTOMATIQUE : AUCUNE confirmation par commande" } else { "SUPERVISÉ : règles ask/auto/deny sélectionnées" }));
                    }
                    Err(reason) => self.say(format!("Refus · {}", reason)),
                }
            }
            "/access confirm-profile" => {
                let grant = self.pending_profile.take();
                let result: Result<(), String> = (|| {
                    let grant = grant.ok_or("Choisissez d’abord /access full SECONDES ou /access supervised SECONDES.")?;
                    if proxtrace_platform::controlled::elevated()? { return Err("Relancez sans administrateur ; UAC non implémenté.".into()); }
                    let mut kernel = self.live.kernel.lock().unwrap_or_else(|p| p.into_inner());
                    if kernel.state() != proxtrace_core::session::State::Admitted { return Err("Un agent doit être admis.".into()); }
                    kernel.note(crate::now_ms(), "host.access.grant-intent", &format!("profile={}; seconds={}; volatile; standard user", grant.profile.name(), grant.seconds)).map_err(|e| format!("audit: {:?}", e))?;
                    self.live.host.lock().unwrap_or_else(|p| p.into_inner()).activate(grant).map_err(str::to_string)
                })();
                self.say(match result { Ok(()) => "Profil activé ; durée et mode visibles dans la bannière. Ctrl-R révoque ; Ctrl-X arrête la session.".into(), Err(reason) => format!("Refus · {}", reason) });
            }
            "/access request-execution" => {
                self.pending_profile = None;
                self.pending_execution = true;
                self.say("DANGER · Autoriser un programme donne les droits du compte Windows, au-delà du dossier : lecture de secrets accessibles, création, écrasement, suppression, réseau et lancement de programmes peuvent en découler. Ce n’est pas une sandbox, ni un accès administrateur. Aucun retour arrière garanti.\nPermission temporaire de 15 minutes, non enregistrée. Chaque lancement demandera encore une approbation.\nPour confirmer cet élargissement, tapez /access confirm-execution ; /access revoke pour annuler.".into());
            }
            "/access confirm-execution" => {
                let result: Result<(), String> = (|| {
                    if !self.pending_execution { return Err("Demandez d’abord /access request-execution et lisez l’avertissement.".into()); }
                    if proxtrace_platform::controlled::elevated()? { return Err("Relancez Proxtrace sans administrateur. L’élévation UAC n’est pas implémentée.".into()); }
                    let mut kernel = self.live.kernel.lock().unwrap_or_else(|p| p.into_inner());
                    if kernel.state() != proxtrace_core::session::State::Admitted { return Err("Un agent doit être admis avant l’élargissement.".into()); }
                    kernel.note(crate::now_ms(), "host.access.grant-intent", "session only; current-user execution; always ask").map_err(|e| format!("audit: {:?}", e))?;
                    self.live.host.lock().unwrap_or_else(|p| p.into_inner()).grant().map_err(str::to_string)
                })();
                self.pending_execution = false;
                self.say(match result { Ok(()) => "Permissions PC · Exécution hors dossier AUTORISÉE pour cette session ; chaque commande demande confirmation.".into(), Err(reason) => format!("Refus · {}", reason) });
            }
            "/access revoke" => {
                self.pending_execution = false;
                self.pending_profile = None;
                self.live.revoke_host();
                self.say("Permissions PC · Exécution révoquée, interruption demandée. Les effets déjà produits ne sont pas annulés. Les autres outils gardent leurs permissions ; /stop coupe la session.".into());
            }
            "/stop" => self.live.emergency(),
            "/help" => self.say(format!("Système · {}\nEntrée envoyer · ↑/↓ historique · Tab compléter · ←/→ défiler\nÉchap panneaux/retour · Ctrl-C fermer · Ctrl-X arrêt d’urgence. /access pour les droits PC.\nApprobation : saisie suspendue ; y accepter, n refuser, t motiver.\nMessages en mémoire seulement ; aucun accusé de lecture implicite.", COMMANDS.join("  "))),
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
        if self.live.typing.is_none() {
            if let Some(ask) = self.live.desk.head() {
                let (w, h) = (size.columns as usize, size.rows as usize);
                let mut f = Frame::new(w, h);
                if w < 48 || h < 12 { f.set(0, "Approbation suspendue : agrandir. Ctrl-X arrêt."); return f; }
                f.set(0, " APPROBATION PRIORITAIRE — Ctrl-X : arrêt d’urgence");
                let host = self.live.host.lock().unwrap_or_else(|p| p.into_inner()).status();
                f.set(1, &authority_banner(&host));
                let text = format!("{}\nDéclaration de l’agent : {}", ask.line(), ask.detail.as_deref().unwrap_or("aucune"));
                let rows: Vec<_> = text.lines().flat_map(|s| wrap(&safe(s), w - 2)).collect();
                let visible = h - 5;
                let start = self.approval_scroll.min(rows.len().saturating_sub(visible));
                for (i, row) in rows.iter().skip(start).take(visible).enumerate() { f.set(i + 2, &format!(" {}", row)); }
                f.rule(h - 3);
                f.set(h - 2, " y oui · n non · t motif · ↑↓ défiler · Ctrl-R révoquer");
                f.set(h - 1, &format!(" lignes {}–{}/{} · brouillon conservé · Ctrl-X arrêt", start + 1, (start + visible).min(rows.len()), rows.len()));
                return f;
            }
        }
        if self.dashboard && self.live.typing.is_none() {
            let (w, h) = (size.columns as usize, size.rows as usize);
            let mut f = Frame::new(w, h);
            if w < 48 || h < 12 { f.set(0, "Agrandir le terminal · Ctrl-X arrêt · Échap retour"); return f; }
            let (status, mission) = {
                let host = self.live.host.lock().unwrap_or_else(|p| p.into_inner());
                (host.status(), host.mission())
            }; // Release Host before view() inspects Kernel.
            let v = self.live.view();
            f.set(0, " PROXTRACE · POSTE DE CONTRÔLE · Ctrl-X ARRÊT");
            f.set(1, &authority_banner(&status));
            f.set(2, &format!(" Agent {} · session {} · tunnel {}", safe(v.agent.as_deref().unwrap_or("absent")), safe(&v.state), safe(&v.tunnel)));
            f.set(3, &format!(" Règles exec={} observation={} saisie={}", status["rules"]["exec"], status["rules"]["observe"], status["rules"]["input"]));
            f.set(4, &format!(" Job {} · {} · code {}", status["job"]["id"], status["job"]["state"], status["job"]["code"]));
            f.set(5, " PREUVES DE SESSION · ✓ état relu / ? effet applicatif non vérifié");
            let events = mission["events"].as_array();
            if let Some(events) = events {
                let count = h.saturating_sub(9);
                for (i, event) in events.iter().skip(events.len().saturating_sub(count)).enumerate() {
                    f.set(6+i, &safe(&format!(" {} #{} {} · {}", if event["verified"] == true { "✓" } else { "?" }, event["sequence"], event["action"].as_str().unwrap_or("?"), event["state"].as_str().unwrap_or("?"))));
                }
            }
            f.set(h-2, &format!(" {} événements · {} anciens hors mémoire · aucun contenu privé ici", mission["total_events"], mission["dropped_events"]));
            f.set(h-1, " Échap retour · Ctrl-R révoquer · Ctrl-X ARRÊT · /recap après retour");
            return f;
        }
        if self.panels || self.live.typing.is_some() {
            let view = self.live.view();
            let mut f = proxtrace_screen::render::render(&view, size, tick);
            let host = self.live.host.lock().unwrap_or_else(|p| p.into_inner()).status();
            f.set(1, &authority_banner(&host));
            if f.height() > 0 { let last = f.height() - 1; let old = f.line(last).to_string(); f.set(last, &format!("Ctrl-X ARRÊT | {}", old)); }
            return f;
        }
        let (w, h) = (size.columns as usize, size.rows as usize);
        let mut f = Frame::new(w, h);
        if w < 48 || h < 12 { f.set(0, "Agrandissez le terminal (48 × 12 minimum)."); return f; }
        let v = self.live.view();
        f.set(0, &format!("\x1b[38;5;173m Proxtrace\x1b[0m  {}  · {}", safe(&v.state), safe(v.agent.as_deref().unwrap_or("en attente d’agent"))));
        f.set(1, &format!(" {} · tunnel {}", safe(&v.workspace), safe(&v.tunnel)));
        let host = self.live.host.lock().unwrap_or_else(|p| p.into_inner()).status();
        f.set(2, &authority_banner(&host));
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
        f.set(h - 1, " Échap panneaux · Ctrl-X ARRÊT · Ctrl-R révoquer · chat-v1 requis");
        f
    }
    fn key(&mut self, key: Key) {
        if key == Key::Emergency { self.live.emergency(); return; }
        if key == Key::RevokeHost { self.setup = None; self.pending_profile = None; self.pending_execution = false; self.live.revoke_host(); return; }
        if key == Key::Interrupt { self.live.done = true; return; }
        // A pending approval is a modal interaction, never a character in the message draft.
        if self.live.typing.is_some() { self.live.key(key); return; }
        if self.live.desk.head().is_some() {
            match key {
                Key::Down | Key::Left => self.approval_scroll = self.approval_scroll.saturating_add(1),
                Key::Up | Key::Right => self.approval_scroll = self.approval_scroll.saturating_sub(1),
                Key::Character('y' | 'n' | 't') => self.live.key(key),
                _ => {}
            }
            return;
        }
        if self.dashboard { if key == Key::Escape || key == Key::Enter { self.dashboard = false; } return; }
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
        let ask_id = self.live.desk.head().map(|a| a.id);
        if self.approval_id != ask_id { self.approval_scroll = 0; self.approval_id = ask_id; }
        let incoming = self.chat.lock().unwrap_or_else(|p| p.into_inner()).drain();
        for text in incoming { self.say(format!("Agent · {}", text)); }
        let current: Vec<_> = self.live.feed.iter().map(|f| (f.at.clone(), f.kind.clone(), f.detail.clone())).collect();
        for row in &current {
            if !self.seen_feed.contains(row) { self.say(format!("Action · {} · {} · {}", row.0, row.1, row.2)); }
        }
        self.seen_feed = current;
        let host = self.live.host.lock().unwrap_or_else(|p| p.into_inner()).status();
        if !host["job"].is_null() {
            let job = &host["job"];
            let summary = format!("job={} état={} code={} annulé={} délai={} audit={}", job["id"], job["state"], job["code"], job["cancelled"], job["timed_out"], job["audit_completion"]);
            if summary != self.seen_host_job {
                self.say(format!("Exécution PC · {} · sorties disponibles par host status (non journalisées)", summary));
                self.seen_host_job = summary;
            }
        }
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
