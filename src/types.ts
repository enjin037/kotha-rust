export type DictationStatus = "idle" | "listening" | "transcribing";

export type TranscriptionMode = "auto" | "cloud" | "local";

export interface AppSettings {
  mode: TranscriptionMode;
  customVocabulary: string[];
  hotkey: string;
  autoPaste: boolean;
  restoreClipboard: boolean;
  localModelId: string;
  workerIdleUnloadSecs: number;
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

export interface ModelCatalogEntry {
  id: string;
  name: string;
  filename: string;
  sizeLabel: string;
  description: string;
  downloadUrl: string | null;
  recommended: boolean;
  installed: boolean;
  fileSizeBytes: number | null;
}

export interface ModelDownloadProgress {
  modelId: string;
  downloadedBytes: number;
  totalBytes: number | null;
  percent: number | null;
}

export interface WorkerStatusInfo {
  running: boolean;
  device: string | null;
  modelPath: string | null;
}
