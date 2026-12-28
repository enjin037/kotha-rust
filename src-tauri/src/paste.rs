use arboard::Clipboard;
use std::thread;
use std::time::{Duration, Instant};

#[cfg(windows)]
use windows_sys::Win32::System::DataExchange::IsClipboardFormatAvailable;
#[cfg(windows)]
use windows_sys::Win32::System::Diagnostics::Debug::Beep;
#[cfg(windows)]
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
#[cfg(windows)]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    VK_CONTROL, VK_MENU, VK_SHIFT, VK_SPACE,
};

/// Play a short non-blocking feedback chime on Windows.
pub fn play_chime(freq_hz: u32, duration_ms: u32) {
    #[cfg(windows)]
    {
        thread::spawn(move || unsafe {
            let _ = Beep(freq_hz, duration_ms);
        });
    }
    #[cfg(not(windows))]
    {
        let _ = (freq_hz, duration_ms);
    }
}

/// Wait up to `timeout` until Ctrl, Alt, Shift, and Space are released so
/// synthetic Ctrl+V never collides with Ctrl+Alt+Space.
#[cfg(windows)]
fn wait_for_modifiers_released(timeout: Duration) {
    let deadline = Instant::now() + timeout;
    let keys = [
        VK_CONTROL as i32,
        VK_MENU as i32,
        VK_SHIFT as i32,
        VK_SPACE as i32,
    ];
    while Instant::now() < deadline {
        let any_held = keys
            .iter()
            .any(|&vk| unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 });
        if !any_held {
            return;
        }
        thread::sleep(Duration::from_millis(8));
    }
}

#[cfg(not(windows))]
fn wait_for_modifiers_released(_timeout: Duration) {}

/// Return true only when the Windows clipboard currently holds Unicode text
/// (so we never overwrite images or file lists when restoring).
#[cfg(windows)]
fn clipboard_has_text() -> bool {
    unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT as u32) != 0 }
}

#[cfg(not(windows))]
fn clipboard_has_text() -> bool {
    true
}

#[cfg(windows)]
fn send_ctrl_v() -> Result<(), String> {
    const VK_V: u16 = 0x56;

    let make_key = |vk: u16, flags: u32| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };

    let inputs = [
        make_key(VK_CONTROL, 0),
        make_key(VK_V, 0),
        make_key(VK_V, KEYEVENTF_KEYUP),
        make_key(VK_CONTROL, KEYEVENTF_KEYUP),
    ];

    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };

    if sent != inputs.len() as u32 {
        return Err(format!(
            "SendInput dispatched {sent}/{} keyboard events.",
            inputs.len()
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
fn send_ctrl_v() -> Result<(), String> {
    Ok(())
}

/// Copy `text` to the clipboard and optionally auto-paste via modifier-safe Ctrl+V,
/// restoring any previous text clipboard after the target window processes the paste.
pub fn deliver_transcript(
    text: &str,
    auto_paste: bool,
    restore_clipboard: bool,
) -> Result<(), String> {
    let mut clipboard =
        Clipboard::new().map_err(|err| format!("Failed to open system clipboard: {err}"))?;

    let previous_text = if restore_clipboard && clipboard_has_text() {
        clipboard.get_text().ok()
    } else {
        None
    };

    clipboard
        .set_text(text.to_string())
        .map_err(|err| format!("Failed to copy transcript to clipboard: {err}"))?;

    if auto_paste {
        wait_for_modifiers_released(Duration::from_millis(500));
        thread::sleep(Duration::from_millis(15));
        send_ctrl_v()?;

        if restore_clipboard {
            if let Some(prev) = previous_text {
                // Restore the previous clipboard asynchronously so we don't block
                // HUD dismissal or dictation-completed emission for 250 ms.
                thread::spawn(move || {
                    thread::sleep(Duration::from_millis(250));
                    if let Ok(mut cb) = Clipboard::new() {
                        let _ = cb.set_text(prev);
                    }
                });
            }
        }
    }

    Ok(())
}
