import { useState } from "react";
import type { AppSettings, TranscriptionMode } from "../types";

interface SettingsViewProps {
  settings: AppSettings;
  hasApiKey: boolean;
  onSaveSettings: (next: AppSettings) => Promise<void>;
  onSaveApiKey: (apiKey: string) => Promise<void>;
  onClearApiKey: () => Promise<void>;
}

const MODE_OPTIONS: Array<{
  value: TranscriptionMode;
  title: string;
  description: string;
}> = [
  {
    value: "auto",
    title: "Auto (Recommended)",
    description: "Stream via Gemini Live (0 MB VRAM), fall back to unary cloud, then local Vulkan GPU.",
  },
  {
    value: "cloud",
    title: "Cloud Streaming Only",
    description: "Lowest latency (<500ms) with 0 MB local VRAM usage.",
  },
  {
    value: "local",
    title: "Local Offline (Vulkan GPU)",
    description: "100% private local inference via whisper-rs in an isolated auto-sleep worker (Phase 3).",
  },
];

export function SettingsView({
  settings,
  hasApiKey,
  onSaveSettings,
  onSaveApiKey,
  onClearApiKey,
}: SettingsViewProps) {
  const [mode, setMode] = useState<TranscriptionMode>(settings.mode);
  const [vocabText, setVocabText] = useState<string>(settings.customVocabulary.join("\n"));
  const [autoPaste, setAutoPaste] = useState<boolean>(settings.autoPaste);
  const [restoreClipboard, setRestoreClipboard] = useState<boolean>(settings.restoreClipboard);
  const [apiKeyInput, setApiKeyInput] = useState<string>("");
  const [feedback, setFeedback] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState<boolean>(false);

  async function handleSavePreferences(event: React.FormEvent) {
    event.preventDefault();
    setSaving(true);
    setError(null);
    setFeedback(null);
    try {
      const customVocabulary = vocabText
        .split(/\r?\n|,/)
        .map((s) => s.trim())
        .filter(Boolean);
      await onSaveSettings({
        ...settings,
        mode,
        customVocabulary,
        autoPaste,
        restoreClipboard,
      });
      setFeedback("Preferences saved.");
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  }

  async function handleSaveKey(event: React.FormEvent) {
    event.preventDefault();
    if (!apiKeyInput.trim()) {
      setError("Paste a Gemini API key before saving.");
      return;
    }
    setSaving(true);
    setError(null);
    setFeedback(null);
    try {
      await onSaveApiKey(apiKeyInput.trim());
      setApiKeyInput("");
      setFeedback("Gemini API key saved securely in Windows Credential Manager.");
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  }

  async function handleClearKey() {
    setSaving(true);
    setError(null);
    setFeedback(null);
    try {
      await onClearApiKey();
      setFeedback("Gemini API key removed from Windows Credential Manager.");
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  }

  return (
    <section className="panel">
      <div className="panel-header">
        <div>
          <h2>Settings</h2>
          <p className="muted">
            Configure transcription mode, custom বাংলা + English vocabulary, and secure API
            credentials.
          </p>
        </div>
      </div>

      {feedback && <div className="alert alert-success">{feedback}</div>}
      {error && <div className="alert alert-error">{error}</div>}

      <form className="card" onSubmit={handleSaveKey}>
        <div className="card-header">
          <h3>Gemini API Key</h3>
          <span className={`badge ${hasApiKey ? "badge-ok" : "badge-muted"}`}>
            {hasApiKey ? "Stored securely" : "Not set"}
          </span>
        </div>
        <p className="muted small">
          Stored in Windows Credential Manager under <code>com.enjin037.kotha</code> — never
          written to <code>settings.json</code> or project files.
        </p>
        <div className="key-row">
          <input
            type="password"
            value={apiKeyInput}
            onChange={(e) => setApiKeyInput(e.target.value)}
            placeholder={hasApiKey ? "Enter a new key to replace existing…" : "Paste your Gemini API key…"}
            autoComplete="off"
          />
          <button type="submit" className="btn btn-primary" disabled={saving}>
            Save Key
          </button>
          {hasApiKey && (
            <button
              type="button"
              className="btn btn-secondary"
              onClick={handleClearKey}
              disabled={saving}
            >
              Clear
            </button>
          )}
        </div>
      </form>

      <form className="card" onSubmit={handleSavePreferences}>
        <h3>Transcription Mode</h3>
        <div className="mode-list">
          {MODE_OPTIONS.map((opt) => (
            <label
              key={opt.value}
              className={`mode-option ${mode === opt.value ? "selected" : ""}`}
            >
              <input
                type="radio"
                name="transcriptionMode"
                value={opt.value}
                checked={mode === opt.value}
                onChange={() => setMode(opt.value)}
              />
              <div>
                <strong>{opt.title}</strong>
                <p className="muted small">{opt.description}</p>
              </div>
            </label>
          ))}
        </div>

        <div className="field">
          <label htmlFor="custom-vocab">
            Custom Vocabulary <span className="muted small">(one term per line or comma-separated)</span>
          </label>
          <textarea
            id="custom-vocab"
            rows={4}
            value={vocabText}
            onChange={(e) => setVocabText(e.target.value)}
            placeholder={"কথা\nঢাকা\nTauri\nWhisper"}
          />
        </div>

        <div className="checkbox-group">
          <label className="checkbox-row">
            <input
              type="checkbox"
              checked={autoPaste}
              onChange={(e) => setAutoPaste(e.target.checked)}
            />
            <span>Auto-paste transcript into the focused window (modifier-safe Ctrl+V)</span>
          </label>
          <label className="checkbox-row">
            <input
              type="checkbox"
              checked={restoreClipboard}
              onChange={(e) => setRestoreClipboard(e.target.checked)}
              disabled={!autoPaste}
            />
            <span>Restore previous text clipboard after pasting (never overwrites images/files)</span>
          </label>
        </div>

        <div className="field">
          <label>Global Dictation Hotkey</label>
          <div className="hotkey-box">
            <kbd>{settings.hotkey}</kbd>
            <span className="muted small">Works globally even when Kotha is minimized to tray.</span>
          </div>
        </div>

        <div className="form-actions">
          <button type="submit" className="btn btn-primary" disabled={saving}>
            {saving ? "Saving…" : "Save Preferences"}
          </button>
        </div>
      </form>
    </section>
  );
}
