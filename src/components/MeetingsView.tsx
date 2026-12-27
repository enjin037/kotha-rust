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
    setProgress({ stage: "starting", detail: "Starting meeting pipeline…", percent: 0 });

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

  return (
    <section className="panel">
      <div className="panel-header">
        <div>
          <h2>3-Hour Meetings</h2>
          <p className="muted">
            Local private Vulkan GPU transcription + native <code>sherpa-onnx</code> speaker
            diarization for long বাংলা + English recordings.
          </p>
        </div>
        <span className={`status-pill ${running ? "transcribing" : "idle"}`}>
          <span className="status-dot" />
          {running ? "Processing…" : "Ready"}
        </span>
      </div>

      {error && <div className="alert alert-error">{error}</div>}

      <div className={`dropzone-placeholder ${isDragging ? "dragging" : ""}`}>
        <div className="dropzone-icon" aria-hidden="true">
          🎙️
        </div>
        <h3>
          {selectedPath ? selectedPath.split(/[\\/]/).pop() : "Drop .m4a / Audio Recording Here"}
        </h3>
        <p className="muted small">
          {selectedPath
            ? selectedPath
            : "Supports iPhone Voice Memos (.m4a), .mp3, .wav, .flac, .ogg, .aac — decoded natively in Rust."}
        </p>
        <div className="hero-actions">
          <button
            type="button"
            className="btn btn-secondary"
            onClick={handleBrowseFile}
            disabled={running}
          >
            Browse Audio File…
          </button>
        </div>
      </div>

      <div className="card">
        <h3>Pipeline Options</h3>

        <div className="mode-list">
          <label className={`mode-option ${!cloud ? "selected" : ""}`}>
            <input
              type="radio"
              name="meetingMode"
              checked={!cloud}
              onChange={() => setCloud(false)}
              disabled={running}
            />
            <div>
              <strong>Local Private (Vulkan GPU — Free)</strong>
              <p className="muted small">
                100% offline using your downloaded Whisper GGML model + native sherpa-onnx speaker
                diarization.
              </p>
            </div>
          </label>

          <label className={`mode-option ${cloud ? "selected" : ""}`}>
            <input
              type="radio"
              name="meetingMode"
              checked={cloud}
              onChange={() => setCloud(true)}
              disabled={running}
            />
            <div>
              <strong>Cloud Meeting Mode (gemini-transcribe-1)</strong>
              <p className="muted small">
                Uploads to Gemini Files API for background transcription and automatically deletes
                the uploaded file immediately on completion or error.
                {!hasApiKey && " (Requires Gemini API key in Settings.)"}
              </p>
            </div>
          </label>
        </div>

        <div className="checkbox-group">
          <label className="checkbox-row">
            <input
              type="checkbox"
              checked={diarize}
              onChange={(e) => setDiarize(e.target.checked)}
              disabled={running}
            />
            <span>Enable Speaker Diarization (SPEAKER_00, SPEAKER_01…)</span>
          </label>

          {!cloud && diarize && diarStatus && !diarStatus.installed && (
            <div className="phase-note inline-row">
              <span>
                <strong>ONNX Diarization Pack Required:</strong> {diarStatus.sizeLabel}
                {diarDownloading &&
                  ` — ${diarDownloading.label} (${diarDownloading.percent}%)`}
              </span>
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

          <label className="checkbox-row">
            <input
              type="checkbox"
              checked={polish}
              onChange={(e) => setPolish(e.target.checked)}
              disabled={running || !hasApiKey}
            />
            <span>
              Polish Markdown transcript with <code>gemini-helium</code> (writes{" "}
              <code>.polished.md</code>, keeps timestamps &amp; speakers verbatim)
              {!hasApiKey && " — add Gemini API key in Settings to enable"}
            </span>
          </label>
        </div>

        <div className="form-actions">
          <button
            type="button"
            className="btn btn-primary"
            onClick={handleStartMeeting}
            disabled={running || !selectedPath}
          >
            {running ? "Transcribing Meeting…" : "Transcribe Meeting"}
          </button>
        </div>
      </div>

      {running && progress && (
        <div className="card">
          <div className="card-header">
            <h3>{progress.detail}</h3>
            {progress.percent !== null && (
              <span className="badge badge-ok">{progress.percent}%</span>
            )}
          </div>
          <div className="progress-bar">
            <div
              className="progress-fill"
              style={{ width: `${progress.percent ?? 15}%` }}
            />
          </div>
        </div>
      )}

      {result && (
        <div className="card">
          <div className="card-header">
            <h3>Transcript Saved</h3>
            <span className="badge badge-ok">
              {result.mode} · {result.elapsedSec}s
              {result.speakerCount > 0 ? ` · ${result.speakerCount} speakers` : ""}
            </span>
          </div>
          <p className="muted small">
            <strong>Markdown:</strong> <code>{result.outputPath}</code>
            {result.polishedPath && (
              <>
                <br />
                <strong>Polished:</strong> <code>{result.polishedPath}</code>
              </>
            )}
          </p>
          <pre className="markdown-preview">{result.markdownPreview}</pre>
        </div>
      )}
    </section>
  );
}
