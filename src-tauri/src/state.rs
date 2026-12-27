use serde::{Deserialize, Serialize};
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DictationStatus {
    Idle,
    Listening,
}

impl DictationStatus {
    pub fn tray_tooltip(self) -> &'static str {
        match self {
            DictationStatus::Idle => "Kotha (কথা) — Idle",
            DictationStatus::Listening => "Kotha (কথা) — Listening…",
        }
    }
}

pub struct DictationState {
    status: Mutex<DictationStatus>,
}

impl Default for DictationState {
    fn default() -> Self {
        Self {
            status: Mutex::new(DictationStatus::Idle),
        }
    }
}

impl DictationState {
    pub fn get(&self) -> DictationStatus {
        *self.status.lock().expect("dictation state mutex poisoned")
    }

    pub fn toggle(&self) -> DictationStatus {
        let mut guard = self.status.lock().expect("dictation state mutex poisoned");
        *guard = match *guard {
            DictationStatus::Idle => DictationStatus::Listening,
            DictationStatus::Listening => DictationStatus::Idle,
        };
        *guard
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles_between_idle_and_listening() {
        let state = DictationState::default();
        assert_eq!(state.get(), DictationStatus::Idle);
        assert_eq!(state.toggle(), DictationStatus::Listening);
        assert_eq!(state.get(), DictationStatus::Listening);
        assert_eq!(state.toggle(), DictationStatus::Idle);
        assert_eq!(state.get(), DictationStatus::Idle);
    }

    #[test]
    fn tray_tooltip_reflects_status() {
        assert!(DictationStatus::Idle.tray_tooltip().contains("Idle"));
        assert!(DictationStatus::Listening
            .tray_tooltip()
            .contains("Listening"));
    }
}
