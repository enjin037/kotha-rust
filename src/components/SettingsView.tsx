import { useState } from "react";
import { useKothaBridge } from "../bridgeContext";
import type { AppSettings } from "../types";
import { STAGE_QUOTES } from "../utils";
import { InfoBar } from "./InfoBar";
import { AppearanceSystemPanel } from "./settings/AppearanceSystemPanel";
import { CustomVocabularyPanel } from "./settings/CustomVocabularyPanel";
import { DeliveryShortcutsPanel } from "./settings/DeliveryShortcutsPanel";
import { EngineStylePanel } from "./settings/EngineStylePanel";
import { MeetingSessionPanel } from "./settings/MeetingSessionPanel";
import { ModelProfilesPanel } from "./settings/ModelProfilesPanel";
import { PhoneticKeyboardPanel } from "./settings/PhoneticKeyboardPanel";
import { UpdatesPanel } from "./settings/UpdatesPanel";

export function SettingsView() {
  const bridge = useKothaBridge();
  const [feedback, setFeedback] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState<boolean>(false);

  async function patchSettings(partial: Partial<AppSettings>, toast?: string) {
    setSaving(true);
    setError(null);
    if (toast) setFeedback(null);
    try {
      await bridge.patchSettings(partial);
      if (toast) setFeedback(toast);
    } catch (err) {
      setError(String(err).toLowerCase());
    } finally {
      setSaving(false);
    }
  }

  const panelProps = {
    saving,
    setSaving,
    setFeedback,
    setError,
    patchSettings,
  };

  return (
    <section className="editorial-section">
      <h2 className="editorial-subhead">
        <span className="ink-strong">{STAGE_QUOTES.settings.lead}</span>{" "}
        <span className="ink-muted">{STAGE_QUOTES.settings.rest}</span>
      </h2>

      {feedback && (
        <InfoBar severity="success" message={feedback} onDismiss={() => setFeedback(null)} />
      )}
      {error && <InfoBar severity="error" message={error} onDismiss={() => setError(null)} />}

      <div className="editorial-rows">
        <EngineStylePanel {...panelProps} />
        <DeliveryShortcutsPanel {...panelProps} />
        <PhoneticKeyboardPanel {...panelProps} />
        <CustomVocabularyPanel {...panelProps} />
        <ModelProfilesPanel {...panelProps} />
        <MeetingSessionPanel {...panelProps} />
        <AppearanceSystemPanel {...panelProps} />
        <UpdatesPanel {...panelProps} />
      </div>
    </section>
  );
}
