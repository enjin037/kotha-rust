export type ThemeChoice = "light" | "dark";

const THEME_STORAGE_KEY = "kotha-theme";

export function readStoredThemeOverride(): ThemeChoice | null {
  try {
    const val = window.localStorage.getItem(THEME_STORAGE_KEY);
    return val === "light" || val === "dark" ? val : null;
  } catch {
    return null;
  }
}

export function getSystemTheme(): ThemeChoice {
  return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

export function getResolvedTheme(): ThemeChoice {
  return readStoredThemeOverride() ?? getSystemTheme();
}

export function applyThemeAttribute(override: ThemeChoice | null): void {
  if (override) {
    document.documentElement.setAttribute("data-theme", override);
  } else {
    document.documentElement.removeAttribute("data-theme");
  }
}

export function persistThemeOverride(next: ThemeChoice): void {
  try {
    window.localStorage.setItem(THEME_STORAGE_KEY, next);
  } catch {
    // Storage may be unavailable
  }
  applyThemeAttribute(next);
}

export function subscribeSystemAndStorageTheme(onChange: (resolved: ThemeChoice) => void): () => void {
  const media = window.matchMedia("(prefers-color-scheme: dark)");
  const sync = () => {
    const override = readStoredThemeOverride();
    applyThemeAttribute(override);
    onChange(override ?? getSystemTheme());
  };

  const onStorage = (event: StorageEvent) => {
    if (event.key === THEME_STORAGE_KEY) {
      sync();
    }
  };

  sync();
  media.addEventListener("change", sync);
  window.addEventListener("storage", onStorage);

  return () => {
    media.removeEventListener("change", sync);
    window.removeEventListener("storage", onStorage);
  };
}
