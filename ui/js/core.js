// `window.__TAURI__` comes from `withGlobalTauri` in tauri.conf.json (no bundler needed).
const { invoke } = window.__TAURI__.core;

const $ = (id) => document.getElementById(id);
