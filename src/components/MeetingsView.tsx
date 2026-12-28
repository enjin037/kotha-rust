import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import type {
  AppSettings,
  DiarizationDownloadPayload,
  DiarizationStatus,
  MeetingJobResult,
  MeetingProgressEvent,
} from "../types";
import { STAGE_QUOTES } from "../utils";
import {
  ArrowRightIcon,
  CheckIcon,
  CopyIcon,
  DocumentWaveformIcon,
  FolderOpenIcon,
} from "./Icons";
import { InfoBar } from "./InfoBar";

interface MeetingsViewProps {
  settings: AppSettings;
  hasApiKey: boolean;
  diarStatus: DiarizationStatus | null;
  diarDownloading: DiarizationDownloadPayload | null;
  onDownloadDiarization: () => Promise<void>;
  onGoToSettings: () => void;
}

export function MeetingsView({
  settings,
  hasApiKey,
  diarStatus,
  diarDownloading,
  onDownloadDiarization,
  onGoToSettings,
}: MeetingsViewProps) {
  const [selectedPath, setSelectedPath] = useState<string | null>(null);
  const [isDragging, setIsDragging] = useState<boolean>(false);
  const [cloud, setCloud] = useState<boolean>(settings.meetingCloud);
  const [diarize, setDiarize] = useState<boolean>(settings.meetingDiarize);
  const [polish, setPolish] = useState<boolean>(settings.meetingPolish);

  const [running, setRunning] = useState<boolean>(false);
  const [progress, setProgress] = useState<MeetingProgressEvent | null>(null);
  const [result, setResult] = useState<MeetingJobResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState<boolean>(false);

  useEffect(() => {
    setCloud(settings.meetingCloud);
  }, [settings.meetingCloud]);

  useEffect(() => {
    setDiarize(settings.meetingDiarize);
  }, [settings.meetingDiarize]);

  useEffect(() => {
    setPolish(settings.meetingPolish);
  }, [settings.meetingPolish]);

  useEffect(() => {
    const unlisteners: Array<() => void> = [];

    async function setup() {
      unlisteners.push(
        await listen<MeetingProgressEvent>("meeting-progress", (event) => {
          setProgress(event.payload);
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
      title: "select meeting audio file",
      filters: [
        {
          name: "audio files",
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
    try {
      await onDownloadDiarization();
    } catch (err) {
      setError(String(err).toLowerCase());
    }
  }

  async function handleStartMeeting() {
    if (!selectedPath) {
      setError("drop or browse an audio file (.m4a, .mp3, .wav, etc.) first.");
      return;
    }
    setRunning(true);
    setError(null);
    setResult(null);
    setProgress({ stage: "starting", detail: "starting meeting pipeline…", percent: null });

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
      setError(String(err).toLowerCase());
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
      <h2 className="editorial-subhead">
        <span className="ink-strong">{STAGE_QUOTES.meetings.lead}</span>{" "}
        <span className="ink-muted">{STAGE_QUOTES.meetings.rest}</span>
      </h2>

      {error && <InfoBar severity="error" message={error} onDismiss={() => setError(null)} />}

      <div className={`wash-dropzone ${isDragging ? "is-dragging" : ""}`}>
        <div className="dropzone-glyph">
          <DocumentWaveformIcon size={22} />
        </div>
        <div className="dropzone-copy">
          <div className="dropzone-title">
            {fileName ?? "drop .m4a, .mp3, .wav, .flac, or iphone voice memo here"}
          </div>
          <div className="dropzone-sub">
            {selectedPath
              ? selectedPath
              : "up to 3 hours — processed privately on your vulkan gpu or via auto-deleted gemini files api."}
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
            <span>{selectedPath ? "change file" : "browse audio"}</span>
          </button>
          <button
            type="button"
            className="cta-pill cta-pill-primary cta-pill-sm"
            onClick={handleStartMeeting}
            disabled={running || !selectedPath}
          >
            {running ? "transcribing…" : "transcribe meeting"}
          </button>
        </div>
      </div>

      <div className="flow-chip-row" aria-label="meeting pipeline options">
        <button
          type="button"
          className={`tactile-chip ${!cloud ? "is-active" : ""}`}
          onClick={() => setCloud(false)}
          disabled={running}
        >
          local vulkan · free
        </button>
        <button
          type="button"
          className={`tactile-chip ${cloud ? "is-active" : ""}`}
          onClick={() => setCloud(true)}
          disabled={running}
          title="uploads via gemini files api and deletes immediately after completion or error"
        >
          cloud · auto-delete
        </button>

        <span className="chip-divider" aria-hidden="true" />

        <button
          type="button"
          className={`tactile-chip ${diarize ? "is-active" : ""}`}
          onClick={() => setDiarize((v) => !v)}
          disabled={running}
        >
          speakers · {diarize ? "on" : "off"}
        </button>

        <button
          type="button"
          className={`tactile-chip ${polish ? "is-active" : ""}`}
          onClick={() => setPolish((v) => !v)}
          disabled={running || !hasApiKey}
          title={
            hasApiKey
              ? "writes a cleaned .polished.md via gemini-helium"
              : "add a gemini api key in settings to enable markdown polish"
          }
        >
          gemini polish · {polish ? "on" : "off"}
        </button>

        {cloud && !hasApiKey && (
          <button type="button" className="tactile-chip chip-sun" onClick={onGoToSettings}>
            <span>needs gemini key</span>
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
              ? `${diarDownloading.label.toLowerCase()} (${diarDownloading.percent}%)`
              : `download onnx pack · ${diarStatus.sizeLabel.toLowerCase()}`}
          </button>
        )}
      </div>

      {diarDownloading && (
        <div className="hairline-progress">
          <div
            className="hairline-progress-fill"
            style={{ transform: `scaleX(${diarDownloading.percent / 100})` }}
          />
        </div>
      )}

      {settings.meetingOutputDir && (
        <div className="mono-caption">
          output folder: {settings.meetingOutputDir}
        </div>
      )}

      {running && progress && (
        <div className="wash-card">
          <div className="wash-card-header">
            <span className="wash-card-title">{progress.detail.toLowerCase()}</span>
            {progress.percent !== null && (
              <span className="mono-caption">{progress.percent}%</span>
            )}
          </div>
          <div
            className={`hairline-progress ${progress.percent === null ? "is-indeterminate" : ""}`}
          >
            <div
              className="hairline-progress-fill"
              style={
                progress.percent !== null
                  ? { transform: `scaleX(${progress.percent / 100})` }
                  : undefined
              }
            />
          </div>
        </div>
      )}

      {result && (
        <div className="wash-card">
          <div className="wash-card-header">
            <div className="wash-card-meta">
              <span className="wash-card-title">transcript saved</span>
              <span className="accent-tag tag-lilac">
                {result.mode.toLowerCase()} · {result.elapsedSec}s
                {result.speakerCount > 0 ? ` · ${result.speakerCount} speakers` : ""}
              </span>
            </div>
            <button type="button" className="tactile-chip chip-sm" onClick={handleCopyMarkdown}>
              {copied ? <CheckIcon size={13} /> : <CopyIcon size={13} />}
              <span>{copied ? "copied" : "copy"}</span>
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
