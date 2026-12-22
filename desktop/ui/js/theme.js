// Loaded before the page renders (not deferred) so the saved theme applies without a flash.
// The theme is the `data-theme` attribute on <html>; css/theme.css defines the colours for each.
// It's saved in settings.json; the backend sets `__CLUTCH_THEME__` before any script runs.

function currentTheme() {
  return document.documentElement.dataset.theme;
}

function setTheme(theme) {
  document.documentElement.dataset.theme = theme;
  window.__TAURI__.core.invoke("set_theme", { theme }).catch((error) => notify(`Couldn't save the theme: ${error}`));
}

// Dark unless the user picked light.
document.documentElement.dataset.theme = window.__CLUTCH_THEME__ === "light" ? "light" : "dark";
