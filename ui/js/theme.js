function currentTheme() {
  return document.documentElement.dataset.theme;
}

function setTheme(theme) {
  document.documentElement.dataset.theme = theme;
  window.__TAURI__.core.invoke("set_theme", { theme }).catch((error) => notify(`Couldn't save the theme: ${error}`));
}

document.documentElement.dataset.theme = window.__CLUTCH_THEME__ === "light" ? "light" : "dark";
