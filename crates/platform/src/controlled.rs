//! Session-controlled child processes. Not an OS sandbox.
use crate::{limits::JobLimits, ChildGuard};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}, mpsc::{self, Receiver}};
use std::time::{Duration, Instant};

pub const OUTPUT_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug)]
pub struct Outcome {
    pub code: Option<i32>,
    pub cancelled: bool,
    pub timed_out: bool,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}

#[derive(Default, Clone)]
pub struct Progress { pub stdout: String, pub stderr: String, pub truncated: bool }
pub type LiveOutput = Arc<Mutex<Progress>>;
pub struct Controlled {
    child: Child,
    input: Option<mpsc::SyncSender<Vec<u8>>>,
    progress: LiveOutput,
    finished: bool,
    guard: ChildGuard,
    stdout: Receiver<(String, bool)>,
    stderr: Receiver<(String, bool)>,
}

fn reader(mut stream: impl Read + Send + 'static, progress: LiveOutput, is_error: bool) -> Receiver<(String, bool)> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let mut tail = std::collections::VecDeque::with_capacity(OUTPUT_BYTES);
        let mut cut = false;
        let mut buffer = [0; 4096];
        loop {
            match stream.read(&mut buffer) {
                Ok(0) => break,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => { cut = true; break; }
                Ok(n) => for byte in &buffer[..n] {
                    if tail.len() == OUTPUT_BYTES { tail.pop_front(); cut = true; }
                    tail.push_back(*byte);
                },
            }
            let bytes: Vec<u8> = tail.iter().copied().collect();
            let mut view = progress.lock().unwrap_or_else(|p| p.into_inner());
            if is_error { view.stderr = String::from_utf8_lossy(&bytes).into_owned(); } else { view.stdout = String::from_utf8_lossy(&bytes).into_owned(); }
            view.truncated |= cut;
        }
        let bytes: Vec<u8> = tail.into_iter().collect();
        let _ = send.send((String::from_utf8_lossy(&bytes).into_owned(), cut));
    });
    receive
}

impl Controlled {
    pub fn spawn(program: &Path, args: &[String], cwd: &Path) -> Result<Self, String> { Self::spawn_mode(program, args, cwd, false) }
    pub fn input(&self) -> Option<mpsc::SyncSender<Vec<u8>>> { self.input.clone() }
    pub fn progress(&self) -> LiveOutput { self.progress.clone() }
    pub fn spawn_mode(program: &Path, args: &[String], cwd: &Path, interactive: bool) -> Result<Self, String> {
        // cmd.exe parses its own argv[0]. Mixed '/' separators and verbatim
        // prefixes can be interpreted as switches by that legacy parser.
        #[cfg(windows)]
        let program = normal_command_path(program)?;
        #[cfg(windows)]
        let cwd = normal_command_path(cwd)?;
        let mut command = Command::new(program);
        command.args(args).current_dir(cwd).stdin(if interactive { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
        // Do not copy tokens from the server's environment into the child.
        command.env_clear();
        for key in ["PATH", "SystemRoot", "SYSTEMROOT", "ComSpec", "COMSPEC", "PATHEXT", "TEMP", "TMP", "HOME", "USERPROFILE", "LANG"] {
            if let Some(value) = std::env::var_os(key) { command.env(key, value); }
        }
        #[cfg(windows)] {
            use std::os::windows::process::CommandExt;
            // Attach the Job Object BEFORE any user code executes.
            command.creation_flags(0x0000_0004 | 0x0800_0000); // CREATE_SUSPENDED | CREATE_NO_WINDOW
        }
        #[cfg(target_os = "linux")] {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let mut child = command.spawn().map_err(|e| e.to_string())?;
        let guard = match ChildGuard::attach(&child, &JobLimits { memory_bytes: Some(512 << 20), job_memory_bytes: Some(1 << 30), active_processes: Some(32), cpu_percent: Some(50), ..JobLimits::default() }) {
            Ok(guard) => guard,
            Err(error) => { let _ = child.kill(); let _ = child.wait(); return Err(format!("job: {:?}", error)); }
        };
        #[cfg(windows)]
        if let Err(error) = resume(&child) {
            guard.kill(); let _ = child.kill(); let _ = child.wait(); return Err(error);
        }
        let input = child.stdin.take().map(|mut stream| {
            let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(2);
            std::thread::spawn(move || { while let Ok(bytes) = rx.recv() { if stream.write_all(&bytes).and_then(|_| stream.flush()).is_err() { break; } } });
            tx
        });
        let progress = LiveOutput::default();
        let stdout = reader(child.stdout.take().ok_or("stdout unavailable")?, progress.clone(), false);
        let stderr = reader(child.stderr.take().ok_or("stderr unavailable")?, progress.clone(), true);
        Ok(Self { child, input, progress, finished: false, guard, stdout, stderr })
    }

    fn kill(&mut self) {
        self.guard.kill();
        #[cfg(target_os = "linux")] unsafe {
            // The group was created by Command::process_group, never inherited from Proxtrace.
            libc::kill(-(self.child.id() as i32), libc::SIGKILL);
        }
        let _ = self.child.kill();
    }

    pub fn wait(mut self, cancel: &AtomicBool, timeout: Duration) -> Outcome {
        let started = Instant::now();
        let mut cancelled = false;
        let mut timed_out = false;
        #[cfg(target_os = "linux")] let mut killed = false;
        #[cfg(not(target_os = "linux"))] let killed = false;
        let code = loop {
            if cancel.load(Ordering::SeqCst) { cancelled = true; break None; }
            if started.elapsed() >= timeout { timed_out = true; break None; }
            #[cfg(target_os = "linux")]
            unsafe {
                // Observe without reaping. Keep the root PID reserved until after
                // killpg, so a recycled PID cannot target an unrelated process group.
                let mut info: libc::siginfo_t = std::mem::zeroed();
                if libc::waitid(libc::P_PID, self.child.id(), &mut info, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT) != 0 {
                    if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted { continue; }
                    cancelled = true;
                    killed = true; // No longer own a waitable PID; never signal a recycled group.
                    break None;
                }
                if info.si_pid() != 0 {
                    self.kill(); killed = true;
                    break self.child.wait().ok().and_then(|status| status.code());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            #[cfg(not(target_os = "linux"))]
            match self.child.try_wait() {
                Ok(Some(status)) => break status.code(),
                Err(_) => { cancelled = true; break None; }
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        // Also remove descendants after the parent exits: this API is not a launcher
        // for persistent applications or services.
        if !killed { self.kill(); }
        let _ = self.child.wait();
        self.finished = true;
        let (stdout, out_cut) = self.stdout.recv_timeout(Duration::from_secs(1)).unwrap_or((String::new(), true));
        let (stderr, err_cut) = self.stderr.recv_timeout(Duration::from_secs(1)).unwrap_or((String::new(), true));
        Outcome { code, cancelled, timed_out, stdout, stderr, truncated: out_cut || err_cut }
    }
}
impl Drop for Controlled {
    fn drop(&mut self) { if !self.finished { self.kill(); let _ = self.child.wait(); } }
}

#[cfg(windows)]
fn normal_command_path(path: &Path) -> Result<std::path::PathBuf, String> {
    let canonical = path.canonicalize().map_err(|e| e.to_string())?;
    let normal = std::path::PathBuf::from(crate::strip_verbatim(&canonical.to_string_lossy()));
    if normal.canonicalize().map_err(|e| e.to_string())? != canonical {
        return Err("normalizing this Windows path would change its target".into());
    }
    Ok(normal)
}

/// The extended command endpoint refuses to inherit an elevated Windows token.
/// Elevation is intentionally NOT implemented by starting the entire server as admin.
pub fn elevated() -> Result<bool, String> {
    #[cfg(windows)] unsafe {
        use windows_sys::Win32::{Foundation::CloseHandle, Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY}, System::Threading::{GetCurrentProcess, OpenProcessToken}};
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 { return Err("cannot inspect process token".into()); }
        let mut value: TOKEN_ELEVATION = std::mem::zeroed();
        let mut length = 0;
        let ok = GetTokenInformation(token, TokenElevation, &mut value as *mut _ as *mut _, std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut length);
        CloseHandle(token);
        if ok == 0 { return Err("cannot inspect token elevation".into()); }
        Ok(value.TokenIsElevated != 0)
    }
    #[cfg(unix)] unsafe { Ok(libc::geteuid() == 0) }
    #[cfg(not(any(windows, unix)))] { Err("unsupported privilege inspection".into()) }
}

#[cfg(windows)]
fn resume(child: &Child) -> Result<(), String> {
    use windows_sys::Win32::{Foundation::{CloseHandle, INVALID_HANDLE_VALUE}, System::{Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Thread32First, Thread32Next, THREADENTRY32, TH32CS_SNAPTHREAD}, Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME}}};
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == INVALID_HANDLE_VALUE { return Err("cannot enumerate suspended thread".into()); }
        let mut entry: THREADENTRY32 = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut found = Thread32First(snapshot, &mut entry);
        let mut result = Err("suspended primary thread not found".into());
        while found != 0 {
            if entry.th32OwnerProcessID == child.id() {
                let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                if !thread.is_null() {
                    let previous = ResumeThread(thread);
                    CloseHandle(thread);
                    if previous == 1 { result = Ok(()); }
                }
                break;
            }
            found = Thread32Next(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn shell(script: &str) -> (std::path::PathBuf, Vec<String>) {
        #[cfg(windows)] { (Path::new(&std::env::var("SystemRoot").unwrap()).join("System32/cmd.exe"), vec!["/D".into(), "/C".into(), script.into()]) }
        #[cfg(not(windows))] { ("/bin/sh".into(), vec!["-c".into(), script.into()]) }
    }
    #[test]
    fn controlled_interactive_input_and_live_output_are_real_and_bounded() {
        #[cfg(windows)]
        let (program, args) = (Path::new(&std::env::var("SystemRoot").unwrap()).join("System32/WindowsPowerShell/v1.0/powershell.exe"), vec!["-NoProfile".into(), "-Command".into(), "[Console]::WriteLine('ready');$s=[Console]::ReadLine();[Console]::WriteLine('rx:'+$s)".into()]);
        #[cfg(not(windows))]
        let (program, args) = shell("echo ready; read line; printf 'rx:%s' \"$line\"");
        let child = Controlled::spawn_mode(&program, &args, &std::env::temp_dir(), true).unwrap();
        let progress = child.progress();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !progress.lock().unwrap().stdout.contains("ready") { assert!(Instant::now() < deadline); std::thread::sleep(Duration::from_millis(20)); }
        child.input().unwrap().try_send(b"hello\n".to_vec()).unwrap();
        let result = child.wait(&AtomicBool::new(false), Duration::from_secs(10));
        assert_eq!(result.code, Some(0)); assert!(result.stdout.contains("rx:hello"));
        assert!(progress.lock().unwrap().stdout.len() <= OUTPUT_BYTES);
    }
    #[test]
    fn controlled_output_and_exit_code() {
        let (program, args) = shell("echo hello & exit 7");
        // '&' is asynchronous on Unix; use an explicit sequential script there.
        #[cfg(not(windows))] let (program, args) = { let _ = (program, args); shell("echo hello; exit 7") };
        let result = Controlled::spawn(&program, &args, &std::env::temp_dir()).unwrap().wait(&AtomicBool::new(false), Duration::from_secs(5));
        assert_eq!(result.code, Some(7), "{:?}", result);
        assert!(result.stdout.contains("hello"), "{:?}", result);
        assert!(!result.timed_out);
    }
    #[test]
    fn controlled_timeout_and_cancellation() {
        #[cfg(windows)] let script = "ping -n 30 127.0.0.1 >nul";
        #[cfg(not(windows))] let script = "sleep 30";
        let (program, args) = shell(script);
        let started = Instant::now();
        let result = Controlled::spawn(&program, &args, &std::env::temp_dir()).unwrap().wait(&AtomicBool::new(false), Duration::from_millis(100));
        assert!(result.timed_out, "{:?}", result);
        assert!(started.elapsed() < Duration::from_secs(5));
        let result = Controlled::spawn(&program, &args, &std::env::temp_dir()).unwrap().wait(&AtomicBool::new(true), Duration::from_secs(30));
        assert!(result.cancelled);
    }
    #[test]
    fn controlled_cancels_a_running_tree_without_leaving_output_pipes_open() {
        #[cfg(windows)] let script = "ping -n 30 127.0.0.1 >nul";
        #[cfg(not(windows))] let script = "sleep 30";
        let (program, args) = shell(script);
        let process = Controlled::spawn(&program, &args, &std::env::temp_dir()).unwrap();
        let flag = std::sync::Arc::new(AtomicBool::new(false));
        let worker_flag = flag.clone();
        let signal = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            worker_flag.store(true, Ordering::SeqCst);
        });
        let started = Instant::now();
        let result = process.wait(&flag, Duration::from_secs(10));
        signal.join().unwrap();
        assert!(result.cancelled, "{:?}", result);
        assert!(!result.truncated, "descendant retained an output pipe: {:?}", result);
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn controlled_output_is_bounded_while_draining_the_pipe() {
        #[cfg(windows)] let script = "for /L %i in (1,1,4000) do @echo payload-row";
        #[cfg(not(windows))] let script = "printf '%20000s' x";
        let (program, args) = shell(script);
        let result = Controlled::spawn(&program, &args, &std::env::temp_dir()).unwrap().wait(&AtomicBool::new(false), Duration::from_secs(10));
        assert_eq!(result.code, Some(0), "{:?}", result);
        assert!(result.truncated);
        assert_eq!(result.stdout.len(), OUTPUT_BYTES);
    }

}
