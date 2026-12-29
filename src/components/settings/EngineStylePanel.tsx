import { useEffect, useState } from "react";
import { useKothaBridge, useKothaSnapshot } from "../../bridgeContext";
import type { OutputStyle, TranscriptionMode } from "../../types";
import type { SettingsPanelProps } from "./shared";

const ENGINE_OPTIONS: Array<{ value: TranscriptionMode; label: string; hint: string }> = [
  { value: "auto", label: "auto", hint: "gemini live → unary → local gpu" },
  { value: "cloud", label: "cloud", hint: "gemini-transcribe-live-1 · 0 mb vram" },
  { value: "local", label: "local gpu", hint: "offline whisper-rs · vulkan / cuda" },
];

const OUTPUT_STYLE_OPTIONS: Array<{ value: OutputStyle; label: string; hint: string }> = [
  {
    value: "mixedScript",
    label: "mixed script",
    hint: "বাংলা words in bangla script with english words in latin script",
  },
  {
    value: "cleanBangla",
    label: "clean bangla",
    hint: "pure native বাংলা script output",
  },
  {
    value: "romanized",
    label: "romanized",
    hint: "phonetic latin-script bengali alongside english words",
  },
];

export function EngineStylePanel({
  saving,
  setSaving,
  setFeedback,
  setError,
  patchSettings,
}: SettingsPanelProps) {
  const bridge = useKothaBridge();
  const { settings, hasApiKey } = useKothaSnapshot();
  const [editingKey, setEditingKey] = useState<boolean>(false);
  const [apiKeyInput, setApiKeyInput] = useState<string>("");

  useEffect(() => {
    if (hasApiKey) {
      setEditingKey(false);
    }
  }, [hasApiKey]);

  async function handleSaveKey(event: React.FormEvent) {
    event.preventDefault();
    if (!apiKeyInput.trim()) {
      setError("paste a gemini api key before saving.");
      return;
    }
    setSaving(true);
    setError(null);
    setFeedback(null);
    try {
      await bridge.saveApiKey(apiKeyInput.trim());
      setApiKeyInput("");
      setEditingKey(false);
      setFeedback("gemini api key saved in windows credential manager.");
    } catch (err) {
      setError(String(err).toLowerCase());
    } finally {
      setSaving(false);
    }
  }

  async function handleClearKey() {
    setSaving(true);
    setError(null);
    setFeedback(null);
    try {
      await bridge.clearApiKey();
      setEditingKey(true);
      setFeedback("gemini api key removed from windows credential manager.");
    } catch (err) {
      setError(String(err).toLowerCase());
    } finally {
      setSaving(false);
    }
  }

  return (
    <>
      <div className="editorial-row">
        <div className="editorial-row-main">
          <div>
            <div className="editorial-row-title">transcription engine</div>
            <div className="editorial-row-desc">
              choose live cloud streaming (0 mb vram), offline local gpu, or automatic fallback.
            </div>
          </div>
          <div className="editorial-row-actions">
            {ENGINE_OPTIONS.map((opt) => (
              <button
                key={opt.value}
                type="button"
                className={`tactile-chip chip-sm ${settings.mode === opt.value ? "is-active" : ""}`}
                onClick={() => patchSettings({ mode: opt.value })}
                disabled={saving}
                title={opt.hint}
              >
                {opt.label}
              </button>
            ))}
          </div>
        </div>
      </div>

      <div className="editorial-row">
        <div className="editorial-row-main">
          <div>
            <div className="editorial-row-title">output style</div>
            <div className="editorial-row-desc">
              choose script formatting for live dictation — synced live with the system tray menu.
            </div>
          </div>
          <div className="editorial-row-actions" role="radiogroup" aria-label="output style">
            {OUTPUT_STYLE_OPTIONS.map((opt) => {
              const isActive = settings.outputStyle === opt.value;
              return (
                <button
                  key={opt.value}
                  type="button"
                  role="radio"
                  aria-checked={isActive}
                  className={`tactile-chip chip-sm ${isActive ? "is-active" : ""}`}
                  onClick={() => patchSettings({ outputStyle: opt.value })}
                  disabled={saving}
                  title={opt.hint}
                >
                  {opt.label}
                </button>
              );
            })}
          </div>
        </div>
      </div>

      <div className="editorial-row">
        <div className="editorial-row-main">
          <div>
            <div className="editorial-row-title">context &amp; power</div>
            <div className="editorial-row-desc">
              cursor mode adapts tone for chat, documents, and filler-stripped email; battery saver
              favors cloud or lighter local models when unplugged.
            </div>
          </div>
          <div className="editorial-row-actions">
            <button
              type="button"
              className={`tactile-chip chip-sm ${settings.cursorModeEnabled ? "is-active" : ""}`}
              onClick={() => patchSettings({ cursorModeEnabled: !settings.cursorModeEnabled })}
              disabled={saving}
              title="detects active windows app at dictation start to tailor chat, document, or email output"
            >
              cursor mode · {settings.cursorModeEnabled ? "on" : "off"}
            </button>
            <button
              type="button"
              className={`tactile-chip chip-sm ${settings.batterySaver ? "is-active" : ""}`}
              onClick={() => patchSettings({ batterySaver: !settings.batterySaver })}
              disabled={saving}
              title="on laptop battery, prefers cloud or lighter local whisper profiles without changing saved settings"
            >
              battery saver · {settings.batterySaver ? "on" : "off"}
            </button>
            <button
              type="button"
              className={`tactile-chip chip-sm ${settings.englishSpellFix ? "is-active" : ""}`}
              onClick={() => patchSettings({ englishSpellFix: !settings.englishSpellFix })}
              disabled={saving}
              title="latin-only spell corrector for local whisper dictation (never modifies বাংলা words)"
            >
              english spell fix · {settings.englishSpellFix ? "on" : "off"}
            </button>
          </div>
        </div>
      </div>

      <div className="editorial-row">
        <div className="editorial-row-main">
          <div>
            <div className="editorial-row-title">gemini api key</div>
            <div className="editorial-row-desc">
              stored under <code>com.enjin037.kotha</code> in windows credential manager — never
              written to disk.
            </div>
          </div>
          <div className="editorial-row-actions">
            <span className={`accent-tag ${hasApiKey ? "tag-lilac" : "tag-muted"}`}>
              {hasApiKey ? "stored securely" : "not set"}
            </span>
            <button
              type="button"
              className="tactile-chip chip-sm"
              onClick={() => setEditingKey((v) => !v)}
            >
              {editingKey ? "close" : hasApiKey ? "replace key" : "add key"}
            </button>
            {hasApiKey && (
              <button
                type="button"
                className="tactile-chip chip-sm"
                onClick={handleClearKey}
                disabled={saving}
              >
                clear
              </button>
            )}
          </div>
        </div>

        {editingKey && (
          <form className="inline-disclosure" onSubmit={handleSaveKey}>
            <input
              type="password"
              className="editorial-input"
              value={apiKeyInput}
              onChange={(e) => setApiKeyInput(e.target.value)}
              placeholder="paste your gemini api key…"
              autoComplete="off"
            />
            <button
              type="submit"
              className="cta-pill cta-pill-primary cta-pill-sm"
              disabled={saving}
            >
              save key
            </button>
          </form>
        )}
      </div>
    </>
  );
}
