//! The platform layer, and the only crate in the project allowed `unsafe`.
//!
//! Everything here exists because the kernel cannot do it portably:
//!
//! - the real half of the folder line, resolving where a file actually landed from an open handle
//! - job objects, so a child can never outlive the app and its resources are capped
//! - hidden children, so the app stays the only window on the desktop
//! - the assertion that no child owns a visible window, because "no windows" is testable
//!
//! The guards, the limits and the path comparisons are portable and unit tested. The system calls are in
//! `sys::windows` and nowhere else, and that module is compiled and type checked against a real Windows target
//! even when the tests themselves run somewhere else.

#![deny(unsafe_op_in_unsafe_fn)]

pub mod clipboard;
pub mod desktop;
pub mod limits;
pub mod notice;
pub mod picker;
pub mod term;
pub mod tree;
pub mod verbatim;

#[cfg(windows)]
pub mod sys;

pub use limits::{JobLimits, LimitError};
pub use verbatim::strip_verbatim;

#[derive(Debug, PartialEq, Eq)]
pub enum PlatformError {
    Unsupported,
    Io(String),
    Os(u32),
}

impl PlatformError {
    pub fn code(&self) -> &'static str {
        match self {
            PlatformError::Unsupported => "px1.platform.unsupported",
            PlatformError::Io(_) => "px1.platform.io",
            PlatformError::Os(_) => "px1.platform.os",
        }
    }
}

/// A child process held inside something that dies with us.
///
/// On Windows that something is a job object with kill-on-close, which is what makes "children die with the app"
/// true even when the app is killed rather than exited. On other systems there is no equivalent in the standard
/// library, so the guard is honest about doing nothing: a POSIX build can still leak a child, and saying so here
/// is better than pretending otherwise.
pub struct ChildGuard {
    #[cfg(windows)]
    job: Option<sys::Job>,
}

impl ChildGuard {
    pub fn attach(child: &std::process::Child, limits: &JobLimits) -> Result<ChildGuard, PlatformError> {
        #[cfg(windows)]
        {
            let job = sys::Job::new(limits)?;
            job.assign(child)?;
            Ok(ChildGuard { job: Some(job) })
        }
        #[cfg(not(windows))]
        {
            let _ = (child, limits);
            Ok(ChildGuard {})
        }
    }

    /// Kill everything in the job. Called on drop as well, so an error path cannot leave a helper running.
    pub fn kill(&self) {
        #[cfg(windows)]
        if let Some(job) = &self.job {
            let _ = job.kill();
        }
    }
}

// The job handle is owned by whichever thread holds the guard and is never used from two at once. The runner hands
// it to the server thread when the app starts, which is the only reason this is needed.
unsafe impl Send for ChildGuard {}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.kill();
    }
}

/// The kernel's platform trait, filled in for this machine. The kernel never learns which one it got.
pub struct ThisMachine;

#[cfg(windows)]
impl proxtrace_core::kernel::Platform for ThisMachine {
    fn canonical(&self, absolute: &str) -> Result<String, String> {
        sys::final_path(absolute).map_err(|e| format!("{:?}", e))
    }
    fn read(&self, absolute: &str) -> Result<Vec<u8>, String> {
        std::fs::read(absolute).map_err(|e| e.kind().to_string())
    }
    fn write(&self, absolute: &str, bytes: &[u8]) -> Result<(), String> {
        if let Some(parent) = std::path::Path::new(absolute).parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.kind().to_string())?;
        }
        std::fs::write(absolute, bytes).map_err(|e| e.kind().to_string())
    }
    fn list(&self, absolute: &str) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(absolute).map_err(|e| e.kind().to_string())? {
            out.push(entry.map_err(|e| e.kind().to_string())?.file_name().to_string_lossy().to_string());
        }
        out.sort();
        Ok(out)
    }

    /// One handle, so the resolve, the check and the read cannot be separated by an attacker.
    fn read_guarded(
        &self,
        absolute: &str,
        contained: &dyn Fn(&str) -> bool,
    ) -> Result<Vec<u8>, proxtrace_core::kernel::GuardedError> {
        sys::read_guarded(absolute, contained)
    }

    /// Never writes through a link: verified directory, verified new file, then moved onto the name.
    fn write_guarded(
        &self,
        absolute: &str,
        bytes: &[u8],
        contained: &dyn Fn(&str) -> bool,
    ) -> Result<(), proxtrace_core::kernel::GuardedError> {
        sys::write_guarded(absolute, bytes, contained)
    }
}

/// Development only. On a POSIX machine this stands in so the kernel can be exercised, and it resolves
/// symbolic links so the second half of the folder line is still tested. It is not a port and must never ship
/// in a Windows build.
#[cfg(not(windows))]
impl proxtrace_core::kernel::Platform for ThisMachine {
    fn canonical(&self, absolute: &str) -> Result<String, String> {
        std::fs::canonicalize(absolute.replace('\\', "/"))
            .map(|p| p.to_string_lossy().to_string())
            .map_err(|e| e.kind().to_string())
    }
    fn read(&self, absolute: &str) -> Result<Vec<u8>, String> {
        std::fs::read(absolute.replace('\\', "/")).map_err(|e| e.kind().to_string())
    }
    fn write(&self, absolute: &str, bytes: &[u8]) -> Result<(), String> {
        let path = absolute.replace('\\', "/");
        if let Some(parent) = std::path::Path::new(&path).parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.kind().to_string())?;
        }
        std::fs::write(path, bytes).map_err(|e| e.kind().to_string())
    }
    fn list(&self, absolute: &str) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(absolute.replace('\\', "/")).map_err(|e| e.kind().to_string())? {
            out.push(entry.map_err(|e| e.kind().to_string())?.file_name().to_string_lossy().to_string());
        }
        out.sort();
        Ok(out)
    }
    /// The folder line always produces Windows separators, so every call that touches the filesystem has to
    /// translate them. Forgetting one is invisible until it matters: a missing file looks absent, and a file that
    /// exists looks absent too, which is how a record ends up saying "there was nothing here" about a file
    /// that was there.
    fn metadata(&self, absolute: &str) -> Result<proxtrace_core::kernel::Info, String> {
        let meta = std::fs::metadata(absolute.replace('\\', "/")).map_err(|e| e.kind().to_string())?;
        Ok(proxtrace_core::kernel::Info { size: meta.len(), is_dir: meta.is_dir() })
    }
    fn create_dir(&self, absolute: &str) -> Result<(), String> {
        std::fs::create_dir_all(absolute.replace('\\', "/")).map_err(|e| e.kind().to_string())
    }
    fn exists(&self, absolute: &str) -> Result<bool, String> {
        match std::fs::metadata(absolute.replace('\\', "/")) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.kind().to_string()),
        }
    }
    fn remove(&self, absolute: &str) -> Result<(), String> {
        std::fs::remove_file(absolute.replace('\\', "/")).map_err(|e| e.kind().to_string())
    }
}

/// Controlled, cancellable processes for explicit session-scoped execution.
pub mod controlled;
