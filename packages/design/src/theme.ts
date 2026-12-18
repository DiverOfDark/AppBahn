// The theme: dark by default, light when the person chose it; remembered in
// this browser under `key`. Each page applies the stored choice before its
// first paint.
export type Theme = "dark" | "light";

export function currentTheme(): Theme {
  return document.documentElement.dataset.theme === "light" ? "light" : "dark";
}

export function setTheme(key: string, theme: Theme): void {
  document.documentElement.dataset.theme = theme;
  try {
    localStorage.setItem(key, theme);
  } catch {
    // Storage blocked: the choice lasts until the page reloads.
  }
}
