import type { AppSettings } from "../../types";

export interface SettingsPanelProps {
  saving: boolean;
  setSaving: (saving: boolean) => void;
  setFeedback: (message: string | null) => void;
  setError: (message: string | null) => void;
  patchSettings: (partial: Partial<AppSettings>, toast?: string) => Promise<void>;
}
