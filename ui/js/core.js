// `window.__TAURI__` comes from `withGlobalTauri` in tauri.conf.json (no bundler needed).
const { invoke } = window.__TAURI__.core;

const $ = (id) => document.getElementById(id);

// Focus rings show only while the keyboard is in use (`data-keyboard`, see css/app-bar.css).
// In a text box only Tab counts: Space, Enter and the arrows there are typing.
const NAVIGATION_KEYS = ["Tab", "Enter", " ", "Home", "End", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"];
const TEXT_BOX = 'input:not([type="checkbox"], [type="radio"], [type="file"]), textarea';
addEventListener(
  "keydown",
  (event) => {
    const typing = event.target.matches?.(TEXT_BOX) && event.key !== "Tab";
    if (NAVIGATION_KEYS.includes(event.key) && !typing)
      document.documentElement.dataset.keyboard = "";
  },
  true,
);
addEventListener("pointerdown", () => delete document.documentElement.dataset.keyboard, true);
