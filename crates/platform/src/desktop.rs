//! Bounded, one-shot interaction with the current interactive Windows desktop.
//! No secure-desktop access, elevation or persistent key/button holds.
#[derive(Clone, Debug)]
pub enum Action { Accessibility(u64), AccessibilityInvoke(u64, Vec<i32>), Capture, Region(i32, i32, i32, i32), Windows, Focus(u64), Move(i32, i32), Click(i32, i32), RightClick(i32, i32), DoubleClick(i32, i32), Scroll(i32), Shortcut(Vec<u16>), Text(String), Key(u16) }
#[derive(Debug)]
pub struct Window { pub id: u64, pub title: String, pub pid: u32, pub active: bool, pub bounds: [i32; 4], pub dpi: u32 }
#[derive(Debug, Default)]
pub struct Report { pub capture: Option<Capture>, pub windows: Vec<Window>, pub verified: bool }
#[derive(Debug)]
pub struct Capture { pub bmp: Vec<u8>, pub width: i32, pub height: i32, pub left: i32, pub top: i32, pub screen_width: i32, pub screen_height: i32 }
pub fn perform(action: &Action) -> Result<Report, String> { perform_checked(action, None) }
pub fn perform_checked(action: &Action, expected_window: Option<u64>) -> Result<Report, String> {
    #[cfg(windows)] { native::perform(action, expected_window) }
    #[cfg(not(windows))] { let _ = (action, expected_window); Err("desktop requires an interactive Windows session".into()) }
}
#[cfg(windows)]
mod native {
    use super::*;
    use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::{WindowsAndMessaging::*, Input::KeyboardAndMouse::*, HiDpi::*}};
    struct DpiScope(DPI_AWARENESS_CONTEXT);
    impl DpiScope {
        fn enter() -> Result<Self, String> {
            let previous = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
            if previous.is_null() { Err("cannot select physical-pixel DPI context; Windows 10 1703+ required".into()) } else { Ok(Self(previous)) }
        }
    }
    impl Drop for DpiScope { fn drop(&mut self) { unsafe { SetThreadDpiAwarenessContext(self.0); } } }
    unsafe extern "system" fn window_callback(hwnd: HWND, data: LPARAM) -> BOOL {
        let windows = unsafe { &mut *(data as *mut Vec<Window>) };
        if windows.len() >= 128 { return 0; }
        if unsafe { IsWindowVisible(hwnd) } == 0 { return 1; }
        let mut title = [0u16; 256];
        let length = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32) };
        if length == 0 { return 1; }
        let mut rect: RECT = unsafe { std::mem::zeroed() };
        if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 { return 1; }
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid); }
        windows.push(Window { id: hwnd as usize as u64, title: String::from_utf16_lossy(&title[..length as usize]), pid, active: unsafe { GetForegroundWindow() } == hwnd, bounds: [rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top], dpi: unsafe { GetDpiForWindow(hwnd) } });
        1
    }
    fn windows() -> Result<Vec<Window>, String> {
        let mut result: Vec<Window> = Vec::new();
        let complete = unsafe { EnumWindows(Some(window_callback), &mut result as *mut _ as LPARAM) };
        if complete == 0 && result.len() < 128 { return Err(failure()); }
        Ok(result)
    }
    fn shortcut(codes: &[u16]) -> Result<(), String> {
        let mut events = Vec::new();
        for code in codes {
            let mut event: INPUT = unsafe { std::mem::zeroed() };
            event.r#type = INPUT_KEYBOARD;
            event.Anonymous.ki = KEYBDINPUT { wVk: *code, wScan: 0, dwFlags: 0, time: 0, dwExtraInfo: 0 };
            events.push(event);
        }
        for i in (0..codes.len()).rev() { let mut up = events[i]; unsafe { up.Anonymous.ki.dwFlags |= KEYEVENTF_KEYUP; } events.push(up); }
        send(&events)
    }
    struct Surface { screen: HDC, memory: HDC, bitmap: HBITMAP, old: HGDIOBJ }
    impl Drop for Surface {
        fn drop(&mut self) { unsafe {
            if !self.old.is_null() { SelectObject(self.memory, self.old); }
            if !self.bitmap.is_null() { DeleteObject(self.bitmap); }
            if !self.memory.is_null() { DeleteDC(self.memory); }
            if !self.screen.is_null() { ReleaseDC(std::ptr::null_mut(), self.screen); }
        } }
    }
    fn failure() -> String { format!("desktop operation failed (OS error {}; locked, protected or unavailable desktop possible)", unsafe { GetLastError() }) }
    fn send(events: &[INPUT]) -> Result<(), String> {
        let sent = unsafe { SendInput(events.len() as u32, events.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
        if sent == events.len() as u32 { Ok(()) } else {
            // Release any key/button whose down event may have reached the desktop.
            for event in events { unsafe {
                let mut release = *event;
                if release.r#type == INPUT_KEYBOARD { release.Anonymous.ki.dwFlags |= KEYEVENTF_KEYUP; }
                else if release.r#type == INPUT_MOUSE { release.Anonymous.mi.dwFlags = MOUSEEVENTF_LEFTUP | MOUSEEVENTF_RIGHTUP; }
                SendInput(1, &release, std::mem::size_of::<INPUT>() as i32);
            } }
            Err(failure())
        }
    }
    fn key(code: u16, unicode: bool) -> Result<(), String> {
        let mut down: INPUT = unsafe { std::mem::zeroed() };
        down.r#type = INPUT_KEYBOARD;
        down.Anonymous.ki = KEYBDINPUT { wVk: if unicode { 0 } else { code }, wScan: if unicode { code } else { 0 }, dwFlags: if unicode { KEYEVENTF_UNICODE } else { 0 }, time: 0, dwExtraInfo: 0 };
        let mut up = down;
        unsafe { up.Anonymous.ki.dwFlags |= KEYEVENTF_KEYUP; }
        send(&[down, up])
    }
    fn capture(region: Option<(i32, i32, i32, i32)>) -> Result<Capture, String> { unsafe {
        let vl = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vt = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        let (left, top, sw, sh) = region.unwrap_or((vl, vt, vw, vh));
        if left < vl || top < vt || left as i64 + sw as i64 > vl as i64 + vw as i64 || top as i64 + sh as i64 > vt as i64 + vh as i64 { return Err("capture region must lie inside the virtual desktop".into()); }
        if sw <= 0 || sh <= 0 || sw > 32768 || sh > 32768 { return Err("invalid desktop dimensions".into()); }
        let scale = (1280.0 / sw as f64).min(720.0 / sh as f64).min(1.0);
        let width = ((sw as f64 * scale) as i32).max(1);
        let height = ((sh as f64 * scale) as i32).max(1);
        let mut surface = Surface { screen: GetDC(std::ptr::null_mut()), memory: std::ptr::null_mut(), bitmap: std::ptr::null_mut(), old: std::ptr::null_mut() };
        if surface.screen.is_null() { return Err(failure()); }
        surface.memory = CreateCompatibleDC(surface.screen);
        if surface.memory.is_null() { return Err(failure()); }
        surface.bitmap = CreateCompatibleBitmap(surface.screen, width, height);
        if surface.bitmap.is_null() { return Err(failure()); }
        surface.old = SelectObject(surface.memory, surface.bitmap);
        if surface.old.is_null() || surface.old as isize == -1 { surface.old = std::ptr::null_mut(); return Err(failure()); }
        if StretchBlt(surface.memory, 0, 0, width, height, surface.screen, left, top, sw, sh, SRCCOPY | CAPTUREBLT) == 0 { return Err(failure()); }
        SelectObject(surface.memory, surface.old);
        surface.old = std::ptr::null_mut();
        let size = width as usize * height as usize * 4;
        let mut pixels = vec![0u8; size];
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        if GetDIBits(surface.memory, surface.bitmap, 0, height as u32, pixels.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS) != height { return Err(failure()); }
        let mut bmp = Vec::with_capacity(54 + size);
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&((54 + size) as u32).to_le_bytes());
        bmp.extend_from_slice(&[0; 4]); bmp.extend_from_slice(&54u32.to_le_bytes());
        bmp.extend_from_slice(&40u32.to_le_bytes()); bmp.extend_from_slice(&width.to_le_bytes()); bmp.extend_from_slice(&(-height).to_le_bytes());
        bmp.extend_from_slice(&1u16.to_le_bytes()); bmp.extend_from_slice(&32u16.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes()); bmp.extend_from_slice(&(size as u32).to_le_bytes()); bmp.extend_from_slice(&[0; 16]); bmp.extend_from_slice(&pixels);
        Ok(Capture { bmp, width, height, left, top, screen_width: sw, screen_height: sh })
    } }
    pub fn perform(action: &Action, expected_window: Option<u64>) -> Result<Report, String> {
        if expected_window.is_some_and(|id| unsafe { GetForegroundWindow() } as usize as u64 != id) { return Err("focus changed: no input sent; observe windows and retry with the new intended window".into()); }
        let _dpi = DpiScope::enter()?;
        // UIPI still applies; we never switch to the UAC secure desktop.
        match action {
            Action::Accessibility(_) | Action::AccessibilityInvoke(..) => return Err("UIA must run in the isolated server worker".into()),
            Action::Capture => return capture(None).map(|c| Report { capture: Some(c), ..Report::default() }),
            Action::Region(x, y, w, h) => return capture(Some((*x, *y, *w, *h))).map(|c| Report { capture: Some(c), ..Report::default() }),
            Action::Windows => return Ok(Report { windows: windows()?, verified: true, ..Report::default() }),
            Action::Focus(id) => {
                let hwnd = *id as usize as HWND;
                if !windows()?.iter().any(|w| w.id == *id) { return Err("window no longer available; list windows again".into()); }
                unsafe { ShowWindow(hwnd, SW_RESTORE); SetForegroundWindow(hwnd); }
                if unsafe { GetForegroundWindow() } != hwnd { return Err("Windows refused foreground activation; select the window locally then retry".into()); }
                return Ok(Report { windows: windows()?, verified: true, ..Report::default() });
            }
            Action::Shortcut(codes) => shortcut(codes)?,
            Action::Scroll(delta) => {
                let mut event: INPUT = unsafe { std::mem::zeroed() }; event.r#type = INPUT_MOUSE;
                event.Anonymous.mi = MOUSEINPUT { dx: 0, dy: 0, mouseData: *delta as u32, dwFlags: MOUSEEVENTF_WHEEL, time: 0, dwExtraInfo: 0 };
                send(&[event])?;
            }
            Action::Move(x, y) | Action::Click(x, y) | Action::RightClick(x, y) | Action::DoubleClick(x, y) => {
                if unsafe { SetCursorPos(*x, *y) } == 0 { return Err(failure()); }
                if !matches!(action, Action::Move(..)) {
                    let mut down: INPUT = unsafe { std::mem::zeroed() }; down.r#type = INPUT_MOUSE;
                    down.Anonymous.mi = MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: if matches!(action, Action::RightClick(..)) { MOUSEEVENTF_RIGHTDOWN } else { MOUSEEVENTF_LEFTDOWN }, time: 0, dwExtraInfo: 0 };
                    let mut up = down; up.Anonymous.mi.dwFlags = if matches!(action, Action::RightClick(..)) { MOUSEEVENTF_RIGHTUP } else { MOUSEEVENTF_LEFTUP };
                    send(&[down, up])?;
                    if matches!(action, Action::DoubleClick(..)) { send(&[down, up])?; }
                }
            }
            Action::Text(text) => for code in text.encode_utf16() { key(code, true)?; },
            Action::Key(code) => key(*code, false)?,
        }
        Ok(Report::default())
    }
}
#[cfg(test)]
mod tests {
    #[cfg(not(windows))]
    #[test]
    fn unsupported_is_an_error_not_fake_success() { assert!(super::perform(&super::Action::Capture).is_err()); }
}
