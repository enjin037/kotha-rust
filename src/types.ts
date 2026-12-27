export type DictationStatus = "idle" | "listening";

export type TranscriptionMode = "auto" | "cloud" | "local";

export interface AppSettings {
  mode: TranscriptionMode;
  customVocabulary: string[];
  hotkey: string;
}

export interface DictationEventPayload {
  status: DictationStatus;
}
