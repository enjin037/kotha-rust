export type DictationStatus = "idle" | "listening" | "transcribing";

export type TranscriptionMode = "auto" | "cloud" | "local";

export interface AppSettings {
  mode: TranscriptionMode;
  customVocabulary: string[];
  hotkey: string;
  autoPaste: boolean;
  restoreClipboard: boolean;
}

export interface DictationEventPayload {
  status: DictationStatus;
}

export interface DictationInterimPayload {
  text: string;
}

export interface DictationCompletedPayload {
  text: string;
  backend: string;
  latencyMs: number;
}

export interface DictationErrorPayload {
  message: string;
}
