import type { ThemePreference } from "../types/generated/ThemePreference";

const THEME_KEY = "myostrata.theme";

/**
 * Applies the theme preference to the document. "system" removes the explicit
 * override so the OS preference (and its live changes) applies through CSS.
 * The choice is mirrored to local storage so it can be applied before the next
 * first paint (see public/theme-boot.js).
 */
export function applyTheme(theme: ThemePreference, uiScale = 1, codeFontSize?: number): void {
  const root = document.documentElement;
  if (codeFontSize !== undefined) root.style.setProperty("--font-size-code", `${codeFontSize}px`);
  if (theme === "system") {
    delete root.dataset.theme;
  } else {
    root.dataset.theme = theme;
  }
  root.style.setProperty("--ui-scale", String(uiScale));
  try {
    window.localStorage.setItem(THEME_KEY, theme);
  } catch {
    // Storage unavailable: the theme still applies for this session.
  }
}

/** The theme currently in effect, resolving "system" against the OS. */
export function effectiveTheme(): "light" | "dark" {
  const explicit = document.documentElement.dataset.theme;
  if (explicit === "light" || explicit === "dark") return explicit;
  return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}
