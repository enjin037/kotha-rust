//! Global shortcut descriptor table, parsing, Windows VK resolution, and rollback-safe registration.

use crate::dictation;
use std::sync::Mutex;
use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

struct KeyDescriptor {
    aliases: &'static [&'static str],
    code: Code,
    win_vk: u16,
}

/// Single source of truth for supported trigger keys: maps canonical/alias string tokens,
/// `tauri_plugin_global_shortcut::Code`, and Windows virtual-key (`VK_*`) codes together.
const KEY_DESCRIPTORS: &[KeyDescriptor] = &[
    KeyDescriptor { aliases: &["space"], code: Code::Space, win_vk: 0x20 },
    KeyDescriptor { aliases: &["tab"], code: Code::Tab, win_vk: 0x09 },
    KeyDescriptor { aliases: &["enter", "return"], code: Code::Enter, win_vk: 0x0D },
    KeyDescriptor { aliases: &["backspace"], code: Code::Backspace, win_vk: 0x08 },
    KeyDescriptor { aliases: &["delete", "del"], code: Code::Delete, win_vk: 0x2E },
    KeyDescriptor { aliases: &["insert", "ins"], code: Code::Insert, win_vk: 0x2D },
    KeyDescriptor { aliases: &["home"], code: Code::Home, win_vk: 0x24 },
    KeyDescriptor { aliases: &["end"], code: Code::End, win_vk: 0x23 },
    KeyDescriptor { aliases: &["pageup", "pgup"], code: Code::PageUp, win_vk: 0x21 },
    KeyDescriptor { aliases: &["pagedown", "pgdn"], code: Code::PageDown, win_vk: 0x22 },
    KeyDescriptor { aliases: &["up", "arrowup"], code: Code::ArrowUp, win_vk: 0x26 },
    KeyDescriptor { aliases: &["down", "arrowdown"], code: Code::ArrowDown, win_vk: 0x28 },
    KeyDescriptor { aliases: &["left", "arrowleft"], code: Code::ArrowLeft, win_vk: 0x25 },
    KeyDescriptor { aliases: &["right", "arrowright"], code: Code::ArrowRight, win_vk: 0x27 },
    KeyDescriptor { aliases: &["pause"], code: Code::Pause, win_vk: 0x13 },
    KeyDescriptor { aliases: &["scrolllock"], code: Code::ScrollLock, win_vk: 0x91 },
    KeyDescriptor { aliases: &["printscreen", "prtsc"], code: Code::PrintScreen, win_vk: 0x2C },
    KeyDescriptor { aliases: &["capslock"], code: Code::CapsLock, win_vk: 0x14 },
    KeyDescriptor { aliases: &["backquote", "grave", "`"], code: Code::Backquote, win_vk: 0xC0 },
    KeyDescriptor { aliases: &["minus", "-"], code: Code::Minus, win_vk: 0xBD },
    KeyDescriptor { aliases: &["equal", "="], code: Code::Equal, win_vk: 0xBB },
    KeyDescriptor { aliases: &["bracketleft", "["], code: Code::BracketLeft, win_vk: 0xDB },
    KeyDescriptor { aliases: &["bracketright", "]"], code: Code::BracketRight, win_vk: 0xDD },
    KeyDescriptor { aliases: &["backslash", "\\"], code: Code::Backslash, win_vk: 0xDC },
    KeyDescriptor { aliases: &["semicolon", ";"], code: Code::Semicolon, win_vk: 0xBA },
    KeyDescriptor { aliases: &["quote", "'"], code: Code::Quote, win_vk: 0xDE },
    KeyDescriptor { aliases: &["comma", ","], code: Code::Comma, win_vk: 0xBC },
    KeyDescriptor { aliases: &["period", "."], code: Code::Period, win_vk: 0xBE },
    KeyDescriptor { aliases: &["slash", "/"], code: Code::Slash, win_vk: 0xBF },
    KeyDescriptor { aliases: &["numpad0"], code: Code::Numpad0, win_vk: 0x60 },
    KeyDescriptor { aliases: &["numpad1"], code: Code::Numpad1, win_vk: 0x61 },
    KeyDescriptor { aliases: &["numpad2"], code: Code::Numpad2, win_vk: 0x62 },
    KeyDescriptor { aliases: &["numpad3"], code: Code::Numpad3, win_vk: 0x63 },
    KeyDescriptor { aliases: &["numpad4"], code: Code::Numpad4, win_vk: 0x64 },
    KeyDescriptor { aliases: &["numpad5"], code: Code::Numpad5, win_vk: 0x65 },
    KeyDescriptor { aliases: &["numpad6"], code: Code::Numpad6, win_vk: 0x66 },
    KeyDescriptor { aliases: &["numpad7"], code: Code::Numpad7, win_vk: 0x67 },
    KeyDescriptor { aliases: &["numpad8"], code: Code::Numpad8, win_vk: 0x68 },
    KeyDescriptor { aliases: &["numpad9"], code: Code::Numpad9, win_vk: 0x69 },
    KeyDescriptor { aliases: &["a"], code: Code::KeyA, win_vk: b'A' as u16 },
    KeyDescriptor { aliases: &["b"], code: Code::KeyB, win_vk: b'B' as u16 },
    KeyDescriptor { aliases: &["c"], code: Code::KeyC, win_vk: b'C' as u16 },
    KeyDescriptor { aliases: &["d"], code: Code::KeyD, win_vk: b'D' as u16 },
    KeyDescriptor { aliases: &["e"], code: Code::KeyE, win_vk: b'E' as u16 },
    KeyDescriptor { aliases: &["f"], code: Code::KeyF, win_vk: b'F' as u16 },
    KeyDescriptor { aliases: &["g"], code: Code::KeyG, win_vk: b'G' as u16 },
    KeyDescriptor { aliases: &["h"], code: Code::KeyH, win_vk: b'H' as u16 },
    KeyDescriptor { aliases: &["i"], code: Code::KeyI, win_vk: b'I' as u16 },
    KeyDescriptor { aliases: &["j"], code: Code::KeyJ, win_vk: b'J' as u16 },
    KeyDescriptor { aliases: &["k"], code: Code::KeyK, win_vk: b'K' as u16 },
    KeyDescriptor { aliases: &["l"], code: Code::KeyL, win_vk: b'L' as u16 },
    KeyDescriptor { aliases: &["m"], code: Code::KeyM, win_vk: b'M' as u16 },
    KeyDescriptor { aliases: &["n"], code: Code::KeyN, win_vk: b'N' as u16 },
    KeyDescriptor { aliases: &["o"], code: Code::KeyO, win_vk: b'O' as u16 },
    KeyDescriptor { aliases: &["p"], code: Code::KeyP, win_vk: b'P' as u16 },
    KeyDescriptor { aliases: &["q"], code: Code::KeyQ, win_vk: b'Q' as u16 },
    KeyDescriptor { aliases: &["r"], code: Code::KeyR, win_vk: b'R' as u16 },
    KeyDescriptor { aliases: &["s"], code: Code::KeyS, win_vk: b'S' as u16 },
    KeyDescriptor { aliases: &["t"], code: Code::KeyT, win_vk: b'T' as u16 },
    KeyDescriptor { aliases: &["u"], code: Code::KeyU, win_vk: b'U' as u16 },
    KeyDescriptor { aliases: &["v"], code: Code::KeyV, win_vk: b'V' as u16 },
    KeyDescriptor { aliases: &["w"], code: Code::KeyW, win_vk: b'W' as u16 },
    KeyDescriptor { aliases: &["x"], code: Code::KeyX, win_vk: b'X' as u16 },
    KeyDescriptor { aliases: &["y"], code: Code::KeyY, win_vk: b'Y' as u16 },
    KeyDescriptor { aliases: &["z"], code: Code::KeyZ, win_vk: b'Z' as u16 },
    KeyDescriptor { aliases: &["0"], code: Code::Digit0, win_vk: b'0' as u16 },
    KeyDescriptor { aliases: &["1"], code: Code::Digit1, win_vk: b'1' as u16 },
    KeyDescriptor { aliases: &["2"], code: Code::Digit2, win_vk: b'2' as u16 },
    KeyDescriptor { aliases: &["3"], code: Code::Digit3, win_vk: b'3' as u16 },
    KeyDescriptor { aliases: &["4"], code: Code::Digit4, win_vk: b'4' as u16 },
    KeyDescriptor { aliases: &["5"], code: Code::Digit5, win_vk: b'5' as u16 },
    KeyDescriptor { aliases: &["6"], code: Code::Digit6, win_vk: b'6' as u16 },
    KeyDescriptor { aliases: &["7"], code: Code::Digit7, win_vk: b'7' as u16 },
    KeyDescriptor { aliases: &["8"], code: Code::Digit8, win_vk: b'8' as u16 },
    KeyDescriptor { aliases: &["9"], code: Code::Digit9, win_vk: b'9' as u16 },
    KeyDescriptor { aliases: &["f1"], code: Code::F1, win_vk: 0x70 },
    KeyDescriptor { aliases: &["f2"], code: Code::F2, win_vk: 0x71 },
    KeyDescriptor { aliases: &["f3"], code: Code::F3, win_vk: 0x72 },
    KeyDescriptor { aliases: &["f4"], code: Code::F4, win_vk: 0x73 },
    KeyDescriptor { aliases: &["f5"], code: Code::F5, win_vk: 0x74 },
    KeyDescriptor { aliases: &["f6"], code: Code::F6, win_vk: 0x75 },
    KeyDescriptor { aliases: &["f7"], code: Code::F7, win_vk: 0x76 },
    KeyDescriptor { aliases: &["f8"], code: Code::F8, win_vk: 0x77 },
    KeyDescriptor { aliases: &["f9"], code: Code::F9, win_vk: 0x78 },
    KeyDescriptor { aliases: &["f10"], code: Code::F10, win_vk: 0x79 },
    KeyDescriptor { aliases: &["f11"], code: Code::F11, win_vk: 0x7A },
    KeyDescriptor { aliases: &["f12"], code: Code::F12, win_vk: 0x7B },
    KeyDescriptor { aliases: &["f13"], code: Code::F13, win_vk: 0x7C },
    KeyDescriptor { aliases: &["f14"], code: Code::F14, win_vk: 0x7D },
    KeyDescriptor { aliases: &["f15"], code: Code::F15, win_vk: 0x7E },
    KeyDescriptor { aliases: &["f16"], code: Code::F16, win_vk: 0x7F },
    KeyDescriptor { aliases: &["f17"], code: Code::F17, win_vk: 0x80 },
    KeyDescriptor { aliases: &["f18"], code: Code::F18, win_vk: 0x81 },
    KeyDescriptor { aliases: &["f19"], code: Code::F19, win_vk: 0x82 },
    KeyDescriptor { aliases: &["f20"], code: Code::F20, win_vk: 0x83 },
    KeyDescriptor { aliases: &["f21"], code: Code::F21, win_vk: 0x84 },
    KeyDescriptor { aliases: &["f22"], code: Code::F22, win_vk: 0x85 },
    KeyDescriptor { aliases: &["f23"], code: Code::F23, win_vk: 0x86 },
    KeyDescriptor { aliases: &["f24"], code: Code::F24, win_vk: 0x87 },
];

#[derive(Default)]
pub(crate) struct ActiveShortcuts {
    dictation: Mutex<Option<Shortcut>>,
    phonetic: Mutex<Option<Shortcut>>,
}

pub(crate) struct ShortcutRollback {
    dictation_changed: bool,
    phonetic_changed: bool,
    prev_dictation: Option<Shortcut>,
    prev_phonetic: Option<Shortcut>,
}

impl ShortcutRollback {
    pub(crate) fn rollback(self, app: &AppHandle) {
        // When both shortcuts changed (including swapping them), unregister both first so restoring never collides.
        if self.dictation_changed && self.phonetic_changed {
            let _ = apply_dictation_shortcut(app, None);
            let _ = apply_phonetic_shortcut(app, None);
        }
        if self.dictation_changed {
            let _ = apply_dictation_shortcut(app, self.prev_dictation);
        }
        if self.phonetic_changed {
            let _ = apply_phonetic_shortcut(app, self.prev_phonetic);
        }
    }
}

pub(crate) fn parse_shortcut_string(raw: &str) -> Result<Shortcut, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("shortcut string cannot be empty".to_string());
    }

    let mut modifiers = Modifiers::empty();
    let mut code: Option<Code> = None;

    for token in trimmed.split('+').map(|part| part.trim()).filter(|p| !p.is_empty()) {
        let lower = token.to_ascii_lowercase();
        match lower.as_str() {
            "ctrl" | "control" => modifiers |= Modifiers::CONTROL,
            "alt" => modifiers |= Modifiers::ALT,
            "shift" => modifiers |= Modifiers::SHIFT,
            "super" | "win" | "meta" | "cmd" => modifiers |= Modifiers::SUPER,
            other => {
                let parsed = KEY_DESCRIPTORS
                    .iter()
                    .find(|desc| desc.aliases.contains(&other))
                    .map(|desc| desc.code)
                    .ok_or_else(|| format!("unsupported shortcut key '{token}'"))?;
                if code.replace(parsed).is_some() {
                    return Err(format!("multiple key tokens in shortcut '{raw}'"));
                }
            }
        }
    }

    let key = code.ok_or_else(|| format!("shortcut '{raw}' is missing a trigger key"))?;
    let mods = if modifiers.is_empty() {
        None
    } else {
        Some(modifiers)
    };
    Ok(Shortcut::new(mods, key))
}

pub(crate) fn shortcut_code_to_win_vk(code: Code) -> Option<u16> {
    KEY_DESCRIPTORS
        .iter()
        .find(|desc| desc.code == code)
        .map(|desc| desc.win_vk)
}

fn apply_shortcut_slot<F>(
    app: &AppHandle,
    slot: &Mutex<Option<Shortcut>>,
    slot_name: &str,
    target: Option<Shortcut>,
    bind: F,
) -> Result<(), String>
where
    F: Fn(&AppHandle, Shortcut) -> Result<(), String>,
{
    let mut guard = slot
        .lock()
        .map_err(|_| format!("{slot_name} shortcut lock poisoned"))?;
    if *guard == target {
        return Ok(());
    }
    let prev = guard.take();
    if let Some(prev_shortcut) = prev {
        let _ = app.global_shortcut().unregister(prev_shortcut);
    }
    if let Some(next_shortcut) = target {
        if let Err(err) = bind(app, next_shortcut) {
            if let Some(prev_shortcut) = prev {
                if bind(app, prev_shortcut).is_ok() {
                    *guard = Some(prev_shortcut);
                }
            }
            return Err(err);
        }
        *guard = Some(next_shortcut);
    }
    Ok(())
}

fn bind_dictation_shortcut(app: &AppHandle, shortcut: Shortcut) -> Result<(), String> {
    let trigger_vk = shortcut_code_to_win_vk(shortcut.key);
    app.global_shortcut()
        .on_shortcut(shortcut, move |app, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                dictation::handle_dictation_shortcut_pressed(app, trigger_vk);
            }
        })
        .map_err(|err| format!("failed to register dictation hotkey: {err}"))
}

fn bind_phonetic_shortcut(app: &AppHandle, shortcut: Shortcut) -> Result<(), String> {
    app.global_shortcut()
        .on_shortcut(shortcut, |app, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                crate::toggle_phonetic_keyboard_from_shortcut(app);
            }
        })
        .map_err(|err| format!("failed to register phonetic hotkey: {err}"))
}

fn apply_dictation_shortcut(app: &AppHandle, target: Option<Shortcut>) -> Result<(), String> {
    let state = app.state::<ActiveShortcuts>();
    apply_shortcut_slot(app, &state.dictation, "dictation", target, bind_dictation_shortcut)
}

fn apply_phonetic_shortcut(app: &AppHandle, target: Option<Shortcut>) -> Result<(), String> {
    let state = app.state::<ActiveShortcuts>();
    apply_shortcut_slot(app, &state.phonetic, "phonetic", target, bind_phonetic_shortcut)
}

pub(crate) fn register_dictation_hotkey(app: &AppHandle, hotkey_str: &str) -> Result<(), String> {
    let parsed = parse_shortcut_string(hotkey_str)?;
    apply_dictation_shortcut(app, Some(parsed))
}

pub(crate) fn register_phonetic_hotkey(app: &AppHandle, hotkey_str: &str) -> Result<(), String> {
    let parsed = parse_shortcut_string(hotkey_str)?;
    apply_phonetic_shortcut(app, Some(parsed))
}

/// Validate, swap-safely apply, and return a rollback handle for both global shortcuts.
pub(crate) fn apply_shortcut_update(
    app: &AppHandle,
    dictation_hotkey: &str,
    phonetic_hotkey: &str,
) -> Result<ShortcutRollback, String> {
    let next_dict = parse_shortcut_string(dictation_hotkey)?;
    let next_phon = parse_shortcut_string(phonetic_hotkey)?;
    if next_dict == next_phon {
        return Err(
            "dictation shortcut and phonetic keyboard shortcut cannot be the same.".to_string(),
        );
    }

    let state = app.state::<ActiveShortcuts>();
    let prev_dictation = state.dictation.lock().ok().and_then(|g| *g);
    let prev_phonetic = state.phonetic.lock().ok().and_then(|g| *g);

    let dictation_changed = prev_dictation != Some(next_dict);
    let phonetic_changed = prev_phonetic != Some(next_phon);

    let rollback = ShortcutRollback {
        dictation_changed,
        phonetic_changed,
        prev_dictation,
        prev_phonetic,
    };

    // When both shortcuts change (including swapping them), unregister both first so they never collide.
    if dictation_changed && phonetic_changed {
        let _ = apply_dictation_shortcut(app, None);
        let _ = apply_phonetic_shortcut(app, None);
    }

    if dictation_changed {
        if let Err(err) = apply_dictation_shortcut(app, Some(next_dict)) {
            rollback.rollback(app);
            return Err(err);
        }
    }

    if phonetic_changed {
        if let Err(err) = apply_phonetic_shortcut(app, Some(next_phon)) {
            rollback.rollback(app);
            return Err(err);
        }
    }

    Ok(rollback)
}

pub(crate) struct TauriShortcutsAdapter {
    pub(crate) app: AppHandle,
}

impl crate::settings_coordinator::ShortcutsAdapter for TauriShortcutsAdapter {
    fn apply(
        &self,
        dictation_hotkey: &str,
        phonetic_hotkey: &str,
    ) -> Result<crate::settings_coordinator::ShortcutRollbackFn, String> {
        let rollback = apply_shortcut_update(&self.app, dictation_hotkey, phonetic_hotkey)?;
        let app = self.app.clone();
        Ok(Box::new(move || rollback.rollback(&app)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_shortcut_strings() {
        assert_eq!(
            parse_shortcut_string("Ctrl+Alt+B").unwrap(),
            Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyB)
        );
        assert_eq!(
            parse_shortcut_string("ctrl + shift + b").unwrap(),
            Shortcut::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::KeyB)
        );
        assert_eq!(
            parse_shortcut_string("Alt+Shift+B").unwrap(),
            Shortcut::new(Some(Modifiers::ALT | Modifiers::SHIFT), Code::KeyB)
        );
        assert_eq!(
            parse_shortcut_string("F9").unwrap(),
            Shortcut::new(None, Code::F9)
        );
        assert_eq!(
            parse_shortcut_string("Ctrl+Alt+Space").unwrap(),
            Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::Space)
        );
        assert_eq!(
            parse_shortcut_string("Pause").unwrap(),
            Shortcut::new(None, Code::Pause)
        );
        assert_eq!(
            parse_shortcut_string("Insert").unwrap(),
            Shortcut::new(None, Code::Insert)
        );
        assert_eq!(
            parse_shortcut_string("F24").unwrap(),
            Shortcut::new(None, Code::F24)
        );
        assert_eq!(
            parse_shortcut_string("Alt+Numpad0").unwrap(),
            Shortcut::new(Some(Modifiers::ALT), Code::Numpad0)
        );
        assert_eq!(
            parse_shortcut_string("Ctrl+Up").unwrap(),
            Shortcut::new(Some(Modifiers::CONTROL), Code::ArrowUp)
        );
        assert_eq!(shortcut_code_to_win_vk(Code::Space), Some(0x20));
        assert_eq!(shortcut_code_to_win_vk(Code::F9), Some(0x78));
        assert_eq!(shortcut_code_to_win_vk(Code::Pause), Some(0x13));
    }

    #[test]
    fn every_descriptor_round_trips_alias_to_code_and_win_vk() {
        for desc in KEY_DESCRIPTORS {
            for alias in desc.aliases {
                let parsed = parse_shortcut_string(alias).expect("alias should parse");
                assert_eq!(parsed.key, desc.code);
                assert_eq!(shortcut_code_to_win_vk(parsed.key), Some(desc.win_vk));
            }
        }
    }

    #[test]
    fn rejects_invalid_or_incomplete_shortcut_strings() {
        assert!(parse_shortcut_string("").is_err());
        assert!(parse_shortcut_string("Ctrl+Alt").is_err());
        assert!(parse_shortcut_string("Ctrl+Alt+UnknownKey").is_err());
        assert!(parse_shortcut_string("Ctrl+A+B").is_err());
    }
}
