// The person's theme: dark by default, light when chosen; remembered in this
// browser. index.html applies it before the first paint.
export type Theme = "dark" | "light";

const key = "appbahn-theme";

export function currentTheme(): Theme {
  return document.documentElement.dataset.theme === "light" ? "light" : "dark";
}

export function setTheme(theme: Theme): void {
  document.documentElement.dataset.theme = theme;
  try {
    localStorage.setItem(key, theme);
  } catch {
    // Storage blocked: the choice lasts until the page reloads.
  }
}
