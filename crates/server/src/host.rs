//! Explicit, volatile authority to execute at the Windows user's scope.
//! Independent from workspace file permissions. Never a claim of filesystem isolation.
use proxtrace_platform::controlled::{self, Controlled, Outcome};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
use std::time::{Duration, Instant};
use proxtrace_core::access::{Grant, Lease, Capability, Rule};

#[derive(Clone, Debug)]
pub struct Spec {
    pub program: PathBuf,
    pub cwd: PathBuf,
    pub args: Vec<String>,
    pub timeout_ms: u64,
    pub explain: String,
    pub interactive: bool,
}
impl Spec {
    pub fn parse(body: &[u8]) -> Result<Self, &'static str> {
        let v: Value = serde_json::from_slice(body).map_err(|_| "invalid JSON")?;
        if v.get("privilege").and_then(Value::as_str) != Some("user") { return Err("only privilege=user is supported; UAC is not implemented"); }
        fn text(v: &Value, key: &str) -> Result<String, &'static str> {
            let s = v.get(key).and_then(Value::as_str).ok_or("missing text field")?;
            if s.is_empty() || s.len() > 4096 || s.chars().any(char::is_control) { return Err("invalid text or terminal controls"); }
            Ok(s.into())
        }
        let program = PathBuf::from(text(&v, "program")?);
        let cwd = PathBuf::from(text(&v, "cwd")?);
        if !program.is_absolute() || !cwd.is_absolute() { return Err("program and cwd must be absolute"); }
        let program = program.canonicalize().map_err(|_| "program not found")?;
        let cwd = cwd.canonicalize().map_err(|_| "cwd not found")?;
        if program.to_string_lossy().chars().any(char::is_control) || cwd.to_string_lossy().chars().any(char::is_control) { return Err("canonical paths contain controls"); }
        if !program.is_file() || !cwd.is_dir() { return Err("program must be a file and cwd a directory"); }
        #[cfg(windows)]
        if !program.extension().and_then(|s| s.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("exe")) { return Err("use an explicit .exe interpreter for scripts"); }
        let explain = text(&v, "explain")?;
        if explain.len() > 512 { return Err("explanation too long"); }
        let values = v.get("args").and_then(Value::as_array).ok_or("args must be an array")?;
        if values.len() > 64 { return Err("too many arguments"); }
        let mut args = Vec::new();
        for arg in values {
            let arg = arg.as_str().ok_or("argument must be text")?;
            if arg.len() > 4096 || arg.chars().any(char::is_control) { return Err("invalid argument"); }
            args.push(arg.to_string());
        }
        if args.iter().map(String::len).sum::<usize>() > 16 * 1024 { return Err("arguments too long"); }
        let timeout_ms = v.get("timeout_ms").and_then(Value::as_u64).ok_or("timeout_ms required")?;
        if !(100..=300_000).contains(&timeout_ms) { return Err("timeout must be 100..300000 ms"); }
        let interactive = match v.get("interactive") { None => false, Some(v) => v.as_bool().ok_or("interactive must be boolean")? };
        Ok(Self { program, cwd, args, timeout_ms, explain, interactive })
    }
    pub fn summary(&self) -> String {
        format!("EXÉCUTION HORS DOSSIER — programme {} ; arguments {} ; dossier {} ; entrée interactive={} ; processus initial non élevé (UAC non géré) ; délai {} ms", self.program.display(), json!(self.args), self.cwd.display(), self.interactive, self.timeout_ms)
    }
}

struct Job {
    id: u64,
    epoch: u64,
    last_input_id: u64,
    input: Option<std::sync::mpsc::SyncSender<Vec<u8>>>,
    progress: controlled::LiveOutput,
    cancel: Arc<AtomicBool>,
    result: Arc<Mutex<Option<(Outcome, bool)>>>,
}
impl Job {
    fn running(&self) -> bool { self.result.lock().unwrap_or_else(|p| p.into_inner()).is_none() }
}

#[derive(Default)]
pub struct Host {
    lease: Option<Lease>,
    stopped: bool,
    generation: u64,
    next: u64,
    job: Option<Job>,
    mission: Arc<Mutex<crate::mission::Mission>>,
}
impl Host {
    pub fn grant(&mut self) -> Result<(), &'static str> {
        self.activate(Grant::supervised(900, "exec", false)?)
    }
    pub fn activate(&mut self, grant: Grant) -> Result<(), &'static str> {
        if self.stopped { return Err("emergency stop is terminal; open a new session"); }
        // Elevated execution remains unavailable, independently of the requested profile.
        if grant.elevated { return Err("elevated execution is not implemented"); }
        let lease = Lease::new(grant, Instant::now())?;
        self.revoke();
        self.lease = Some(lease);
        self.record("access", "activated", true, None);
        Ok(())
    }
    pub fn rule_for(&self, capability: Capability) -> Rule {
        self.lease.as_ref().filter(|l| l.active(Instant::now())).map(|l| l.grant.rule(capability)).unwrap_or(Rule::Deny)
    }
    pub fn rule(&self) -> Rule { self.rule_for(Capability::Execute) }
    pub fn ticket_for(&self, capability: Capability) -> Option<u64> {
        if self.rule_for(capability) != Rule::Deny && !self.stopped { Some(self.generation) } else { None }
    }
    pub fn ticket(&self) -> Option<u64> { if self.rule() != Rule::Deny && !self.stopped { Some(self.generation) } else { None } }
    pub fn expire(&mut self) -> bool {
        if self.lease.as_ref().is_some_and(|l| !l.active(Instant::now())) { self.record("access", "expired", true, None); self.revoke(); true } else { false }
    }
    pub fn revoke(&mut self) {
        if self.lease.is_some() { self.record("access", "revoked-cancellation-requested", false, None); }
        self.lease = None;
        self.generation += 1;
        self.cancel();
    }
    pub fn emergency(&mut self) { self.revoke(); self.stopped = true; self.record("session", "emergency-stopped", true, None); }
    pub fn cancel(&self) { if let Some(job) = &self.job { job.cancel.store(true, Ordering::SeqCst); } }
    pub fn record(&self, action: &str, state: &str, verified: bool, job: Option<u64>) {
        self.mission.lock().unwrap_or_else(|p| p.into_inner()).record(action, state, verified, job);
    }
    pub fn mission(&self) -> Value { self.mission.lock().unwrap_or_else(|p| p.into_inner()).view() }
    pub fn start(&mut self, ticket: u64, spec: Spec, kernel: Arc<Mutex<proxtrace_core::kernel::Kernel>>) -> Result<u64, String> {
        self.start_capability(ticket, Capability::Execute, spec, kernel)
    }
    pub fn start_capability(&mut self, ticket: u64, capability: Capability, spec: Spec, kernel: Arc<Mutex<proxtrace_core::kernel::Kernel>>) -> Result<u64, String> {
        if self.ticket_for(capability) != Some(ticket) { return Err("permission revoked or changed during approval".into()); }
        if self.job.as_ref().is_some_and(Job::running) { return Err("one command is already running".into()); }
        if controlled::elevated()? { return Err("Proxtrace is elevated: relaunch it without administrator privileges; UAC execution is not implemented".into()); }
        let process = Controlled::spawn_mode(&spec.program, &spec.args, &spec.cwd, spec.interactive)?;
        let input = process.input();
        let progress = process.progress();
        self.next += 1;
        let id = self.next;
        let cancel = Arc::new(AtomicBool::new(false));
        let result = Arc::new(Mutex::new(None));
        let worker_cancel = cancel.clone();
        let worker_result = result.clone();
        let remaining = self.lease.as_ref().map(|l| l.remaining(Instant::now())).unwrap_or_default();
        let timeout = Duration::from_millis(spec.timeout_ms).min(remaining);
        let mission = self.mission.clone();
        self.record("command", "started", true, Some(id));
        std::thread::spawn(move || {
            let outcome = process.wait(&worker_cancel, timeout);
            let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
            let audit_ok = kernel.lock().unwrap_or_else(|p| p.into_inner()).note(at, "host.command.finished", &format!("job={}; code={:?}; cancelled={}; timeout={}", id, outcome.code, outcome.cancelled, outcome.timed_out)).is_ok();
            mission.lock().unwrap_or_else(|p| p.into_inner()).record("command", &format!("finished code={:?} cancelled={} timeout={} audit={}", outcome.code, outcome.cancelled, outcome.timed_out, audit_ok), true, Some(id));
            *worker_result.lock().unwrap_or_else(|p| p.into_inner()) = Some((outcome, audit_ok));
        });
        self.job = Some(Job { id, epoch: ticket, last_input_id: 0, input, progress, cancel, result });
        Ok(id)
    }
    pub fn send_input(&mut self, ticket: u64, id: u64, text: &str) -> Result<(), String> {
        if self.ticket() != Some(ticket) { return Err("execution lease revoked or expired".into()); }
        if text.is_empty() || text.len() > 8192 || text.contains(['\n', '\r', '\0']) { return Err("one line of 1..8192 bytes required".into()); }
        let job = self.job.as_mut().filter(|j| j.id == id && j.epoch == ticket && j.running() && !j.cancel.load(Ordering::SeqCst)).ok_or("job changed, finished or cancelled")?;
        let correlation = serde_json::from_str::<Value>(text).ok().and_then(|value| value.get("id").cloned());
        let next = if let Some(value) = correlation {
            let value = value.as_u64().filter(|n| *n > job.last_input_id && *n <= i32::MAX as u64).ok_or("correlation id must strictly increase; this input was not queued")?;
            Some(value)
        } else { None };
        let input = job.input.as_ref().ok_or("job was not explicitly started interactive")?;
        let mut bytes = text.as_bytes().to_vec(); bytes.push(b'\n');
        input.try_send(bytes).map_err(|_| "input queue full or worker closed; inspect status before retrying")?;
        if let Some(next) = next { job.last_input_id = next; }
        self.record("interactive.input", "queued-effect-unverified", false, Some(id));
        Ok(())
    }
    pub fn status(&self) -> Value {
        let job = self.job.as_ref().map(|job| {
            let result = job.result.lock().unwrap_or_else(|p| p.into_inner());
            match result.as_ref() {
                None => {
                    let view = job.progress.lock().unwrap_or_else(|p| p.into_inner());
                    json!({"id":job.id,"state":"running","interactive":job.input.is_some(),"last_queued_request_id":job.last_input_id,"stdout":view.stdout,"stderr":view.stderr,"truncated":view.truncated,"output_semantics":"rolling-tail-not-a-reliable-message-queue"})
                },
                Some((r, audit_ok)) => json!({"audit_completion":audit_ok,"id":job.id,"state":"finished","code":r.code,"cancelled":r.cancelled,"timed_out":r.timed_out,"stdout":r.stdout,"stderr":r.stderr,"truncated":r.truncated}),
            }
        });
        json!({"execution_enabled":self.ticket().is_some(),"emergency_stopped":self.stopped,"scope":"current-user-outside-workspace","approval":match self.rule() { Rule::Auto => "automatic", Rule::Ask => "every-command", Rule::Deny => "disabled" },"profile":self.lease.as_ref().filter(|l| l.active(Instant::now())).map(|l| l.grant.profile.name()).unwrap_or("folder"),"rules":{"exec":self.rule_for(Capability::Execute).name(),"observe":self.rule_for(Capability::Observe).name(),"input":self.rule_for(Capability::Input).name(),"files_api":"workspace-only; use exec for wider account access"},"remaining_seconds":self.lease.as_ref().map(|l| l.remaining(Instant::now()).as_secs()).unwrap_or(0),"privilege":match controlled::elevated() { Ok(true) => "elevated-execution-disabled", Ok(false) => "standard-user", Err(_) => "unknown-execution-disabled" },"persistent":false,"admin":false,"desktop":cfg!(windows),"desktop_enabled":self.ticket_for(Capability::Observe).is_some(),"input_enabled":self.ticket_for(Capability::Input).is_some(),"browser":false,"job":job})
    }
}
impl Drop for Host { fn drop(&mut self) { self.cancel(); } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn host_interactive_ids_are_unique_bounded_and_epoch_bound() {
        let mut host = Host::default(); host.activate(Grant::full(60, false).unwrap()).unwrap();
        let ticket = host.ticket().unwrap(); let (send, receive) = std::sync::mpsc::sync_channel(2);
        host.job = Some(Job { id: 1, epoch: ticket, last_input_id: 0, input: Some(send), progress: controlled::LiveOutput::default(), cancel: Arc::new(AtomicBool::new(false)), result: Arc::new(Mutex::new(None)) });
        host.send_input(ticket, 1, r#"{"id":1}"#).unwrap();
        assert!(host.send_input(ticket, 1, r#"{"id":1}"#).unwrap_err().contains("correlation"));
        assert_eq!(receive.recv().unwrap(), b"{\"id\":1}\n");
        assert!(host.send_input(ticket, 2, "wrong job").is_err());
        assert!(host.send_input(ticket, 1, "two\nlines").is_err());
        assert!(host.send_input(ticket, 1, &"x".repeat(8193)).is_err());
        host.send_input(ticket, 1, "line-a").unwrap(); host.send_input(ticket, 1, "line-b").unwrap();
        assert!(host.send_input(ticket, 1, "line-c").unwrap_err().contains("queue"));
        host.revoke(); assert!(host.send_input(ticket, 1, r#"{"id":2}"#).is_err());
    }
    #[test]
    fn host_authority_is_off_volatile_and_epoch_bound() {
        let mut host = Host::default();
        assert_eq!(host.ticket(), None);
        host.grant().unwrap(); let first = host.ticket().unwrap();
        host.revoke(); assert_eq!(host.ticket(), None);
        host.grant().unwrap(); assert_ne!(host.ticket(), Some(first));
        host.emergency(); assert_eq!(host.ticket(), None);
        assert!(host.grant().is_err());
        assert_eq!(Host::default().ticket(), None);
    }
    #[test]
    fn host_expiry_revokes_epoch_and_admin_is_not_a_profile_switch() {
        let mut host = Host::default();
        host.activate(Grant::full(1, false).unwrap()).unwrap();
        let ticket = host.ticket().unwrap();
        host.lease.as_mut().unwrap().deadline = Instant::now();
        assert_eq!(host.ticket(), None);
        assert!(host.expire());
        assert!(!host.expire());
        host.activate(Grant::full(60, false).unwrap()).unwrap();
        assert_ne!(host.ticket(), Some(ticket));
        assert!(host.activate(Grant::full(60, true).unwrap()).is_err());
        host.emergency();
        assert!(host.activate(Grant::full(60, false).unwrap()).is_err());
    }
    #[test]
    fn host_rejects_implicit_privilege_and_relative_paths() {
        assert!(Spec::parse(br#"{"program":"cmd.exe","cwd":".","args":[],"privilege":"user","explain":"x","timeout_ms":100}"#).is_err());
        assert!(Spec::parse(br#"{"privilege":"admin"}"#).is_err());
        assert!(Spec::parse(b"{}").is_err());
    }
}
