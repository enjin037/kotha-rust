//! Thin Windows `WH_KEYBOARD_LL` + `SendInput` adapter for kotha's system-wide Phonetic Keyboard.
//!
//! All phonetic conversion and word-boundary buffering lives in `crate::phonetic` so this module
//! remains a thin platform adapter that runs a lightweight Win32 message loop only while enabled,
//! ignores kotha's own injected events (`LLKHF_INJECTED`), tracks foreground HWND / idle / mouse
//! clicks for safe buffer resets, auto-pauses in IDEs & terminals, and unhooks cleanly on exit.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

#[derive(Debug)]
pub struct HookSharedConfig {
    pub pause_in_code: AtomicBool,
    pub bangla_digits: AtomicBool,
}

impl Default for HookSharedConfig {
    fn default() -> Self {
        Self {
            pause_in_code: AtomicBool::new(true),
            bangla_digits: AtomicBool::new(true),
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::HookSharedConfig;
    use crate::phonetic::{
        is_code_or_terminal_process, BoundaryKey, KeyAction, KeyEvent, PhoneticOptions,
        PhoneticSession,
    };
    use std::cell::RefCell;
    use std::path::Path;
    use std::ptr;
    use std::sync::{atomic::Ordering, mpsc, Arc, OnceLock};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::Threading::{
        GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
        KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_DELETE, VK_DOWN,
        VK_END, VK_ESCAPE, VK_HOME, VK_INSERT, VK_LBUTTON, VK_LCONTROL, VK_LEFT, VK_LMENU,
        VK_LSHIFT, VK_LWIN, VK_MBUTTON, VK_MENU, VK_NEXT, VK_NUMPAD0, VK_NUMPAD9, VK_OEM_1,
        VK_OEM_2, VK_OEM_3, VK_OEM_4, VK_OEM_5, VK_OEM_6, VK_OEM_7, VK_OEM_COMMA, VK_OEM_MINUS,
        VK_OEM_PERIOD, VK_OEM_PLUS, VK_PRIOR, VK_RBUTTON, VK_RCONTROL, VK_RETURN, VK_RIGHT,
        VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, PeekMessageW,
        PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT,
        LLKHF_INJECTED, MSG, PM_NOREMOVE, WH_KEYBOARD_LL, WM_KEYDOWN, WM_QUIT, WM_SYSKEYDOWN,
    };

    const KOTHA_EXTRA_INFO: usize = 0x4B4F_5448;
    const IDLE_RESET_GAP: Duration = Duration::from_secs(5);

    static SHARED_CONFIG: OnceLock<Arc<HookSharedConfig>> = OnceLock::new();

    struct HookThreadState {
        session: PhoneticSession,
        last_hwnd: isize,
        last_hwnd_is_code: bool,
        last_keystroke: Option<Instant>,
    }

    impl Default for HookThreadState {
        fn default() -> Self {
            Self {
                session: PhoneticSession::new(),
                last_hwnd: 0,
                last_hwnd_is_code: false,
                last_keystroke: None,
            }
        }
    }

    thread_local! {
        static STATE: RefCell<HookThreadState> = RefCell::new(HookThreadState::default());
    }

    pub struct HookHandle {
        thread_id: u32,
        join_handle: Option<JoinHandle<()>>,
    }

    impl HookHandle {
        pub fn stop(mut self) {
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
            }
            if let Some(handle) = self.join_handle.take() {
                let _ = handle.join();
            }
        }
    }

    impl Drop for HookHandle {
        fn drop(&mut self) {
            if let Some(handle) = self.join_handle.take() {
                unsafe {
                    let _ = PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
                }
                let _ = handle.join();
            }
        }
    }

    pub fn spawn_hook(config: Arc<HookSharedConfig>) -> Result<HookHandle, String> {
        let _ = SHARED_CONFIG.set(config);
        let (tx, rx) = mpsc::sync_channel::<Result<u32, String>>(1);

        let join_handle = thread::Builder::new()
            .name("kotha-phonetic-hook".to_string())
            .spawn(move || unsafe {
                let mut msg: MSG = std::mem::zeroed();
                let _ = PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_NOREMOVE);

                // Prime mouse click state flags so the first keystroke doesn't see a stale click.
                let _ = GetAsyncKeyState(VK_LBUTTON as i32);
                let _ = GetAsyncKeyState(VK_RBUTTON as i32);
                let _ = GetAsyncKeyState(VK_MBUTTON as i32);

                let tid = GetCurrentThreadId();
                let hook: HHOOK = SetWindowsHookExW(
                    WH_KEYBOARD_LL,
                    Some(low_level_keyboard_proc),
                    ptr::null_mut(),
                    0,
                );
                if hook.is_null() {
                    let _ = tx.send(Err("failed to install windows keyboard hook".to_string()));
                    return;
                }

                let _ = tx.send(Ok(tid));

                while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {}

                let _ = UnhookWindowsHookEx(hook);
            })
            .map_err(|err| format!("failed to spawn phonetic hook thread: {err}"))?;

        match rx.recv() {
            Ok(Ok(thread_id)) => Ok(HookHandle {
                thread_id,
                join_handle: Some(join_handle),
            }),
            Ok(Err(err)) => {
                let _ = join_handle.join();
                Err(err)
            }
            Err(_) => {
                let _ = join_handle.join();
                Err("phonetic hook thread exited before initialization".to_string())
            }
        }
    }

    fn key_is_down(vk: u16) -> bool {
        unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
    }

    fn mouse_clicked_since_last_check() -> bool {
        unsafe {
            let l = GetAsyncKeyState(VK_LBUTTON as i32) as u16;
            let r = GetAsyncKeyState(VK_RBUTTON as i32) as u16;
            let m = GetAsyncKeyState(VK_MBUTTON as i32) as u16;
            ((l | r | m) & 0x8001) != 0
        }
    }

    fn caps_lock_on() -> bool {
        unsafe { (GetKeyState(VK_CAPITAL as i32) as u16 & 0x0001) != 0 }
    }

    fn is_shift_or_caps_key(vk: u16) -> bool {
        matches!(vk, VK_SHIFT | VK_LSHIFT | VK_RSHIFT | VK_CAPITAL)
    }

    fn foreground_process_is_code_or_terminal(hwnd: HWND) -> bool {
        if hwnd.is_null() {
            return false;
        }
        unsafe {
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == 0 {
                return false;
            }
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return false;
            }
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
            CloseHandle(handle);
            if ok == 0 || len == 0 {
                return false;
            }
            let full = String::from_utf16_lossy(&buf[..len as usize]);
            let name = Path::new(&full)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&full);
            is_code_or_terminal_process(name)
        }
    }

    fn map_vk_to_key_event(vk: u16, shift: bool, caps: bool) -> Option<KeyEvent> {
        if is_shift_or_caps_key(vk) {
            return None;
        }

        // Modifier keys or chords reset the word buffer without interfering.
        if matches!(
            vk,
            VK_CONTROL | VK_LCONTROL | VK_RCONTROL | VK_MENU | VK_LMENU | VK_RMENU | VK_LWIN | VK_RWIN
        ) || key_is_down(VK_CONTROL)
            || key_is_down(VK_MENU)
            || key_is_down(VK_LWIN)
            || key_is_down(VK_RWIN)
        {
            return Some(KeyEvent::Reset);
        }

        // Navigation / control keys invalidate the current buffered word.
        if matches!(
            vk,
            VK_LEFT
                | VK_RIGHT
                | VK_UP
                | VK_DOWN
                | VK_HOME
                | VK_END
                | VK_PRIOR
                | VK_NEXT
                | VK_TAB
                | VK_ESCAPE
                | VK_DELETE
                | VK_INSERT
        ) {
            return Some(KeyEvent::Reset);
        }

        match vk {
            VK_BACK => {
                if shift {
                    Some(KeyEvent::RevertLast)
                } else {
                    Some(KeyEvent::Backspace)
                }
            }
            VK_SPACE => Some(KeyEvent::Boundary(BoundaryKey::Space)),
            VK_RETURN => Some(KeyEvent::Boundary(BoundaryKey::Enter)),
            // ASCII A..Z
            0x41..=0x5A => {
                let upper = shift ^ caps;
                let byte = if upper { vk as u8 } else { (vk as u8) + 32 };
                Some(KeyEvent::Char(byte as char))
            }
            // Top-row digits 0..9 and shifted symbols
            0x30..=0x39 => {
                if !shift {
                    Some(KeyEvent::Char(vk as u8 as char))
                } else {
                    match vk as u8 as char {
                        '6' => Some(KeyEvent::Char('^')),
                        '2' => Some(KeyEvent::Char('@')),
                        '1' => Some(KeyEvent::Boundary(BoundaryKey::Punctuation('!'))),
                        '3' => Some(KeyEvent::Boundary(BoundaryKey::Punctuation('#'))),
                        '4' => Some(KeyEvent::Boundary(BoundaryKey::Punctuation('$'))),
                        '5' => Some(KeyEvent::Boundary(BoundaryKey::Punctuation('%'))),
                        '7' => Some(KeyEvent::Boundary(BoundaryKey::Punctuation('&'))),
                        '8' => Some(KeyEvent::Boundary(BoundaryKey::Punctuation('*'))),
                        '9' => Some(KeyEvent::Boundary(BoundaryKey::Punctuation('('))),
                        '0' => Some(KeyEvent::Boundary(BoundaryKey::Punctuation(')'))),
                        _ => Some(KeyEvent::Reset),
                    }
                }
            }
            // Numpad digits
            vk if (VK_NUMPAD0..=VK_NUMPAD9).contains(&vk) => {
                let digit = (b'0' + (vk - VK_NUMPAD0) as u8) as char;
                Some(KeyEvent::Char(digit))
            }
            VK_OEM_PERIOD => Some(KeyEvent::Boundary(BoundaryKey::Punctuation(if shift {
                '>'
            } else {
                '.'
            }))),
            VK_OEM_COMMA => Some(KeyEvent::Boundary(BoundaryKey::Punctuation(if shift {
                '<'
            } else {
                ','
            }))),
            VK_OEM_2 => {
                if shift {
                    Some(KeyEvent::Boundary(BoundaryKey::Punctuation('?')))
                } else {
                    // Keep `/` inside buffer so URLs (`https://...`) pass through cleanly.
                    Some(KeyEvent::Char('/'))
                }
            }
            VK_OEM_1 => {
                if shift {
                    Some(KeyEvent::Char(':'))
                } else {
                    Some(KeyEvent::Boundary(BoundaryKey::Punctuation(';')))
                }
            }
            VK_OEM_3 => {
                if shift {
                    Some(KeyEvent::Boundary(BoundaryKey::Punctuation('~')))
                } else {
                    Some(KeyEvent::Char('`'))
                }
            }
            VK_OEM_7 => Some(KeyEvent::Boundary(BoundaryKey::Punctuation(if shift {
                '"'
            } else {
                '\''
            }))),
            VK_OEM_MINUS => {
                if shift {
                    // Keep `_` inside buffer so `snake_case` identifiers pass through untouched.
                    Some(KeyEvent::Char('_'))
                } else {
                    Some(KeyEvent::Boundary(BoundaryKey::Punctuation('-')))
                }
            }
            VK_OEM_PLUS => Some(KeyEvent::Boundary(BoundaryKey::Punctuation(if shift {
                '+'
            } else {
                '='
            }))),
            VK_OEM_4 => Some(KeyEvent::Boundary(BoundaryKey::Punctuation(if shift {
                '{'
            } else {
                '['
            }))),
            VK_OEM_6 => Some(KeyEvent::Boundary(BoundaryKey::Punctuation(if shift {
                '}'
            } else {
                ']'
            }))),
            VK_OEM_5 => Some(KeyEvent::Boundary(BoundaryKey::Punctuation(if shift {
                '|'
            } else {
                '\\'
            }))),
            _ => None,
        }
    }

    fn push_vk(inputs: &mut Vec<INPUT>, vk: u16) {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: 0,
                    time: 0,
                    dwExtraInfo: KOTHA_EXTRA_INFO,
                },
            },
        });
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: KOTHA_EXTRA_INFO,
                },
            },
        });
    }

    fn push_unicode(inputs: &mut Vec<INPUT>, text: &str) {
        for unit in text.encode_utf16() {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: KOTHA_EXTRA_INFO,
                    },
                },
            });
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: KOTHA_EXTRA_INFO,
                    },
                },
            });
        }
    }

    fn dispatch_actions(actions: &[KeyAction], boundary: Option<BoundaryKey>, release_shift: bool) {
        let mut inputs = Vec::with_capacity(36);
        let lshift_down = release_shift && key_is_down(VK_LSHIFT);
        let rshift_down = release_shift && key_is_down(VK_RSHIFT);
        if lshift_down {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_LSHIFT,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: KOTHA_EXTRA_INFO,
                    },
                },
            });
        }
        if rshift_down {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_RSHIFT,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: KOTHA_EXTRA_INFO,
                    },
                },
            });
        }

        for action in actions {
            match action {
                KeyAction::SendBackspaces(count) => {
                    for _ in 0..*count {
                        push_vk(&mut inputs, VK_BACK);
                    }
                }
                KeyAction::SendUnicode(text) => push_unicode(&mut inputs, text),
                KeyAction::SendEnter => push_vk(&mut inputs, VK_RETURN),
            }
        }

        if let Some(boundary) = boundary {
            // Re-emit the suppressed boundary key in exact order (period is already replaced by `।`).
            match boundary {
                BoundaryKey::Space => push_vk(&mut inputs, VK_SPACE),
                BoundaryKey::Enter => push_vk(&mut inputs, VK_RETURN),
                BoundaryKey::Punctuation('.') => {}
                BoundaryKey::Punctuation(ch) => {
                    let mut buf = [0u8; 4];
                    push_unicode(&mut inputs, ch.encode_utf8(&mut buf));
                }
            }
        }

        if !inputs.is_empty() {
            unsafe {
                let _ = SendInput(
                    inputs.len() as u32,
                    inputs.as_ptr(),
                    std::mem::size_of::<INPUT>() as i32,
                );
            }
        }
    }

    unsafe extern "system" fn low_level_keyboard_proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code >= 0 {
            let msg = wparam as u32;
            if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
                let kbd = &*(lparam as *const KBDLLHOOKSTRUCT);
                // Never intercept kotha's own injected events or other synthetic inputs.
                if (kbd.flags & LLKHF_INJECTED) == 0 && kbd.dwExtraInfo != KOTHA_EXTRA_INFO {
                    let hwnd = GetForegroundWindow();
                    let hwnd_key = hwnd as isize;
                    let now = Instant::now();
                    let clicked = mouse_clicked_since_last_check();
                    let (pause_in_code, bangla_digits) = SHARED_CONFIG
                        .get()
                        .map(|cfg| {
                            (
                                cfg.pause_in_code.load(Ordering::Relaxed),
                                cfg.bangla_digits.load(Ordering::Relaxed),
                            )
                        })
                        .unwrap_or((true, true));

                    let suppress = STATE.with(|cell| {
                        let mut st = cell.borrow_mut();

                        if st.last_hwnd != hwnd_key {
                            st.last_hwnd = hwnd_key;
                            st.last_hwnd_is_code = foreground_process_is_code_or_terminal(hwnd);
                            st.session.on_key(KeyEvent::Reset);
                        } else if clicked
                            || st
                                .last_keystroke
                                .is_some_and(|prev| now.duration_since(prev) > IDLE_RESET_GAP)
                        {
                            st.session.on_key(KeyEvent::Reset);
                        }
                        st.last_keystroke = Some(now);
                        st.session.set_options(PhoneticOptions { bangla_digits });

                        if pause_in_code && st.last_hwnd_is_code {
                            st.session.on_key(KeyEvent::Reset);
                            return false;
                        }

                        let shift = key_is_down(VK_SHIFT);
                        let caps = caps_lock_on();
                        if let Some(event) = map_vk_to_key_event(kbd.vkCode as u16, shift, caps) {
                            let actions = st.session.on_key(event);
                            if !actions.is_empty() {
                                match event {
                                    KeyEvent::Boundary(boundary) => {
                                        dispatch_actions(&actions, Some(boundary), false);
                                        return true;
                                    }
                                    KeyEvent::RevertLast => {
                                        dispatch_actions(&actions, None, true);
                                        return true;
                                    }
                                    _ => {}
                                }
                            }
                        }
                        false
                    });

                    if suppress {
                        return 1;
                    }
                }
            }
        }
        CallNextHookEx(ptr::null_mut(), code, wparam, lparam)
    }
}

#[cfg(not(windows))]
mod imp {
    use super::HookSharedConfig;
    use std::sync::Arc;

    pub struct HookHandle;

    impl HookHandle {
        pub fn stop(self) {}
    }

    pub fn spawn_hook(_config: Arc<HookSharedConfig>) -> Result<HookHandle, String> {
        Ok(HookHandle)
    }
}

#[derive(Clone, Default)]
pub struct PhoneticKeyboardManager {
    inner: Arc<Mutex<Option<imp::HookHandle>>>,
    config: Arc<HookSharedConfig>,
}

impl PhoneticKeyboardManager {
    pub fn current_config(&self) -> (bool, bool) {
        (
            self.config.pause_in_code.load(Ordering::Relaxed),
            self.config.bangla_digits.load(Ordering::Relaxed),
        )
    }

    pub fn sync_config(&self, pause_in_code: bool, bangla_digits: bool) {
        self.config
            .pause_in_code
            .store(pause_in_code, Ordering::Relaxed);
        self.config
            .bangla_digits
            .store(bangla_digits, Ordering::Relaxed);
    }

    pub fn set_enabled(&self, enabled: bool) -> Result<bool, String> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| "phonetic keyboard state lock poisoned".to_string())?;
        let currently_enabled = guard.is_some();
        if enabled == currently_enabled {
            return Ok(enabled);
        }
        if enabled {
            let handle = imp::spawn_hook(Arc::clone(&self.config))?;
            *guard = Some(handle);
            Ok(true)
        } else {
            if let Some(handle) = guard.take() {
                handle.stop();
            }
            Ok(false)
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.inner.lock().map(|g| g.is_some()).unwrap_or(false)
    }

    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(handle) = guard.take() {
                handle.stop();
            }
        }
    }
}
