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
            DictationStatus::Idle => "kotha (কথা) — idle",
            DictationStatus::Listening => "kotha (কথা) — listening… (press ctrl+alt+space to stop)",
            DictationStatus::Transcribing => "kotha (কথা) — transcribing…",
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
    fn tray_tooltip_reflects_status_in_strict_lowercase() {
        for (status, expected) in [
            (DictationStatus::Idle, "idle"),
            (DictationStatus::Listening, "listening"),
            (DictationStatus::Transcribing, "transcribing"),
        ] {
            let tooltip = status.tray_tooltip();
            assert!(tooltip.contains(expected), "tooltip={tooltip}");
            assert!(
                !tooltip.chars().any(|c| c.is_ascii_uppercase()),
                "tray tooltip must be strictly lowercase: {tooltip}"
            );
        }
    }
}
