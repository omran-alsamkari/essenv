// Light / dark theme. The first launch follows Windows; after that the user's choice is remembered.
// Applied as data-theme="dark" | "light" on <html>. One store: the sidebar's button, the Settings page
// and the toasts always agree.
import { useSyncExternalStore } from "react";

export type Theme = "dark" | "light";
/** "system": the same as Windows, also when Windows changes while Essenv runs. */
export type ThemeChoice = Theme | "system";

const KEY = "essenv-theme";
const windowsIsLight = window.matchMedia("(prefers-color-scheme: light)");
const listeners = new Set<() => void>();

function stored(): ThemeChoice {
  try {
    const v = localStorage.getItem(KEY);
    return v === "dark" || v === "light" ? v : "system";
  } catch {
    return "system";
  }
}

let choice: ThemeChoice = stored();

const current = (): Theme => (choice !== "system" ? choice : windowsIsLight.matches ? "light" : "dark");

function apply() {
  document.documentElement.dataset.theme = current();
  listeners.forEach((changed) => changed());
}

/** Run once before rendering, so the first paint already has the right theme. */
export function initTheme() {
  apply();
  windowsIsLight.addEventListener("change", apply);
}

export function setTheme(next: ThemeChoice) {
  choice = next;
  try {
    if (next === "system") localStorage.removeItem(KEY);
    else localStorage.setItem(KEY, next);
  } catch {
    // Not stored: the choice still applies for this session.
  }
  apply();
}

const subscribe = (changed: () => void) => {
  listeners.add(changed);
  return () => void listeners.delete(changed);
};

export const useTheme = () => useSyncExternalStore(subscribe, current);
export const useThemeChoice = () => useSyncExternalStore(subscribe, () => choice);
