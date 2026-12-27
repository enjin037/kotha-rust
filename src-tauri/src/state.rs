use serde::{Deserialize, Serialize};
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DictationStatus {
    Idle,
    Listening,
    Transcribing,
}

impl DictationStatus {
    pub fn tray_tooltip(self) -> &'static str {
        match self {
            DictationStatus::Idle => "Kotha (কথা) — Idle",
            DictationStatus::Listening => "Kotha (কথা) — Listening… (press Ctrl+Alt+Space to stop)",
            DictationStatus::Transcribing => "Kotha (কথা) — Transcribing…",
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

    pub fn set(&self, next: DictationStatus) -> DictationStatus {
        let mut guard = self.status.lock().expect("dictation state mutex poisoned");
        *guard = next;
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transitions_across_idle_listening_and_transcribing() {
        let state = DictationState::default();
        assert_eq!(state.get(), DictationStatus::Idle);
        assert_eq!(state.set(DictationStatus::Listening), DictationStatus::Listening);
        assert_eq!(state.set(DictationStatus::Transcribing), DictationStatus::Transcribing);
        assert_eq!(state.set(DictationStatus::Idle), DictationStatus::Idle);
    }

    #[test]
    fn tray_tooltip_reflects_status() {
        assert!(DictationStatus::Idle.tray_tooltip().contains("Idle"));
        assert!(DictationStatus::Listening
            .tray_tooltip()
            .contains("Listening"));
        assert!(DictationStatus::Transcribing
            .tray_tooltip()
            .contains("Transcribing"));
    }
}
