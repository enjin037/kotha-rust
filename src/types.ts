export type DictationStatus = "idle" | "listening" | "transcribing";

export type TranscriptionMode = "auto" | "cloud" | "local";
export type GpuBackend = "vulkan" | "cuda";
export type EngineKind = "cloud" | "vulkan" | "cuda" | "cpu";

export interface AppSettings {
  mode: TranscriptionMode;
  customVocabulary: string[];
  hotkey: string;
  autoPaste: boolean;
  restoreClipboard: boolean;
  localModelId: string;
  gpuBackend: GpuBackend;
  workerIdleUnloadSecs: number;
}

export interface DictationEventPayload {
  status: DictationStatus;
}

export interface DictationInterimPayload {
  text: string;
}

export interface DictationAudioLevelPayload {
  level: number;
}

export interface DictationCompletedPayload {
  text: string;
  backend: string;
  latencyMs: number;
  engineKind: EngineKind;
  fallbackUsed: boolean;
}

export interface DictationErrorPayload {
  message: string;
}

export type ModelRole = "codeSwitch" | "banglaOnly" | "englishOnly";
export type ModelEngine = "whisper" | "gemma4Audio" | "dualPassWhisperLlama";

export interface ModelCatalogEntry {
  id: string;
  name: string;
  filename: string;
  sizeLabel: string;
  description: string;
  downloadUrl: string;
  role: ModelRole;
  engine: ModelEngine;
  supportsTimestamps: boolean;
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

export interface DiarizationStatus {
  installed: boolean;
  sizeLabel: string;
}

export interface DiarizationDownloadPayload {
  label: string;
  percent: number;
}

export interface MeetingProgressEvent {
  stage: string;
  detail: string;
  percent: number | null;
}

export interface MeetingJobResult {
  outputPath: string;
  polishedPath: string | null;
  markdownPreview: string;
  elapsedSec: number;
  speakerCount: number;
  segmentCount: number;
  mode: string;
}
