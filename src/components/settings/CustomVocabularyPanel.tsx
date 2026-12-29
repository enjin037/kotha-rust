import { useState } from "react";
import { useKothaSnapshot } from "../../bridgeContext";
import type { SettingsPanelProps } from "./shared";

export function CustomVocabularyPanel({ saving, patchSettings }: SettingsPanelProps) {
  const { settings, vocabPacks } = useKothaSnapshot();
  const [editingVocab, setEditingVocab] = useState<boolean>(false);
  const [vocabText, setVocabText] = useState<string>(settings.customVocabulary.join("\n"));

  async function handleSaveVocab(event: React.FormEvent) {
    event.preventDefault();
    const customVocabulary = vocabText
      .split(/\r?\n|,/)
      .map((s) => s.trim())
      .filter(Boolean);
    await patchSettings({ customVocabulary }, "custom vocabulary updated.");
    setEditingVocab(false);
  }

  async function handleToggleVocabPack(packId: string) {
    const active = settings.activeVocabPacks.includes(packId);
    const activeVocabPacks = active
      ? settings.activeVocabPacks.filter((id) => id !== packId)
      : [...settings.activeVocabPacks, packId];
    await patchSettings({ activeVocabPacks });
  }

  return (
    <div className="editorial-row">
      <div className="editorial-row-main">
        <div>
          <div className="editorial-row-title">custom vocabulary</div>
          <div className="editorial-row-desc">
            names, domain jargon, and বাংলা + english code-switching terms.
          </div>
        </div>
        <div className="editorial-row-actions">
          <span className="mono-caption">{settings.customVocabulary.length} terms</span>
          <button
            type="button"
            className="tactile-chip chip-sm"
            onClick={() => {
              setVocabText(settings.customVocabulary.join("\n"));
              setEditingVocab((v) => !v);
            }}
          >
            {editingVocab ? "cancel" : "edit"}
          </button>
        </div>
      </div>

      <div className="editorial-subrow">
        <div className="editorial-subrow-copy">
          <span className="mono-caption">
            bd vocabulary packs · merged at runtime without editing your personal list
          </span>
        </div>
        <div className="editorial-row-actions">
          {vocabPacks.map((pack) => {
            const isActive = settings.activeVocabPacks.includes(pack.id);
            return (
              <button
                key={pack.id}
                type="button"
                aria-pressed={isActive}
                className={`tactile-chip chip-sm ${isActive ? "is-active" : ""}`}
                onClick={() => handleToggleVocabPack(pack.id)}
                disabled={saving}
                title={pack.hint}
              >
                <span>{pack.label}</span>
                <span className="mono-caption">· {pack.count}</span>
              </button>
            );
          })}
        </div>
      </div>

      {!editingVocab && settings.customVocabulary.length > 0 && (
        <div className="vocab-preview-chips" lang="bn">
          {settings.customVocabulary.slice(0, 12).map((term) => (
            <span key={term} className="vocab-pill">
              {term}
            </span>
          ))}
          {settings.customVocabulary.length > 12 && (
            <span className="mono-caption">+{settings.customVocabulary.length - 12} more</span>
          )}
        </div>
      )}

      {editingVocab && (
        <form className="inline-disclosure-col" onSubmit={handleSaveVocab}>
          <textarea
            className="editorial-textarea"
            rows={3}
            lang="bn"
            value={vocabText}
            onChange={(e) => setVocabText(e.target.value)}
            placeholder={"কথা\nঢাকা\ntauri\nwhisper"}
          />
          <div className="disclosure-footer">
            <span className="mono-caption">one term per line or comma-separated</span>
            <button
              type="submit"
              className="cta-pill cta-pill-primary cta-pill-sm"
              disabled={saving}
            >
              save vocabulary
            </button>
          </div>
        </form>
      )}
    </div>
  );
}
