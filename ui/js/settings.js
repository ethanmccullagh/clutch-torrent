// Replaces the torrent list; every change applies right away.
let savedProxyPort;
function showSettings(open) {
  $("settings-view").hidden = !open;
  $("torrents-view").hidden = open;
  $("app-bar").hidden = open; // the settings page has its own Back button
  (open ? $("tab-general") : $("open-settings")).focus();
}
$("open-settings").addEventListener("click", async () => {
  document.querySelector(`input[name="theme"][value="${currentTheme()}"]`).checked = true;
  $("settings-error").textContent = "";
  let settings;
  try {
    settings = await invoke("get_settings");
  } catch (error) {
    notify(`Settings can't be opened: ${error}`);
    return;
  }
  savedProxyPort = settings.proxyPort;
  $("proxy-port").value = settings.proxyPort;
  $("vpn-mode").checked = settings.vpnMode;
  categories = settings.categories;
  defaultCategory = settings.defaultCategory;
  renderCategories();
  $("new-category").value = "";
  $("download-folder").placeholder = settings.defaultDownloadFolder;
  $("download-folder").value = settings.downloadFolder ?? "";
  $("start-when-added").checked = settings.startWhenAdded;
  $("download-limit").value = settings.downloadLimit ?? "";
  $("upload-limit").value = settings.uploadLimit ?? "";
  $("max-peers").value = settings.maxPeers;
  $("use-dht").checked = settings.useDht;
  $("smart-sorting").checked = settings.smartSorting;
  $("limit-ratio").checked = settings.ratioLimit != null;
  $("max-ratio").disabled = settings.ratioLimit == null;
  $("max-ratio").value = settings.ratioLimit ?? 2;
  selectTab($("tab-general"));
  showSettings(true);
});
$("close-settings").addEventListener("click", () => {
  if (saveTimer !== null) saveTorrentSettings(); // don't wait: reopening shows the saved values
  showSettings(false);
});

// Tabs (ARIA tabs pattern): click, or the arrow keys to move between them. Each tablist (the
// settings page, the details panel) is its own group.
const tabsOf = (tab) => [...tab.closest('[role="tablist"]').querySelectorAll('[role="tab"]')];
function selectTab(tab) {
  for (const t of tabsOf(tab)) {
    const selected = t === tab;
    t.setAttribute("aria-selected", selected);
    t.tabIndex = selected ? 0 : -1;
    $(t.getAttribute("aria-controls")).hidden = !selected;
  }
}
for (const tab of document.querySelectorAll('[role="tab"]')) {
  tab.addEventListener("click", () => selectTab(tab));
  tab.addEventListener("keydown", (event) => {
    // Up/Down for the vertical settings tabs, Left/Right for the details panel's; either works on both.
    const step = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[event.key];
    if (!step) return;
    event.preventDefault(); // no page scroll
    const tabs = tabsOf(tab);
    const next = tabs[(tabs.indexOf(tab) + step + tabs.length) % tabs.length];
    selectTab(next);
    next.focus();
  });
}

for (const radio of document.querySelectorAll('input[name="theme"]')) {
  radio.addEventListener("change", () => setTheme(radio.value));
}
async function setVpnMode(on) {
  try {
    await invoke("set_vpn_mode", { on });
    $("vpn-mode").checked = on;
    notify(`VPN mode will be ${on ? "on" : "off"} after you restart Clutch.`);
  } catch (error) {
    $("vpn-mode").checked = !on;
    notify(`Couldn't change VPN mode: ${error}`);
  }
}
$("vpn-mode").addEventListener("change", () => {
  if ($("vpn-mode").checked) return setVpnMode(true);
  $("vpn-mode").checked = true; // until confirmed
  $("vpn-mode-dialog").showModal();
});
$("vpn-mode-form").addEventListener("submit", () => setVpnMode(false));
// Saved when the field is committed (Enter or leaving it).
$("proxy-port").addEventListener("change", async () => {
  const input = $("proxy-port");
  $("settings-error").textContent = "";
  if (!input.checkValidity()) {
    $("settings-error").textContent = input.validationMessage;
    return;
  }
  const port = Number(input.value);
  if (port === savedProxyPort) return;
  try {
    await invoke("set_proxy_port", { port });
    savedProxyPort = port;
    notify(`Proxy port ${port} saved. Restart Clutch to use it.`);
  } catch (error) {
    $("settings-error").textContent = String(error);
  }
});

// Settings → General: which app opens magnet links. Clutch takes them over only from this button.
async function showMagnetHandler() {
  const handler = await invoke("magnet_handler").catch((error) => ({ error }));
  $("make-magnet-default").hidden = !!handler.clutch;
  $("magnet-handler").textContent = handler.error
    ? `Couldn't tell which app opens magnet links: ${handler.error}`
    : handler.clutch
      ? "Clutch opens magnet links."
      : handler.name
        ? `${handler.name} opens magnet links now.`
        : "No app opens magnet links now.";
}
$("open-settings").addEventListener("click", showMagnetHandler);
$("make-magnet-default").addEventListener("click", async () => {
  try {
    const done = await invoke("make_magnet_default");
    if (!done) notify("Choose Clutch for MAGNET in the Default apps settings that just opened.");
  } catch (error) {
    notify(`Couldn't make Clutch open magnet links: ${error}`);
  }
  showMagnetHandler();
});
