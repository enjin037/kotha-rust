import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import type {
  AppSettings,
  DiarizationDownloadPayload,
  DiarizationStatus,
  MeetingAudioProbe,
  MeetingJobResult,
  MeetingMomentsResult,
  MeetingProgressEvent,
} from "../types";
import {
  STAGE_QUOTES,
  findMatchingTurnIndex,
  formatDurationSec,
  formatFileSizeLabel,
  parseTranscriptMarkdown,
} from "../utils";
import {
  ArrowRightIcon,
  CheckIcon,
  CopyIcon,
  DocumentWaveformIcon,
  FolderOpenIcon,
  SparklesIcon,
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

const SPEAKER_PALETTE_SIZE = 5;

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

  const [probe, setProbe] = useState<MeetingAudioProbe | null>(null);
  const [probing, setProbing] = useState<boolean>(false);
  const [probeUnavailable, setProbeUnavailable] = useState<boolean>(false);

  const [running, setRunning] = useState<boolean>(false);
  const [progress, setProgress] = useState<MeetingProgressEvent | null>(null);
  const [result, setResult] = useState<MeetingJobResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState<boolean>(false);

  const [moments, setMoments] = useState<MeetingMomentsResult | null>(null);
  const [extractingMoments, setExtractingMoments] = useState<boolean>(false);
  const [activeSpeaker, setActiveSpeaker] = useState<string | null>(null);
  const [highlightedTurnIndex, setHighlightedTurnIndex] = useState<number | null>(null);

  const turnRefs = useRef<Map<number, HTMLDivElement>>(new Map());
  const highlightTimerRef = useRef<number | null>(null);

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
    return () => {
      if (highlightTimerRef.current !== null) {
        window.clearTimeout(highlightTimerRef.current);
      }
    };
  }, []);

  // Pre-transcribe metadata duration & VRAM probe whenever file or pipeline toggles change.
  useEffect(() => {
    if (!selectedPath) {
      setProbe(null);
      setProbing(false);
      setProbeUnavailable(false);
      return;
    }

    let cancelled = false;
    setProbing(true);
    setProbeUnavailable(false);

    invoke<MeetingAudioProbe>("probe_meeting_audio", {
      audioPath: selectedPath,
      cloud,
      diarize,
    })
      .then((res) => {
        if (!cancelled) {
          setProbe(res);
          setProbeUnavailable(false);
        }
      })
      .catch(() => {
        if (!cancelled) {
          setProbe(null);
          setProbeUnavailable(true);
        }
      })
      .finally(() => {
        if (!cancelled) {
          setProbing(false);
        }
      });

    return () => {
      cancelled = true;
    };
  }, [selectedPath, cloud, diarize, settings.localModelId]);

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
          if (event.payload.type === "enter" || event.payload.type === "over") {
            setIsDragging(true);
          } else if (event.payload.type === "drop") {
            setIsDragging(false);
            const first = event.payload.paths[0];
            if (first) {
              setSelectedPath(first);
              setProbe(null);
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

  const parsedTranscript = useMemo(
    () => (result ? parseTranscriptMarkdown(result.markdownPreview) : null),
    [result],
  );

  const speakerColorMap = useMemo(() => {
    const map = new Map<string, number>();
    const speakers = result?.timeline?.speakers ?? [];
    speakers.forEach((share, idx) => {
      map.set(share.speaker.toLowerCase(), idx % SPEAKER_PALETTE_SIZE);
    });
    return map;
  }, [result]);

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
      setProbe(null);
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
    setMoments(null);
    setActiveSpeaker(null);
    setHighlightedTurnIndex(null);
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

  async function handleExtractMoments() {
    if (!result?.markdownPreview) return;
    setExtractingMoments(true);
    setError(null);
    try {
      const extracted = await invoke<MeetingMomentsResult>("extract_meeting_moments", {
        markdown: result.markdownPreview,
      });
      setMoments(extracted);
    } catch (err) {
      setError(String(err).toLowerCase());
    } finally {
      setExtractingMoments(false);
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

  function focusTurnIndex(targetIndex: number) {
    if (!parsedTranscript || targetIndex < 0) return;
    const targetTurn = parsedTranscript.turns[targetIndex];
    if (!targetTurn) return;

    const needsFilterReset =
      activeSpeaker !== null &&
      (targetTurn.speaker?.toLowerCase() ?? null) !== activeSpeaker.toLowerCase();

    if (needsFilterReset) {
      setActiveSpeaker(null);
    }

    const scrollAndPulse = () => {
      const node = turnRefs.current.get(targetIndex);
      if (node) {
        const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
        node.scrollIntoView({
          behavior: reduced ? "auto" : "smooth",
          block: "center",
        });
      }
      setHighlightedTurnIndex(targetIndex);
      if (highlightTimerRef.current !== null) {
        window.clearTimeout(highlightTimerRef.current);
      }
      highlightTimerRef.current = window.setTimeout(() => {
        setHighlightedTurnIndex(null);
      }, 2000);
    };

    if (needsFilterReset) {
      window.requestAnimationFrame(scrollAndPulse);
    } else {
      scrollAndPulse();
    }
  }

  function handleJumpToTimestamp(timestamp: string) {
    if (!parsedTranscript) return;
    const idx = findMatchingTurnIndex(parsedTranscript.turns, timestamp);
    if (idx >= 0) {
      focusTurnIndex(idx);
    }
  }

  function handleJumpToSeconds(seconds: number) {
    handleJumpToTimestamp(formatDurationSec(seconds));
  }

  const fileName = selectedPath ? selectedPath.split(/[\\/]/).pop() : null;
  const visibleTurns = useMemo(() => {
    if (!parsedTranscript) return [];
    if (!activeSpeaker) return parsedTranscript.turns;
    const target = activeSpeaker.toLowerCase();
    return parsedTranscript.turns.filter(
      (turn) => (turn.speaker?.toLowerCase() ?? "speaker") === target,
    );
  }, [parsedTranscript, activeSpeaker]);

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
          {selectedPath && (
            <div className="dropzone-probe-row" aria-live="polite">
              {probe ? (
                <>
                  <span className="mono-chip mono-chip-sm">
                    {probe.durationLabel}
                    {probe.fileSizeBytes > 0 ? ` · ${formatFileSizeLabel(probe.fileSizeBytes)}` : ""}
                  </span>
                  <span
                    className={`accent-tag ${probe.estimatedVramMb > 0 ? "tag-lilac" : "tag-muted"}`}
                  >
                    {probe.vramLabel}
                  </span>
                </>
              ) : probing ? (
                <span className="mono-chip mono-chip-sm">probing audio…</span>
              ) : probeUnavailable ? (
                <span className="mono-chip mono-chip-sm">duration probe unavailable</span>
              ) : null}
            </div>
          )}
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
        <div className="mono-caption">output folder: {settings.meetingOutputDir}</div>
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
            <div className="wash-card-actions">
              <button
                type="button"
                className="tactile-chip chip-sm chip-lilac"
                onClick={handleExtractMoments}
                disabled={extractingMoments}
                title={
                  hasApiKey
                    ? "extract action items, decisions, and timestamped jumps via gemini"
                    : "extract action items, decisions, and timestamped jumps offline"
                }
              >
                <SparklesIcon size={13} />
                <span>
                  {extractingMoments
                    ? "extracting…"
                    : moments
                      ? "refresh moments"
                      : "extract moments"}
                </span>
              </button>
              <button type="button" className="tactile-chip chip-sm" onClick={handleCopyMarkdown}>
                {copied ? <CheckIcon size={13} /> : <CopyIcon size={13} />}
                <span>{copied ? "copied" : "copy"}</span>
              </button>
            </div>
          </div>

          <div className="result-paths mono-caption">
            <div>{result.outputPath}</div>
            {result.polishedPath && <div>{result.polishedPath}</div>}
          </div>

          {result.timeline && result.timeline.speakers.length > 0 && (
            <div className="speaker-timeline-section" aria-label="speaker share timeline">
              <div className="speaker-timeline-head">
                <span className="speaker-timeline-label">speaker share</span>
                <span className="mono-caption">
                  {formatDurationSec(result.timeline.totalDurationSec)}
                </span>
              </div>

              <div className="speaker-timeline-track" role="list">
                {result.timeline.spans.map((span, idx) => {
                  const colorIdx =
                    speakerColorMap.get(span.speaker.toLowerCase()) ??
                    idx % SPEAKER_PALETTE_SIZE;
                  const isDimmed =
                    activeSpeaker !== null &&
                    span.speaker.toLowerCase() !== activeSpeaker.toLowerCase();
                  return (
                    <button
                      key={`${span.speaker}-${span.startSec}-${idx}`}
                      type="button"
                      role="listitem"
                      className={`timeline-span spk-bg-${colorIdx} ${isDimmed ? "is-dimmed" : ""}`}
                      style={{
                        left: `${span.startPercent}%`,
                        width: `${Math.max(span.widthPercent, 0.75)}%`,
                        animationDelay: `${Math.min(idx * 14, 240)}ms`,
                      }}
                      onClick={() => handleJumpToSeconds(span.startSec)}
                      title={`${span.speaker.toLowerCase()} · ${formatDurationSec(span.startSec)}`}
                      aria-label={`jump to ${span.speaker.toLowerCase()} at ${formatDurationSec(span.startSec)}`}
                    />
                  );
                })}
              </div>

              <div className="speaker-filter-row" role="group" aria-label="filter by speaker">
                <button
                  type="button"
                  className={`tactile-chip chip-sm ${activeSpeaker === null ? "is-active" : ""}`}
                  onClick={() => setActiveSpeaker(null)}
                >
                  all · {parsedTranscript?.turns.length ?? 0}
                </button>
                {result.timeline.speakers.map((share, idx) => {
                  const colorIdx = idx % SPEAKER_PALETTE_SIZE;
                  const isSelected =
                    activeSpeaker !== null &&
                    activeSpeaker.toLowerCase() === share.speaker.toLowerCase();
                  return (
                    <button
                      key={share.speaker}
                      type="button"
                      className={`tactile-chip chip-sm ${isSelected ? "is-active" : ""}`}
                      onClick={() =>
                        setActiveSpeaker((prev) =>
                          prev && prev.toLowerCase() === share.speaker.toLowerCase()
                            ? null
                            : share.speaker,
                        )
                      }
                      title={`${share.turnCount} turns · ${formatDurationSec(share.durationSec)}`}
                    >
                      <span className={`spk-dot spk-bg-${colorIdx}`} aria-hidden="true" />
                      <span>
                        {share.speaker.toLowerCase()} · {Math.round(share.sharePercent)}%
                      </span>
                    </button>
                  );
                })}
              </div>
            </div>
          )}

          {moments && (
            <div className="moments-panel" aria-label="meeting moments">
              <div className="moments-panel-head">
                <span className="wash-card-title">meeting moments</span>
                <span className="accent-tag tag-muted">{moments.source.toLowerCase()}</span>
              </div>

              <div className="moments-grid">
                <div className="moments-card">
                  <div className="moments-card-title">action items</div>
                  {moments.actionItems.length > 0 ? (
                    <ul className="moments-list">
                      {moments.actionItems.map((item, idx) => (
                        <li key={`action-${idx}`} className="moments-list-item">
                          <span className="moments-item-text" lang="bn">
                            {item.text}
                          </span>
                          {(item.timestamp || item.speaker) && (
                            <span className="moments-item-meta">
                              {item.timestamp && (
                                <button
                                  type="button"
                                  className="moment-ts-pill"
                                  onClick={() => handleJumpToTimestamp(item.timestamp!)}
                                  title={`jump to ${item.timestamp}`}
                                >
                                  {item.timestamp}
                                </button>
                              )}
                              {item.speaker && (
                                <span className="mono-caption">{item.speaker.toLowerCase()}</span>
                              )}
                            </span>
                          )}
                        </li>
                      ))}
                    </ul>
                  ) : (
                    <div className="mono-caption">none detected</div>
                  )}
                </div>

                <div className="moments-card">
                  <div className="moments-card-title">decisions</div>
                  {moments.decisions.length > 0 ? (
                    <ul className="moments-list">
                      {moments.decisions.map((item, idx) => (
                        <li key={`decision-${idx}`} className="moments-list-item">
                          <span className="moments-item-text" lang="bn">
                            {item.text}
                          </span>
                          {(item.timestamp || item.speaker) && (
                            <span className="moments-item-meta">
                              {item.timestamp && (
                                <button
                                  type="button"
                                  className="moment-ts-pill"
                                  onClick={() => handleJumpToTimestamp(item.timestamp!)}
                                  title={`jump to ${item.timestamp}`}
                                >
                                  {item.timestamp}
                                </button>
                              )}
                              {item.speaker && (
                                <span className="mono-caption">{item.speaker.toLowerCase()}</span>
                              )}
                            </span>
                          )}
                        </li>
                      ))}
                    </ul>
                  ) : (
                    <div className="mono-caption">none detected</div>
                  )}
                </div>
              </div>

              {moments.jumps.length > 0 && (
                <div className="moments-card">
                  <div className="moments-card-title">timestamped jumps</div>
                  <div className="moments-jumps-list">
                    {moments.jumps.map((jump, idx) => (
                      <button
                        key={`jump-${jump.timestamp}-${idx}`}
                        type="button"
                        className="moment-jump-row"
                        onClick={() => handleJumpToTimestamp(jump.timestamp)}
                        title={`jump to ${jump.timestamp}`}
                      >
                        <span className="moment-ts-pill">{jump.timestamp}</span>
                        {jump.speaker && (
                          <span className="moment-jump-speaker">
                            {jump.speaker.toLowerCase()}
                          </span>
                        )}
                        <span className="moment-jump-summary" lang="bn">
                          {jump.summary}
                        </span>
                      </button>
                    ))}
                  </div>
                </div>
              )}
            </div>
          )}

          {parsedTranscript && parsedTranscript.turns.length > 0 ? (
            <div className="transcript-turns" lang="bn">
              {visibleTurns.length > 0 ? (
                visibleTurns.map((turn) => {
                  const colorIdx = turn.speaker
                    ? speakerColorMap.get(turn.speaker.toLowerCase()) ?? 0
                    : 0;
                  const isHighlighted = highlightedTurnIndex === turn.index;
                  return (
                    <div
                      key={turn.index}
                      ref={(el) => {
                        if (el) {
                          turnRefs.current.set(turn.index, el);
                        } else {
                          turnRefs.current.delete(turn.index);
                        }
                      }}
                      className={`transcript-turn ${isHighlighted ? "is-highlighted" : ""}`}
                    >
                      {(turn.timestamp || turn.speaker) && (
                        <div className="transcript-turn-meta">
                          {turn.timestamp && (
                            <button
                              type="button"
                              className="moment-ts-pill"
                              onClick={() => focusTurnIndex(turn.index)}
                              title={`jump to ${turn.timestamp}`}
                            >
                              {turn.timestamp}
                            </button>
                          )}
                          {turn.speaker && (
                            <span className="transcript-turn-speaker">
                              <span
                                className={`spk-dot spk-bg-${colorIdx}`}
                                aria-hidden="true"
                              />
                              <span>{turn.speaker.toLowerCase()}</span>
                            </span>
                          )}
                        </div>
                      )}
                      <p className="transcript-turn-text">{turn.text}</p>
                    </div>
                  );
                })
              ) : (
                <div className="mono-caption">no turns for this speaker</div>
              )}
            </div>
          ) : (
            <pre className="markdown-preview" lang="bn">
              {result.markdownPreview}
            </pre>
          )}
        </div>
      )}
    </section>
  );
}
