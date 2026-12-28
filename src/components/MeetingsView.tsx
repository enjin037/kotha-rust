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
import { InfoBar } from "./FluentControls";
import {
  ArrowRightIcon,
  CheckIcon,
  CopyIcon,
  DocumentWaveformIcon,
  FolderOpenIcon,
} from "./Icons";

interface MeetingsViewProps {
  hasApiKey: boolean;
  onGoToSettings: () => void;
}

export function MeetingsView({ hasApiKey, onGoToSettings }: MeetingsViewProps) {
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
    <section className="editorial-section">
      <div className="section-eyebrow">
        <span className="eyebrow-num">02</span>
        <span>3-Hour Meetings</span>
      </div>

      <h2 className="editorial-subhead">
        <span className="ink-strong">Drop a long recording.</span>{" "}
        <span className="ink-muted">
          Native Rust decoding, Vulkan transcription, and speaker-labeled Markdown.
        </span>
      </h2>

      {error && <InfoBar severity="error" message={error} onDismiss={() => setError(null)} />}

      <div className={`wash-dropzone ${isDragging ? "is-dragging" : ""}`}>
        <div className="dropzone-glyph">
          <DocumentWaveformIcon size={22} />
        </div>
        <div className="dropzone-copy">
          <div className="dropzone-title">
            {fileName ?? "Drop .m4a, .mp3, .wav, .flac, or iPhone Voice Memo here"}
          </div>
          <div className="dropzone-sub">
            {selectedPath
              ? selectedPath
              : "Up to 3 hours — processed privately on your Vulkan GPU or via auto-deleted Gemini Files API."}
          </div>
        </div>
        <div className="dropzone-actions">
          <button
            type="button"
            className="tactile-chip"
            onClick={handleBrowseFile}
            disabled={running}
          >
            <FolderOpenIcon size={14} />
            <span>{selectedPath ? "Change File" : "Browse Audio"}</span>
          </button>
          <button
            type="button"
            className="cta-pill cta-pill-primary cta-pill-sm"
            onClick={handleStartMeeting}
            disabled={running || !selectedPath}
          >
            {running ? "Transcribing…" : "Transcribe Meeting"}
          </button>
        </div>
      </div>

      <div className="flow-chip-row" aria-label="Meeting pipeline options">
        <button
          type="button"
          className={`tactile-chip ${!cloud ? "is-active" : ""}`}
          onClick={() => setCloud(false)}
          disabled={running}
        >
          Local Vulkan · Free
        </button>
        <button
          type="button"
          className={`tactile-chip ${cloud ? "is-active" : ""}`}
          onClick={() => setCloud(true)}
          disabled={running}
          title="Uploads via Gemini Files API and deletes immediately after completion or error"
        >
          Cloud · Auto-Delete
        </button>

        <span className="chip-divider" aria-hidden="true" />

        <button
          type="button"
          className={`tactile-chip ${diarize ? "is-active" : ""}`}
          onClick={() => setDiarize((v) => !v)}
          disabled={running}
        >
          Speakers · {diarize ? "On" : "Off"}
        </button>

        <button
          type="button"
          className={`tactile-chip ${polish ? "is-active" : ""}`}
          onClick={() => setPolish((v) => !v)}
          disabled={running || !hasApiKey}
          title={
            hasApiKey
              ? "Writes a cleaned .polished.md via gemini-helium"
              : "Add a Gemini API key in Settings to enable Markdown Polish"
          }
        >
          Gemini Polish · {polish ? "On" : "Off"}
        </button>

        {cloud && !hasApiKey && (
          <button type="button" className="tactile-chip chip-sun" onClick={onGoToSettings}>
            <span>Needs Gemini Key</span>
            <ArrowRightIcon size={12} />
          </button>
        )}

        {!cloud && diarize && diarStatus && !diarStatus.installed && (
          <button
            type="button"
            className="tactile-chip chip-lilac"
            onClick={handleDownloadDiarization}
            disabled={Boolean(diarDownloading) || running}
          >
            {diarDownloading
              ? `${diarDownloading.label} (${diarDownloading.percent}%)`
              : `Download ONNX Pack · ${diarStatus.sizeLabel}`}
          </button>
        )}
      </div>

      {diarDownloading && (
        <div className="hairline-progress">
          <div
            className="hairline-progress-fill"
            style={{ width: `${diarDownloading.percent}%` }}
          />
        </div>
      )}

      {running && progress && (
        <div className="wash-card">
          <div className="wash-card-header">
            <span className="wash-card-title">{progress.detail}</span>
            {progress.percent !== null && (
              <span className="mono-caption">{progress.percent}%</span>
            )}
          </div>
          <div
            className={`hairline-progress ${progress.percent === null ? "is-indeterminate" : ""}`}
          >
            <div
              className="hairline-progress-fill"
              style={progress.percent !== null ? { width: `${progress.percent}%` } : undefined}
            />
          </div>
        </div>
      )}

      {result && (
        <div className="wash-card">
          <div className="wash-card-header">
            <div className="wash-card-meta">
              <span className="wash-card-title">Transcript Saved</span>
              <span className="accent-tag tag-lilac">
                {result.mode} · {result.elapsedSec}s
                {result.speakerCount > 0 ? ` · ${result.speakerCount} speakers` : ""}
              </span>
            </div>
            <button type="button" className="tactile-chip chip-sm" onClick={handleCopyMarkdown}>
              {copied ? <CheckIcon size={13} /> : <CopyIcon size={13} />}
              <span>{copied ? "Copied" : "Copy"}</span>
            </button>
          </div>
          <div className="result-paths mono-caption">
            <div>{result.outputPath}</div>
            {result.polishedPath && <div>{result.polishedPath}</div>}
          </div>
          <pre className="markdown-preview" lang="bn">
            {result.markdownPreview}
          </pre>
        </div>
      )}
    </section>
  );
}
