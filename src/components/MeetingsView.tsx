import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import type {
  DiarizationDownloadPayload,
  DiarizationStatus,
  MeetingJobResult,
  MeetingProgressEvent,
} from "../types";
import { InfoBar, SettingsCard, ToggleSwitch } from "./FluentControls";
import {
  CheckIcon,
  CloudIcon,
  CopyIcon,
  DocumentWaveformIcon,
  FolderOpenIcon,
  PeopleIcon,
  SparkleIcon,
} from "./Icons";

interface MeetingsViewProps {
  hasApiKey: boolean;
}

export function MeetingsView({ hasApiKey }: MeetingsViewProps) {
  const [selectedPath, setSelectedPath] = useState<string | null>(null);
  const [isDragging, setIsDragging] = useState<boolean>(false);
  const [cloud, setCloud] = useState<boolean>(false);
  const [diarize, setDiarize] = useState<boolean>(true);
  const [polish, setPolish] = useState<boolean>(false);

  const [diarStatus, setDiarStatus] = useState<DiarizationStatus | null>(null);
  const [diarDownloading, setDiarDownloading] = useState<DiarizationDownloadPayload | null>(null);

  const [running, setRunning] = useState<boolean>(false);
  const [progress, setProgress] = useState<MeetingProgressEvent | null>(null);
  const [result, setResult] = useState<MeetingJobResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState<boolean>(false);

  useEffect(() => {
    const unlisteners: Array<() => void> = [];

    async function setup() {
      const status = await invoke<DiarizationStatus>("get_diarization_status").catch(() => null);
      if (status) setDiarStatus(status);

      unlisteners.push(
        await listen<MeetingProgressEvent>("meeting-progress", (event) => {
          setProgress(event.payload);
        }),
        await listen<DiarizationDownloadPayload>("diarization-download-progress", (event) => {
          setDiarDownloading(event.payload);
        }),
      );

      const webview = getCurrentWebview();
      unlisteners.push(
        await webview.onDragDropEvent((event) => {
          if (event.payload.type === "over") {
            setIsDragging(true);
          } else if (event.payload.type === "drop") {
            setIsDragging(false);
            const first = event.payload.paths[0];
            if (first) {
              setSelectedPath(first);
              setError(null);
            }
          } else {
            setIsDragging(false);
          }
        }),
      );
    }

    setup();
    return () => {
      for (const unlisten of unlisteners) {
        unlisten();
      }
    };
  }, []);

  async function handleBrowseFile() {
    setError(null);
    const picked = await open({
      multiple: false,
      title: "Select Meeting Audio File",
      filters: [
        {
          name: "Audio Files",
          extensions: ["m4a", "mp3", "wav", "flac", "ogg", "aac", "mp4", "webm", "mkv", "wma"],
        },
      ],
    });
    if (typeof picked === "string") {
      setSelectedPath(picked);
    }
  }

  async function handleDownloadDiarization() {
    setError(null);
    setDiarDownloading({ label: "Starting download…", percent: 0 });
    try {
      const updated = await invoke<DiarizationStatus>("download_diarization_models");
      setDiarStatus(updated);
    } catch (err) {
      setError(String(err));
    } finally {
      setDiarDownloading(null);
    }
  }

  async function handleStartMeeting() {
    if (!selectedPath) {
      setError("Drop or browse an audio file (.m4a, .mp3, .wav, etc.) first.");
      return;
    }
    setRunning(true);
    setError(null);
    setResult(null);
    setProgress({ stage: "starting", detail: "Starting meeting pipeline…", percent: null });

    try {
      const res = await invoke<MeetingJobResult>("transcribe_meeting", {
        request: {
          audioPath: selectedPath,
          cloud,
          diarize,
          polish,
        },
      });
      setResult(res);
    } catch (err) {
      setError(String(err));
    } finally {
      setRunning(false);
    }
  }

  async function handleCopyMarkdown() {
    if (!result?.markdownPreview) return;
    try {
      await navigator.clipboard.writeText(result.markdownPreview);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      // Clipboard API may be unavailable
    }
  }

  const fileName = selectedPath ? selectedPath.split(/[\\/]/).pop() : null;

  return (
    <section className="page">
      <header className="page-header">
        <div>
          <h2>Meetings</h2>
          <p className="page-subtitle">
            Private Vulkan GPU transcription and native <code>sherpa-onnx</code> speaker
            diarization for long বাংলা + English recordings.
          </p>
        </div>
        <span className={`status-badge ${running ? "transcribing" : "idle"}`}>
          <span className={`status-dot ${running ? "transcribing" : "idle"}`} />
          {running ? "Processing…" : "Ready"}
        </span>
      </header>

      {error && <InfoBar severity="error" message={error} onDismiss={() => setError(null)} />}

      <div className={`dropzone ${isDragging ? "is-dragging" : ""}`}>
        <div className="dropzone-glyph">
          <DocumentWaveformIcon size={24} />
        </div>
        <h3>{fileName ?? "Drop .m4a or audio recording here"}</h3>
        <p className="muted small">
          {selectedPath
            ? selectedPath
            : "Supports iPhone Voice Memos (.m4a), .mp3, .wav, .flac, .ogg, and .aac — decoded natively in Rust."}
        </p>
        <div className="dropzone-actions">
          <button
            type="button"
            className="btn btn-secondary btn-with-icon"
            onClick={handleBrowseFile}
            disabled={running}
          >
            <FolderOpenIcon size={15} />
            <span>{selectedPath ? "Choose Different File…" : "Browse Audio File…"}</span>
          </button>
          {selectedPath && (
            <button
              type="button"
              className="btn btn-primary"
              onClick={handleStartMeeting}
              disabled={running}
            >
              {running ? "Transcribing…" : "Transcribe Meeting"}
            </button>
          )}
        </div>
      </div>

      <div className="section-group">
        <div className="section-label">Pipeline Options</div>
        <div className="settings-stack">
          <SettingsCard
            icon={<CloudIcon size={18} />}
            title="Transcription Engine"
            description={
              cloud
                ? "Uploads via Gemini Files API and deletes the remote file immediately on completion or error."
                : "100% offline using your local Whisper GGML model on Vulkan GPU."
            }
            action={
              <div className="segmented" role="radiogroup" aria-label="Meeting transcription mode">
                <button
                  type="button"
                  role="radio"
                  aria-checked={!cloud}
                  className={`segmented-btn ${!cloud ? "active" : ""}`}
                  onClick={() => setCloud(false)}
                  disabled={running}
                >
                  Local Private
                </button>
                <button
                  type="button"
                  role="radio"
                  aria-checked={cloud}
                  className={`segmented-btn ${cloud ? "active" : ""}`}
                  onClick={() => setCloud(true)}
                  disabled={running}
                >
                  Cloud
                </button>
              </div>
            }
          >
            {cloud && !hasApiKey && (
              <InfoBar
                severity="info"
                message="Cloud Meeting Mode requires a Gemini API key saved in Settings."
              />
            )}
          </SettingsCard>

          <SettingsCard
            icon={<PeopleIcon size={18} />}
            title="Speaker Diarization"
            description="Label turns as SPEAKER_00, SPEAKER_01… using native sherpa-onnx models."
            action={
              <ToggleSwitch
                checked={diarize}
                onChange={setDiarize}
                disabled={running}
                label="Enable Speaker Diarization"
              />
            }
          >
            {!cloud && diarize && diarStatus && !diarStatus.installed && (
              <div className="inline-pack-banner">
                <div className="inline-pack-copy">
                  <strong>ONNX Diarization Pack Required</strong>
                  <span className="muted small">
                    {diarDownloading
                      ? `${diarDownloading.label} (${diarDownloading.percent}%)`
                      : diarStatus.sizeLabel}
                  </span>
                </div>
                <button
                  type="button"
                  className="btn btn-primary btn-sm"
                  onClick={handleDownloadDiarization}
                  disabled={Boolean(diarDownloading) || running}
                >
                  {diarDownloading ? "Downloading…" : "Download (~45 MB)"}
                </button>
              </div>
            )}
            {diarDownloading && (
              <div className="fluent-progress-track">
                <div
                  className="fluent-progress-fill"
                  style={{ width: `${diarDownloading.percent}%` }}
                />
              </div>
            )}
          </SettingsCard>

          <SettingsCard
            icon={<SparkleIcon size={18} />}
            title="Gemini Markdown Polish"
            description={
              hasApiKey
                ? "Writes a cleaned .polished.md copy via gemini-helium while keeping timestamps & speakers verbatim."
                : "Add a Gemini API key in Settings to enable transcript polishing."
            }
            action={
              <ToggleSwitch
                checked={polish}
                onChange={setPolish}
                disabled={running || !hasApiKey}
                label="Enable Gemini Markdown Polish"
              />
            }
          />
        </div>
      </div>

      {!selectedPath && (
        <div className="action-bar">
          <button type="button" className="btn btn-primary" onClick={handleStartMeeting} disabled>
            Transcribe Meeting
          </button>
        </div>
      )}

      {running && progress && (
        <div className="surface-card">
          <div className="surface-card-header">
            <span className="progress-title">{progress.detail}</span>
            {progress.percent !== null && (
              <span className="pill-meta">{progress.percent}%</span>
            )}
          </div>
          <div
            className={`fluent-progress-track ${
              progress.percent === null ? "indeterminate" : ""
            }`}
          >
            <div
              className="fluent-progress-fill"
              style={progress.percent !== null ? { width: `${progress.percent}%` } : undefined}
            />
          </div>
        </div>
      )}

      {result && (
        <div className="surface-card">
          <div className="surface-card-header">
            <div className="surface-card-heading">
              <h3>Transcript Saved</h3>
              <span className="pill-status pill-status-ok">
                {result.mode} · {result.elapsedSec}s
                {result.speakerCount > 0 ? ` · ${result.speakerCount} speakers` : ""}
              </span>
            </div>
            <button
              type="button"
              className="btn btn-secondary btn-sm btn-with-icon"
              onClick={handleCopyMarkdown}
            >
              {copied ? <CheckIcon size={14} /> : <CopyIcon size={14} />}
              <span>{copied ? "Copied" : "Copy"}</span>
            </button>
          </div>
          <div className="result-paths muted small">
            <div>
              <strong>Markdown:</strong> <code>{result.outputPath}</code>
            </div>
            {result.polishedPath && (
              <div>
                <strong>Polished:</strong> <code>{result.polishedPath}</code>
              </div>
            )}
          </div>
          <pre className="markdown-preview" lang="bn">
            {result.markdownPreview}
          </pre>
        </div>
      )}
    </section>
  );
}
