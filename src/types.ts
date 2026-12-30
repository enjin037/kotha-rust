export type DictationStatus = "idle" | "listening" | "transcribing";

export type TranscriptionMode = "auto" | "cloud" | "local";
export type GpuBackend = "vulkan" | "cuda";
export type EngineKind = "cloud" | "vulkan" | "cuda" | "cpu";
export type OutputStyle = "mixedScript" | "cleanBangla" | "romanized";
export type TriggerMode = "toggle" | "holdToTalk";

export interface AppSettings {
  mode: TranscriptionMode;
  customVocabulary: string[];
  hotkey: string;
  triggerMode: TriggerMode;
  autoStopOnPause: boolean;
  autoPaste: boolean;
  restoreClipboard: boolean;
  localModelId: string;
  gpuBackend: GpuBackend;
  workerIdleUnloadSecs: number;
  outputStyle: OutputStyle;
  cursorModeEnabled: boolean;
  activeVocabPacks: string[];
  batterySaver: boolean;
  englishSpellFix: boolean;
  phoneticKeyboardEnabled: boolean;
  phoneticHotkey: string;
  phoneticPauseInCode: boolean;
  phoneticBanglaDigits: boolean;
  bodyFontPreset: string;
  customBodyFont: string | null;
  inputDeviceName: string | null;
  launchOnLogin: boolean;
  meetingCloud: boolean;
  meetingDiarize: boolean;
  meetingPolish: boolean;
  meetingOutputDir: string | null;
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
export type ModelEngine = "whisper" | "gemma4Audio" | "tinyAsr";
export type CustomModelSource = "localPath" | "urlDownload";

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
  isCustom?: boolean;
  customSource?: CustomModelSource | null;
}

export interface CustomLocalImportRequest {
  name: string;
  filePath: string;
  mmprojPath?: string | null;
  role: ModelRole;
  supportsTimestamps?: boolean | null;
}

export interface CustomUrlImportRequest {
  name: string;
  url: string;
  mmprojUrl?: string | null;
  role: ModelRole;
  supportsTimestamps?: boolean | null;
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

export interface MeetingAudioProbe {
  durationSec: number;
  durationLabel: string;
  fileSizeBytes: number;
  estimatedVramMb: number;
  vramLabel: string;
}

export interface SpeakerShare {
  speaker: string;
  durationSec: number;
  sharePercent: number;
  turnCount: number;
}

export interface SpeakerTimelineSpan {
  speaker: string;
  startSec: number;
  endSec: number;
  startPercent: number;
  widthPercent: number;
}

export interface MeetingSpeakerTimeline {
  totalDurationSec: number;
  speakers: SpeakerShare[];
  spans: SpeakerTimelineSpan[];
}

export interface MeetingMomentItem {
  text: string;
  timestamp: string | null;
  speaker: string | null;
}

export interface MeetingJumpItem {
  timestamp: string;
  speaker: string | null;
  summary: string;
}

export interface MeetingMomentsResult {
  actionItems: MeetingMomentItem[];
  decisions: MeetingMomentItem[];
  jumps: MeetingJumpItem[];
  source: string;
}

export interface VocabPackInfo {
  id: string;
  label: string;
  count: number;
  hint: string;
}

export interface TranscriptTurn {
  index: number;
  timestamp: string | null;
  seconds: number | null;
  speaker: string | null;
  text: string;
}

export interface MeetingJobResult {
  outputPath: string;
  polishedPath: string | null;
  markdownPreview: string;
  elapsedSec: number;
  speakerCount: number;
  segmentCount: number;
  mode: string;
  timeline: MeetingSpeakerTimeline;
  turns: TranscriptTurn[];
}

export interface UpdateCheckResult {
  currentVersion: string;
  latestVersion: string;
  updateAvailable: boolean;
  releaseUrl: string;
  releaseNotes: string;
  assetName: string | null;
  downloadUrl: string | null;
  assetSizeBytes: number | null;
}

export interface UpdateDownloadProgress {
  filename: string;
  downloadedBytes: number;
  totalBytes: number | null;
  percent: number | null;
}
