//! Thin Windows `WH_KEYBOARD_LL` + `SendInput` adapter for kotha's system-wide Phonetic Keyboard.
//!
//! All phonetic conversion and word-boundary buffering lives in `crate::phonetic` so this module
//! remains a thin platform adapter that runs a lightweight Win32 message loop only while enabled,
//! ignores kotha's own injected events (`LLKHF_INJECTED`), and unhooks cleanly on disable or exit.

use std::sync::{Arc, Mutex};

#[cfg(windows)]
mod imp {
    use crate::phonetic::{BoundaryKey, KeyAction, KeyEvent, PhoneticSession};
    use std::cell::RefCell;
    use std::ptr;
    use std::sync::mpsc;
    use std::thread::{self, JoinHandle};
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
        KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_DELETE, VK_DOWN,
        VK_END, VK_ESCAPE, VK_HOME, VK_INSERT, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN,
        VK_MENU, VK_NEXT, VK_NUMPAD0, VK_NUMPAD9, VK_OEM_1, VK_OEM_2, VK_OEM_3, VK_OEM_4, VK_OEM_5,
        VK_OEM_6, VK_OEM_7, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS, VK_PRIOR,
        VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB,
        VK_UP,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetMessageW, PeekMessageW, PostThreadMessageW, SetWindowsHookExW,
        UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, PM_NOREMOVE,
        WH_KEYBOARD_LL, WM_KEYDOWN, WM_QUIT, WM_SYSKEYDOWN,
    };

    const KOTHA_EXTRA_INFO: usize = 0x4B4F_5448;

    thread_local! {
        static SESSION: RefCell<PhoneticSession> = RefCell::new(PhoneticSession::new());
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

    pub fn spawn_hook() -> Result<HookHandle, String> {
        let (tx, rx) = mpsc::sync_channel::<Result<u32, String>>(1);

        let join_handle = thread::Builder::new()
            .name("kotha-phonetic-hook".to_string())
            .spawn(move || unsafe {
                // Force creation of the thread's Win32 message queue before reporting thread_id.
                let mut msg: MSG = std::mem::zeroed();
                let _ = PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_NOREMOVE);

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

    fn caps_lock_on() -> bool {
        unsafe { (GetKeyState(VK_CAPITAL as i32) as u16 & 0x0001) != 0 }
    }

    fn is_shift_or_caps_key(vk: u16) -> bool {
        matches!(vk, VK_SHIFT | VK_LSHIFT | VK_RSHIFT | VK_CAPITAL)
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
            VK_BACK => Some(KeyEvent::Backspace),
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
                        '1' => Some(KeyEvent::Boundary(BoundaryKey::Punctuation('!'))),
                        '2' => Some(KeyEvent::Boundary(BoundaryKey::Punctuation('@'))),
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
            VK_OEM_2 => Some(KeyEvent::Boundary(BoundaryKey::Punctuation(if shift {
                '?'
            } else {
                '/'
            }))),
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
            VK_OEM_MINUS => Some(KeyEvent::Boundary(BoundaryKey::Punctuation(if shift {
                '_'
            } else {
                '-'
            }))),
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

    fn dispatch_actions(actions: &[KeyAction], boundary: BoundaryKey) {
        let mut inputs = Vec::with_capacity(32);
        for action in actions {
            match action {
                KeyAction::SendBackspaces(count) => {
                    for _ in 0..*count {
                        push_vk(&mut inputs, VK_BACK);
                    }
                }
                KeyAction::SendUnicode(text) => push_unicode(&mut inputs, text),
            }
        }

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
                    let shift = key_is_down(VK_SHIFT);
                    let caps = caps_lock_on();
                    if let Some(event) = map_vk_to_key_event(kbd.vkCode as u16, shift, caps) {
                        let actions = SESSION.with(|cell| cell.borrow_mut().on_key(event));
                        if !actions.is_empty() {
                            if let KeyEvent::Boundary(boundary) = event {
                                dispatch_actions(&actions, boundary);
                                // Suppress the hardware boundary key because we emitted the complete
                                // replacement + boundary atomically in exact order via SendInput.
                                return 1;
                            }
                        }
                    }
                }
            }
        }
        CallNextHookEx(ptr::null_mut(), code, wparam, lparam)
    }
}

#[cfg(not(windows))]
mod imp {
    pub struct HookHandle;

    impl HookHandle {
        pub fn stop(self) {}
    }

    pub fn spawn_hook() -> Result<HookHandle, String> {
        Ok(HookHandle)
    }
}

#[derive(Clone, Default)]
pub struct PhoneticKeyboardManager {
    inner: Arc<Mutex<Option<imp::HookHandle>>>,
}

impl PhoneticKeyboardManager {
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
            let handle = imp::spawn_hook()?;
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
