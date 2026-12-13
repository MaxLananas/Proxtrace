//! Bounded, one-shot interaction with the current interactive Windows desktop.
//! No secure-desktop access, elevation or persistent key/button holds.
#[derive(Clone, Debug)]
pub enum Action { Capture, Move(i32, i32), Click(i32, i32), Text(String), Key(u16) }
#[derive(Debug)]
pub struct Capture { pub bmp: Vec<u8>, pub width: i32, pub height: i32, pub left: i32, pub top: i32, pub screen_width: i32, pub screen_height: i32 }
pub fn perform(action: &Action) -> Result<Option<Capture>, String> {
    #[cfg(windows)] { native::perform(action) }
    #[cfg(not(windows))] { let _ = action; Err("desktop requires an interactive Windows session".into()) }
}
#[cfg(windows)]
mod native {
    use super::*;
    use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::{WindowsAndMessaging::*, Input::KeyboardAndMouse::*}};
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
                else if release.r#type == INPUT_MOUSE { release.Anonymous.mi.dwFlags = MOUSEEVENTF_LEFTUP; }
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
    fn capture() -> Result<Capture, String> { unsafe {
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let sw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let sh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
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
    pub fn perform(action: &Action) -> Result<Option<Capture>, String> {
        // UIPI still applies; we never switch to the UAC secure desktop.
        match action {
            Action::Capture => return capture().map(Some),
            Action::Move(x, y) | Action::Click(x, y) => {
                if unsafe { SetCursorPos(*x, *y) } == 0 { return Err(failure()); }
                if matches!(action, Action::Click(..)) {
                    let mut down: INPUT = unsafe { std::mem::zeroed() }; down.r#type = INPUT_MOUSE;
                    down.Anonymous.mi = MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: MOUSEEVENTF_LEFTDOWN, time: 0, dwExtraInfo: 0 };
                    let mut up = down; unsafe { up.Anonymous.mi.dwFlags = MOUSEEVENTF_LEFTUP; }
                    send(&[down, up])?;
                }
            }
            Action::Text(text) => for code in text.encode_utf16() { key(code, true)?; },
            Action::Key(code) => key(*code, false)?,
        }
        Ok(None)
    }
}
#[cfg(test)]
mod tests {
    #[cfg(not(windows))]
    #[test]
    fn unsupported_is_an_error_not_fake_success() { assert!(super::perform(&super::Action::Capture).is_err()); }
}
