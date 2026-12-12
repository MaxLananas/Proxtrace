//! Every Win32 call in the project, in one file.
//!
//! Four things happen here and nowhere else:
//!
//! 1. `final_path`: ask the system where a file actually is, from an open handle. This is the only way to
//!    defeat a junction, a reparse point, or a swap between the check and the use.
//! 2. `Job`: a job object so a child can never outlive the app, with memory, processor and process count caps.
//! 3. `hide`: children start with no window at all.
//! 4. `window_intruders`: the test assertion that no process we started owns a visible window.

use crate::limits::JobLimits;
use crate::verbatim::strip_verbatim;
use crate::PlatformError;
use proxtrace_core::kernel::GuardedError;
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU64, Ordering};

/// The two system errors that mean "there is nothing at that path", told apart from the ones that mean the machine
/// refused. On Windows they arrive as numbers (`ERROR_FILE_NOT_FOUND` and `ERROR_PATH_NOT_FOUND`), which is exactly the
/// sort of detail that leaks out of a program as "system error 2" unless something catches it here.
fn nothing_there(code: u32) -> GuardedError {
    match code {
        2 | 3 => GuardedError::Missing,
        other => GuardedError::Os(other),
    }
}

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, DeleteFileW, GetFinalPathNameByHandleW, MoveFileExW, ReadFile, WriteFile, CREATE_NEW,
    FILE_ATTRIBUTE_NORMAL, FILE_FLAG_BACKUP_SEMANTICS, FILE_NAME_NORMALIZED, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, OPEN_EXISTING, VOLUME_NAME_DOS,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectCpuRateControlInformation,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    TerminateJobObject, JOBOBJECT_BASIC_LIMIT_INFORMATION, JOBOBJECT_CPU_RATE_CONTROL_INFORMATION,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_CPU_RATE_CONTROL_ENABLE,
    JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP, JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0, JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_JOB_MEMORY,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
};

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// Where a file actually landed, asked of an open handle rather than of a string.
///
/// Zero requested access is enough to ask this question and it works for directories as well as files. The
/// backup semantics flag is what allows opening a directory at all.
pub fn final_path(path: &str) -> Result<String, PlatformError> {
    let wide_path = wide(path);
    let handle = unsafe {
        CreateFileW(
            wide_path.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(PlatformError::Os(unsafe { GetLastError() }));
    }
    let resolved = final_path_of(handle);
    unsafe { CloseHandle(handle) };
    resolved
}

/// Ask an already open handle where it lives. Everything that needs the answer must go through a handle,
/// because a path string can be swapped between one call and the next and a handle cannot.
fn final_path_of(handle: HANDLE) -> Result<String, PlatformError> {
    let mut buf = vec![0u16; 512];
    loop {
        let written = unsafe {
            GetFinalPathNameByHandleW(
                handle,
                buf.as_mut_ptr(),
                buf.len() as u32,
                FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
            )
        };
        if written == 0 {
            return Err(PlatformError::Os(unsafe { GetLastError() }));
        }
        if written as usize >= buf.len() {
            buf.resize(written as usize + 1, 0);
            continue;
        }
        buf.truncate(written as usize);
        break;
    }
    Ok(strip_verbatim(&String::from_utf16_lossy(&buf)))
}

/// Read a file with one handle doing all three jobs: open, say where it lives, then read.
///
/// This is the difference between a lock and a lock shaped object. If the resolve and the read used separate
/// handles, an attacker who can create links could swap the file in the gap and we would read outside the
/// workspace having checked a path that was, at the time, inside it.
pub fn read_guarded(absolute: &str, contained: &dyn Fn(&str) -> bool) -> Result<Vec<u8>, GuardedError> {
    let wide_path = wide(absolute);
    let handle = unsafe {
        CreateFileW(
            wide_path.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(nothing_there(unsafe { GetLastError() }));
    }

    let resolved = match final_path_of(handle) {
        Ok(path) => path,
        Err(PlatformError::Os(code)) => {
            unsafe { CloseHandle(handle) };
            return Err(GuardedError::Os(code));
        }
        Err(other) => {
            unsafe { CloseHandle(handle) };
            return Err(GuardedError::Io(format!("{:?}", other)));
        }
    };

    if !contained(&resolved) {
        unsafe { CloseHandle(handle) };
        return Err(GuardedError::Outside);
    }

    // The same handle that was just checked. Nothing can be swapped underneath it now.
    let mut out = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let mut read: u32 = 0;
        let ok = unsafe {
            ReadFile(
                handle,
                chunk.as_mut_ptr(),
                chunk.len() as u32,
                &mut read,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            let code = unsafe { GetLastError() };
            unsafe { CloseHandle(handle) };
            return Err(GuardedError::Os(code));
        }
        if read == 0 {
            break;
        }
        out.extend_from_slice(&chunk[..read as usize]);
    }
    unsafe { CloseHandle(handle) };
    Ok(out)
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Write without ever writing through a link.
///
/// The order matters. The containing directory is checked first, so the name we are about to create lives
/// somewhere proven. The bytes go into a brand new file whose own handle is checked before a byte is written, so
/// even the creation is verified. Only then is the result moved onto the target, which replaces whatever was
/// there. A link at the target is replaced rather than followed, which is the property the naive version lacks:
/// writing straight through a junction writes into `C:\Windows` and reports success.
pub fn write_guarded(absolute: &str, bytes: &[u8], contained: &dyn Fn(&str) -> bool) -> Result<(), GuardedError> {
    let path = std::path::Path::new(absolute);
    let parent = match path.parent() {
        Some(p) => p.to_string_lossy().to_string(),
        None => return Err(GuardedError::Io("that path has no directory".to_string())),
    };
    if path.file_name().is_none() {
        return Err(GuardedError::Io("that path has no file name".to_string()));
    }

    // 1. The directory must resolve inside the workspace before anything is created in it.
    let parent_final = final_path(&parent).map_err(as_guarded)?;
    if !contained(&parent_final) {
        return Err(GuardedError::Outside);
    }

    // 2. A fresh file, unique to this process, so nothing existing can be overwritten while we decide.
    let stamp = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = format!("{}\\.proxtrace-{}-{}.tmp", parent, std::process::id(), stamp);
    let wide_temp = wide(&temp);
    let handle = unsafe {
        CreateFileW(
            wide_temp.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(nothing_there(unsafe { GetLastError() }));
    }

    // 3. Where did that new file actually land, and is it ours to write?
    let resolved = final_path_of(handle);
    let inside = match &resolved {
        Ok(path) => contained(path),
        Err(_) => false,
    };
    if !inside {
        unsafe {
            CloseHandle(handle);
            DeleteFileW(wide_temp.as_ptr());
        }
        return Err(match resolved {
            Ok(_) => GuardedError::Outside,
            Err(PlatformError::Os(code)) => GuardedError::Os(code),
            Err(other) => GuardedError::Io(format!("{:?}", other)),
        });
    }

    // 4. Write the bytes into the verified handle.
    let mut offset = 0usize;
    while offset < bytes.len() {
        let remaining = &bytes[offset..];
        let mut written: u32 = 0;
        let ok = unsafe {
            WriteFile(
                handle,
                remaining.as_ptr() as *mut u8,
                remaining.len() as u32,
                &mut written,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || written == 0 {
            let code = unsafe { GetLastError() };
            unsafe {
                CloseHandle(handle);
                DeleteFileW(wide_temp.as_ptr());
            }
            return Err(GuardedError::Os(code));
        }
        offset += written as usize;
    }
    unsafe { CloseHandle(handle) };

    // 5. Onto the target, replacing the directory entry rather than following it.
    let wide_target = wide(absolute);
    let moved = unsafe {
        MoveFileExW(
            wide_temp.as_ptr(),
            wide_target.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved == 0 {
        let code = unsafe { GetLastError() };
        unsafe { DeleteFileW(wide_temp.as_ptr()) };
        return Err(GuardedError::Os(code));
    }
    Ok(())
}

fn as_guarded(error: PlatformError) -> GuardedError {
    match error {
        PlatformError::Os(code) => GuardedError::Os(code),
        other => GuardedError::Io(format!("{:?}", other)),
    }
}

/// Children start with no window. Never the detach flag, because that severs the streams we need to read.
pub fn hide(command: &mut Command) -> &mut Command {
    command.creation_flags(CREATE_NO_WINDOW)
}

/// A dying child must not steal focus with a system crash dialog.
pub fn suppress_crash_dialogs() -> Result<(), PlatformError> {
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
    Ok(())
}

/// A job object: one handle that owns a process tree, caps it, and kills it when the app goes away.
pub struct Job {
    handle: HANDLE,
}

impl Job {
    pub fn new(limits: &JobLimits) -> Result<Job, PlatformError> {
        let plan = limits.plan().map_err(|e| PlatformError::Io(e.message().to_string()))?;
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(PlatformError::Os(unsafe { GetLastError() }));
        }
        let job = Job { handle };

        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        let mut flags: u32 = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if let Some(bytes) = plan.process_memory {
            flags |= JOB_OBJECT_LIMIT_PROCESS_MEMORY;
            info.ProcessMemoryLimit = bytes as usize;
        }
        if let Some(bytes) = plan.job_memory {
            flags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
            info.JobMemoryLimit = bytes as usize;
        }
        if let Some(n) = plan.active_processes {
            flags |= JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            info.BasicLimitInformation.ActiveProcessLimit = n;
        }
        info.BasicLimitInformation = JOBOBJECT_BASIC_LIMIT_INFORMATION {
            LimitFlags: flags,
            ..info.BasicLimitInformation
        };
        info.BasicLimitInformation.LimitFlags = flags;

        let ok = unsafe {
            SetInformationJobObject(
                job.handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            return Err(PlatformError::Os(unsafe { GetLastError() }));
        }

        if let Some(rate) = plan.cpu_rate_hundredths {
            let cpu = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION {
                ControlFlags: JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
                Anonymous: JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0 { CpuRate: rate },
            };
            let ok = unsafe {
                SetInformationJobObject(
                    job.handle,
                    JobObjectCpuRateControlInformation,
                    &cpu as *const _ as *const c_void,
                    std::mem::size_of::<JOBOBJECT_CPU_RATE_CONTROL_INFORMATION>() as u32,
                )
            };
            if ok == 0 {
                return Err(PlatformError::Os(unsafe { GetLastError() }));
            }
        }
        Ok(job)
    }

    /// Put a freshly spawned child into the job. After this it cannot outlive the app, even if the app is killed.
    pub fn assign(&self, child: &Child) -> Result<(), PlatformError> {
        let ok = unsafe { AssignProcessToJobObject(self.handle, child.as_raw_handle() as HANDLE) };
        if ok == 0 {
            return Err(PlatformError::Os(unsafe { GetLastError() }));
        }
        Ok(())
    }

    /// Kill the whole tree, not just the process we started.
    pub fn kill(&self) -> Result<(), PlatformError> {
        let ok = unsafe { TerminateJobObject(self.handle, 1) };
        if ok == 0 {
            return Err(PlatformError::Os(unsafe { GetLastError() }));
        }
        Ok(())
    }

    pub fn peak_memory(&self) -> Result<u64, PlatformError> {
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            QueryInformationJobObject(
                self.handle,
                JobObjectExtendedLimitInformation,
                &mut info as *mut _ as *mut c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(PlatformError::Os(unsafe { GetLastError() }));
        }
        Ok(info.PeakProcessMemoryUsed as u64)
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        if !self.handle.is_null() && self.handle != INVALID_HANDLE_VALUE {
            unsafe { CloseHandle(self.handle) };
        }
    }
}

struct Collector {
    out: Vec<(u32, String)>,
}

unsafe extern "system" fn collect_visible(hwnd: *mut c_void, lparam: isize) -> i32 {
    let collector = unsafe { &mut *(lparam as usize as *mut Collector) };
    if unsafe { IsWindowVisible(hwnd) } != 0 {
        let mut pid: u32 = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        let mut buf = [0u16; 256];
        let named = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        let title = if named > 0 {
            String::from_utf16_lossy(&buf[..named as usize])
        } else {
            String::new()
        };
        collector.out.push((pid, title));
    }
    1
}

/// Every visible top level window on the desktop, with the process that owns it.
pub fn visible_windows() -> Result<Vec<(u32, String)>, PlatformError> {
    let mut collector = Collector { out: Vec::new() };
    let ok = unsafe { EnumWindows(Some(collect_visible), &mut collector as *mut _ as usize as isize) };
    if ok == 0 {
        return Err(PlatformError::Os(unsafe { GetLastError() }));
    }
    Ok(collector.out)
}

/// The pair of every running process and its parent, which is how the tree is reconstructed without guessing.
pub fn parent_map() -> Result<Vec<(u32, u32)>, PlatformError> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(PlatformError::Os(unsafe { GetLastError() }));
    }
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

    let mut pairs = Vec::new();
    let mut ok = unsafe { Process32FirstW(snapshot, &mut entry) };
    while ok != 0 {
        pairs.push((entry.th32ProcessID, entry.th32ParentProcessID));
        ok = unsafe { Process32NextW(snapshot, &mut entry) };
    }
    unsafe { CloseHandle(snapshot) };
    Ok(pairs)
}

/// The assertion behind the one window rule: no process we started may own a visible window.
pub fn window_intruders(roots: &[u32]) -> Result<Vec<(u32, String)>, PlatformError> {
    let tree = crate::tree::descendants(roots, &parent_map()?);
    Ok(crate::tree::intruders(&tree, &visible_windows()?))
}

/// Milliseconds since the last keyboard or mouse input anywhere on this machine. `None` when the system will not say,
/// which is the case on a session with no interactive desktop: a service, a scheduled task, a headless build agent.
///
/// The wrapper is `LASTINPUTINFO`, whose first field must be set to its own size before the call. Getting that wrong
/// returns the tick of the boot rather than the tick of the last input, which would read as "nobody has touched this
/// machine in three days" and beep at a person who is sitting right there.
pub fn last_input_ms() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    let ok = unsafe { GetLastInputInfo(&mut info) };
    if ok == 0 {
        return None;
    }
    let now = unsafe { GetTickCount() };
    // A tick count is 32 bits and wraps after 49 days. Wrapping subtraction is the correct arithmetic here and the
    // result is what the person would guess: a few thousand milliseconds, not a number near four billion.
    Some(now.wrapping_sub(info.dwTime) as u64)
}

/// The warning sound, which is the one Windows keeps separate from an error dialog's bell.
pub fn warning_beep() -> bool {
    // `MessageBeep` lives under Debug in this binding rather than under WindowsAndMessaging, which reads oddly and is
    // exactly where the win32 metadata puts it.
    use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
    use windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONWARNING;
    unsafe { MessageBeep(MB_ICONWARNING) != 0 }
}

/// Put text on the clipboard. Used by the window, to hand over the note a person is about to paste; never by a tool.
///
/// Two things make this fiddly and both are handled rather than hoped for. The clipboard is a shared, single-owner
/// resource, so `OpenClipboard` fails whenever another program is using it and a few retries are the difference between
/// "copied" and "copied, unless you had something else open". And the memory handed to `SetClipboardData` becomes the
/// system's: it must be allocated with `GlobalAlloc` and must **not** be freed by us afterwards, or the clipboard ends
/// up owning a pointer that has already been returned.
pub fn clipboard_set(text: &str) -> bool {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows_sys::Win32::System::Ole::CF_UNICODETEXT;

    // Windows clipboard text is UTF-16 and null terminated, in bytes, and the count includes the terminator.
    let mut units: Vec<u16> = text.encode_utf16().collect();
    units.push(0);
    let bytes = units.len() * 2;

    let mut opened = false;
    for attempt in 0..10 {
        let ok = unsafe { OpenClipboard(std::ptr::null_mut::<std::ffi::c_void>() as HWND) };
        if ok != 0 {
            opened = true;
            break;
        }
        // Ten attempts over about half a second: something else is holding it, and it is about to let go.
        std::thread::sleep(std::time::Duration::from_millis(50 * (attempt + 1) as u64));
    }
    if !opened {
        return false;
    }

    let copied = unsafe {
        let emptied = EmptyClipboard();
        let handle = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if emptied == 0 || handle.is_null() {
            CloseClipboard();
            return false;
        }
        let target = GlobalLock(handle) as *mut u16;
        if target.is_null() {
            CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), target, units.len());
        GlobalUnlock(handle);
        // The system owns the memory from here. Freeing it would leave the clipboard pointing at nothing.
        let given = SetClipboardData(CF_UNICODETEXT as u32, handle);
        CloseClipboard();
        !given.is_null()
    };
    copied
}

/// Constants, exposed so a test can prove the right creation flags are chosen without spawning anything.
pub fn creation_flags_used() -> u32 {
    CREATE_NO_WINDOW
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Threading::{CREATE_NEW_CONSOLE, DETACHED_PROCESS};

    /// The three flags are distinct and only one of them is correct.
    #[test]
    fn the_hidden_flag_is_the_right_one() {
        assert_eq!(CREATE_NO_WINDOW, 0x0800_0000);
        assert_eq!(DETACHED_PROCESS, 0x0000_0008);
        assert_eq!(CREATE_NEW_CONSOLE, 0x0000_0010);
        assert_ne!(creation_flags_used(), DETACHED_PROCESS);
        assert_ne!(creation_flags_used(), CREATE_NEW_CONSOLE);
    }
}
