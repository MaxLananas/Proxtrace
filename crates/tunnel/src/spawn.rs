//! Starting the helper, which is the only part of this crate that touches a real process.
//!
//! Everything is behind [`Launcher`] so the supervisor's rules can be tested without one. What lives here is the
//! part that cannot be tested that way: the wiring between a child process and the two questions the supervisor
//! asks it. A reader thread exists because reading a pipe blocks, and the supervisor must never block.
//!
//! The window rule is set here as well: the child is created with no console and no window, because the one window
//! this app is allowed to have is the terminal it was started from.

use crate::supervisor::{Handle, Launcher};
use proxtrace_platform::limits::JobLimits;
use proxtrace_platform::ChildGuard;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, TryRecvError};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct ProcessLauncher {
    helper: PathBuf,
    args: Vec<String>,
    /// Attached when the helper starts, so closing the app closes the helper even if the app is killed rather
    /// than asked to stop.
    limits: Option<JobLimits>,
}

impl ProcessLauncher {
    pub fn new(helper: impl Into<PathBuf>) -> Self {
        ProcessLauncher { helper: helper.into(), args: Vec::new(), limits: None }
    }

    pub fn with_args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args = args.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_limits(mut self, limits: JobLimits) -> Self {
        self.limits = Some(limits);
        self
    }
}

impl Launcher for ProcessLauncher {
    fn start(&mut self) -> Result<Box<dyn Handle>, String> {
        let mut command = Command::new(&self.helper);
        command.args(&self.args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = command.spawn().map_err(|e| format!("could not start the helper: {}", e))?;

        // Both streams are drained. Only the error stream carries the address, but a full buffer on the other one
        // would block the child just as effectively as a deadlock.
        let stderr = child.stderr.take();
        let stdout = child.stdout.take();
        let (sender, lines) = channel();
        if let Some(stderr) = stderr {
            std::thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    if sender.send(line).is_err() {
                        break;
                    }
                }
            });
        }
        if let Some(stdout) = stdout {
            std::thread::spawn(move || {
                for _ in BufReader::new(stdout).lines().map_while(Result::ok) {}
            });
        }

        // The guard is taken after the spawn because the job needs a handle to a running process. If attaching
        // fails the child is killed rather than left running unwatched, which is the whole point of the guard.
        let guard = match self.limits.as_ref() {
            Some(limits) => match ChildGuard::attach(&child, limits) {
                Ok(guard) => Some(guard),
                Err(error) => {
                    let _ = child.kill();
                    return Err(format!("the helper could not be limited: {:?}", error));
                }
            },
            None => None,
        };

        Ok(Box::new(ProcessChild { child, lines, reported: false, stopped: None, drained: false, guard }))
    }
}

struct ProcessChild {
    child: Child,
    lines: Receiver<String>,
    reported: bool,
    /// What `try_wait` said, kept until the pipes have been read to the end. A helper can print its address and die in
    /// the same breath, and on a loaded machine the exit is visible a microsecond before the reader thread has pushed
    /// that line through the channel: reporting the exit first throws the address away and the window stays empty for
    /// no reason. So the exit is held here until the channel says there is nothing more coming.
    stopped: Option<Option<i32>>,
    /// Set when the reader threads are gone, which is when every line has already been handed over.
    drained: bool,
    guard: Option<ChildGuard>,
}

impl Handle for ProcessChild {
    fn try_line(&mut self) -> Option<String> {
        match self.lines.try_recv() {
            Ok(line) => Some(line),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                // The reader threads have finished, so nothing more can arrive.
                self.drained = true;
                None
            }
        }
    }

    fn exited(&mut self) -> Option<Option<i32>> {
        if self.reported {
            return Some(None);
        }
        if self.stopped.is_none() {
            match self.child.try_wait() {
                Ok(Some(status)) => self.stopped = Some(status.code()),
                Ok(None) => return None,
                Err(_) => self.stopped = Some(None),
            }
        }
        // Exited, but the pipes may still hold the last thing it said. Ask again on the next poll rather than
        // reporting an exit whose output is thrown away.
        if !self.drained {
            return None;
        }
        self.reported = true;
        self.stopped
    }

    fn stop(&mut self) {
        // The job first, because it takes any grandchildren with it, then the child itself in case it escaped
        // the job before being assigned.
        if let Some(guard) = self.guard.take() {
            guard.kill();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // Only the two tests that drive a real shell use these, and those tests are Unix only because the shell they
    // start is /bin/sh. Without the gate this module fails to compile on Windows, which is what the Windows job in
    // ci.yml is for.
    #[cfg(unix)]
    use crate::supervisor::{Supervisor, TunnelEvent};

    /// One real child, because the whole point of this module is the wiring. The helper is replaced by a shell that
    /// prints the same line the real one does.
    #[test]
    #[cfg(unix)]
    fn a_real_child_is_read_and_then_reported_dead() {
        let launcher = ProcessLauncher::new("/bin/sh").with_args([
            "-c",
            "echo 'INF |  https://from-a-real-child.trycloudflare.com  |' >&2; exit 3",
        ]);
        let mut supervisor = Supervisor::new(launcher);
        supervisor.start(0).unwrap();

        let mut saw_address = false;
        let mut exit_code = None;
        // Five seconds rather than two: this drives a real shell on a shared runner, and the thing being tested is the
        // wiring rather than the scheduler.
        for _ in 0..500 {
            for event in supervisor.poll(1) {
                match event {
                    TunnelEvent::Address { url, .. } => {
                        assert_eq!(url, "https://from-a-real-child.trycloudflare.com");
                        saw_address = true;
                    }
                    TunnelEvent::Exited { code } => exit_code = Some(code),
                    _ => {}
                }
            }
            if saw_address && exit_code.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(saw_address, "the address never arrived over the pipe");
        assert_eq!(exit_code, Some(Some(3)), "the exit code was lost");
    }

    /// The race that made this suite fail once on a loaded machine: a helper that prints its address and exits in the
    /// same breath. The exit must not be reported before the line has been handed over.
    #[test]
    #[cfg(unix)]
    fn an_address_printed_by_a_child_that_dies_at_once_is_still_read() {
        for at in 0..25 {
            let launcher = ProcessLauncher::new("/bin/sh").with_args([
                "-c",
                "echo 'INF |  https://gone-in-a-breath.trycloudflare.com  |' >&2; exit 7",
            ]);
            let mut supervisor = Supervisor::new(launcher);
            supervisor.start(0).unwrap();

            let mut saw_address = false;
            let mut exit_code = None;
            for _ in 0..100 {
                for event in supervisor.poll(1) {
                    match event {
                        TunnelEvent::Address { url, .. } => {
                            assert_eq!(url, "https://gone-in-a-breath.trycloudflare.com");
                            saw_address = true;
                        }
                        TunnelEvent::Exited { code } => exit_code = Some(code),
                        _ => {}
                    }
                }
                if saw_address && exit_code.is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(saw_address, "the address was thrown away on attempt {}", at);
            assert_eq!(exit_code, Some(Some(7)), "the exit code was lost on attempt {}", at);
        }
    }

    #[test]
    #[cfg(unix)]
    fn stopping_a_real_child_ends_it() {
        let launcher = ProcessLauncher::new("/bin/sh").with_args(["-c", "sleep 30"]);
        let handle = {
            let mut launcher = launcher;
            let mut handle = launcher.start().unwrap();
            handle.stop();
            handle
        };
        drop(handle);
    }

    #[test]
    fn a_helper_that_does_not_exist_fails_with_a_readable_reason() {
        let mut launcher = ProcessLauncher::new("this-binary-does-not-exist-anywhere");
        let error = match launcher.start() {
            Ok(_) => panic!("a missing helper was started"),
            Err(e) => e,
        };
        assert!(error.contains("could not start the helper"), "{}", error);
    }
}
