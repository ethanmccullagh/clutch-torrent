// `window.__TAURI__` comes from `withGlobalTauri` in tauri.conf.json (no bundler needed).
const { invoke } = window.__TAURI__.core;

const $ = (id) => document.getElementById(id);

// ---- Torrent list ----
// `torrents` comes from the engine (list_torrents, refreshed every second). Each entry:
// { id, name, size (bytes), progress (0..1), status, error, down, up (bytes/s), peers,
//   seeds, leeches (swarm counts from the trackers, or null until one answers),
//   uploaded (bytes, all time), ratio (uploaded / size, or null while the size is unknown) }
// `pending` holds torrents still being added (magnet links wait for metadata from peers).
let torrents = [];
const pending = [];
// Why the list can't be shown (e.g. the engine waits for the VPN), or null.
let engineError = null;
const EMPTY_TEXT = $("empty").textContent;
let nextPendingId = 1;
// The selected torrent's id (click a row), or null; the toolbar acts on it.
let selectedId = null;

const STATUS_LABELS = {
  pending: "Fetching metadata…",
  checking: "Checking",
  downloading: "Downloading",
  seeding: "Seeding",
  paused: "Paused",
  error: "Error",
};

function formatBytes(bytes) {
  if (!bytes) return bytes === 0 ? "0 B" : "–";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (bytes >= 1024 && i < units.length - 1) {
    bytes /= 1024;
    i++;
  }
  return `${bytes.toFixed(i ? 1 : 0)} ${units[i]}`;
}

function cell(text, className) {
  const td = document.createElement("td");
  td.textContent = text;
  if (className) td.className = className;
  return td;
}

function renderTorrents() {
  const rows = $("torrent-rows");
  // The rows are rebuilt every second: put keyboard focus back on the same control.
  const focusKey = document.activeElement?.dataset.focusKey;
  rows.replaceChildren();
  for (const t of [...torrents, ...pending]) {
    const tr = document.createElement("tr");
    if (t.status !== "pending") {
      tr.tabIndex = 0;
      tr.dataset.focusKey = `row-${t.id}`;
      tr.setAttribute("aria-selected", t.id === selectedId);
      // Clicking again unselects.
      const choose = () => {
        selectedId = t.id === selectedId ? null : t.id;
        renderTorrents();
        refreshDetails();
      };
      tr.addEventListener("click", choose);
      tr.addEventListener("keydown", (event) => {
        if (event.target === tr && (event.key === "Enter" || event.key === " ")) {
          event.preventDefault();
          choose();
        }
      });
    }
    tr.append(cell(t.name, "name"), cell(t.size ? formatBytes(t.size) : "–", "num"));

    const progressCell = document.createElement("td");
    // The percentage sits in the bar. It's drawn twice: once over the track, and once in the fill
    // (a full-width copy clipped to the progress), so it reads on both.
    const percent = Math.floor(t.progress * 100);
    const label = () => {
      const span = document.createElement("span");
      span.className = "progress-label";
      span.textContent = `${percent}%`;
      return span;
    };
    const bar = document.createElement("div");
    bar.className = "progress";
    bar.dataset.status = t.status; // not a class: .error is the error-message style
    bar.style.setProperty("--progress", `${t.progress * 100}%`);
    bar.setAttribute("role", "progressbar");
    bar.setAttribute("aria-valuemin", "0");
    bar.setAttribute("aria-valuemax", "100");
    bar.setAttribute("aria-valuenow", String(percent));
    bar.setAttribute("aria-label", `${t.name} progress`);
    const fill = document.createElement("div");
    fill.className = "progress-fill";
    fill.append(label());
    bar.append(label(), fill);
    progressCell.append(bar);
    tr.append(progressCell);

    const status = cell(STATUS_LABELS[t.status] ?? t.status, `status ${t.status}`);
    if (t.error) status.title = t.error;
    tr.append(
      status,
      cell(`${formatBytes(t.down)}/s`, t.down ? "num" : "num zero"),
      cell(`${formatBytes(t.up)}/s`, t.up ? "num" : "num zero"),
      cell(String(t.peers), t.peers ? "num" : "num zero"),
      cell(t.seeds ?? "–", t.seeds ? "num" : "num zero"),
      cell(t.leeches ?? "–", t.leeches ? "num" : "num zero"),
    );
    const ratio = cell(t.ratio == null ? "–" : t.ratio.toFixed(2), t.ratio ? "num" : "num zero");
    if (t.uploaded != null) ratio.title = `Uploaded ${formatBytes(t.uploaded)}`;
    tr.append(ratio);
    rows.append(tr);
  }
  if (focusKey) rows.querySelector(`[data-focus-key="${focusKey}"]`)?.focus();
  updateToolbar();
  $("empty").hidden = torrents.length + pending.length > 0;
  $("empty").textContent = engineError ?? EMPTY_TEXT;
  $("total-peers").textContent = torrents.reduce((sum, t) => sum + t.peers, 0);
  $("total-down").textContent = `${formatBytes(torrents.reduce((sum, t) => sum + t.down, 0))}/s`;
  $("total-up").textContent = `${formatBytes(torrents.reduce((sum, t) => sum + t.up, 0))}/s`;
}

async function refreshTorrents() {
  try {
    torrents = await invoke("list_torrents");
    engineError = null;
  } catch (error) {
    torrents = [];
    engineError = String(error);
  }
  if (!torrents.some((t) => t.id === selectedId)) selectedId = null; // removed
  renderTorrents();
}

// ---- Resizable columns: drag a header's right edge, or focus it and press Left/Right ----
const torrentTable = $("torrents");
const headers = [...torrentTable.tHead.rows[0].cells];

// Column widths in px. They start from the CSS widths (Name taking the spare room at startup),
// then stay put: only the last column grows or shrinks with the window, filling any room left
// over (no empty strip on the right). Wider than the window, the list scrolls sideways.
const columnWidths = headers.map((h) => h.offsetWidth);
torrentTable.style.minWidth = "0"; // the CSS minimum only sizes Name at startup

function layoutColumns() {
  const last = headers.length - 1;
  const others = columnWidths.slice(0, last).reduce((sum, w) => sum + w, 0);
  const lastWidth = Math.max(columnWidths[last], torrentTable.parentElement.clientWidth - others);
  headers.forEach((h, i) => (h.style.width = `${i === last ? lastWidth : columnWidths[i]}px`));
  torrentTable.style.width = `${others + lastWidth}px`;
}

function resizeColumn(th, width) {
  columnWidths[headers.indexOf(th)] = Math.max(40, Math.round(width));
  layoutColumns();
}

// The window (and so the room for the last column) can change size.
layoutColumns();
new ResizeObserver(layoutColumns).observe(torrentTable.parentElement);

for (const th of headers) {
  const handle = document.createElement("span");
  handle.className = "col-resizer";
  handle.tabIndex = 0;
  handle.setAttribute("role", "separator");
  handle.setAttribute("aria-orientation", "vertical");
  handle.setAttribute("aria-label", `Resize the ${th.textContent.trim()} column`);
  handle.addEventListener("pointerdown", (event) => {
    event.preventDefault();
    handle.setPointerCapture(event.pointerId);
    const startX = event.clientX;
    const startWidth = th.offsetWidth;
    const move = (e) => resizeColumn(th, startWidth + e.clientX - startX);
    handle.addEventListener("pointermove", move);
    handle.addEventListener("lostpointercapture", () => handle.removeEventListener("pointermove", move), {
      once: true,
    });
  });
  handle.addEventListener("keydown", (event) => {
    const step = { ArrowLeft: -16, ArrowRight: 16 }[event.key];
    if (!step) return;
    event.preventDefault();
    resizeColumn(th, th.offsetWidth + step);
  });
  th.append(handle);
}

// ---- Toolbar: acts on the selected torrent ----
const STARTABLE = ["paused", "error"];
const STOPPABLE = ["checking", "downloading", "seeding"];
const selectedTorrent = () => torrents.find((t) => t.id === selectedId);

function updateToolbar() {
  const status = selectedTorrent()?.status;
  // One button: Stop while the torrent runs, otherwise Start (disabled if it can't).
  const stoppable = STOPPABLE.includes(status);
  const startStop = $("start-stop");
  startStop.disabled = !stoppable && !STARTABLE.includes(status);
  startStop.title = stoppable ? "Stop" : "Start";
  startStop.setAttribute("aria-label", startStop.title);
  $("icon-start").toggleAttribute("hidden", stoppable); // SVG elements have no .hidden
  $("icon-stop").toggleAttribute("hidden", !stoppable);
  $("remove-torrent").disabled = !status;
}

async function setPaused(paused) {
  if (!selectedTorrent()) return;
  try {
    await invoke("set_paused", { ids: [selectedId], paused });
  } catch (error) {
    notify(`Couldn't ${paused ? "stop" : "start"} ${selectedTorrent()?.name}: ${error}`);
  }
  refreshTorrents();
}
$("start-stop").addEventListener("click", () =>
  setPaused(STOPPABLE.includes(selectedTorrent()?.status)),
);
$("remove-torrent").addEventListener("click", async () => {
  const torrent = selectedTorrent();
  if (!torrent) return;
  try {
    await invoke("remove_torrent", { id: torrent.id });
  } catch (error) {
    notify(`Couldn't remove ${torrent.name}: ${error}`);
  }
  refreshTorrents();
});

// ---- Details sidebar (F14): the selected torrent, read only, refreshed while shown ----
// The app bar's toggle; remembered between runs, on at first.
let detailsShown = localStorage.getItem("detailsShown") !== "false";
// From the last bridge_status: incoming connections through the forwarded port, or null.
let incomingConnections = null;

const TRACKER_STATES = {
  NotContacted: "Not contacted",
  Updating: "Announcing…",
  Working: "Working",
  Error: "Error",
};

function formatSeconds(seconds) {
  const h = Math.floor(seconds / 3600);
  const m = Math.floor((seconds % 3600) / 60);
  const s = seconds % 60;
  return h ? `${h}h ${m}m` : m ? `${m}m ${s}s` : `${s}s`;
}

const percentOf = (done, size) => (size ? `${Math.floor((done / size) * 100)}%` : "–");

function element(tag, className, text) {
  const el = document.createElement(tag);
  if (className) el.className = className;
  if (text != null) el.textContent = text;
  return el;
}

// Label/value rows; a value may be an element.
function detailsRows(rows) {
  const dl = element("dl");
  for (const [label, value] of rows) {
    const dd = element("dd");
    dd.append(value instanceof Node ? value : String(value));
    dl.append(element("dt", null, label), dd);
  }
  return dl;
}

// A list of items, each a name and lines of info (element or [text, className]), or `none`.
function detailsList(items, none) {
  if (!items.length) return [element("p", "details-none", none)];
  const ul = element("ul", "details-list");
  for (const { name, info } of items) {
    const li = element("li");
    li.append(element("div", "details-item-name", name));
    for (const [text, className] of info) {
      li.append(element("div", `details-item-info ${className ?? ""}`, text));
    }
    ul.append(li);
  }
  return [ul];
}

function renderDetails(d) {
  $("details-name").textContent = d.name;
  $("details-message").hidden = true;
  $("details-body").hidden = false;

  const status = element("span", `status ${d.status}`, STATUS_LABELS[d.status] ?? d.status);
  const hash = element("span", "details-hash");
  // Icon only (Material "content_copy"): the label is the tooltip and aria-label.
  const copy = element("button", "button text icon-only details-copy");
  copy.title = "Copy info hash";
  copy.setAttribute("aria-label", "Copy info hash");
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  path.setAttribute("d", "M16 1H4c-1.1 0-2 .9-2 2v14h2V3h12V1zm3 4H8c-1.1 0-2 .9-2 2v14c0 1.1.9 2 2 2h11c1.1 0 2-.9 2-2V7c0-1.1-.9-2-2-2zm0 16H8V7h11v14z");
  svg.append(path);
  copy.append(svg);
  copy.addEventListener("click", () =>
    navigator.clipboard.writeText(d.infoHash).then(
      () => notify("Info hash copied"),
      (error) => notify(`Couldn't copy: ${error}`),
    ),
  );
  hash.append(element("code", null, d.infoHash), copy);
  const general = [
    ["Status", status],
    ...(d.error ? [["Error", element("span", "error", d.error)]] : []),
    ["Folder", element("span", "details-path", d.folder)],
    ["Info hash", hash],
    ["Size", d.size ? formatBytes(d.size) : "–"],
    ["Files", d.files.length || "–"],
  ];
  const transfer = [
    ["Done", d.size ? `${formatBytes(d.done)} (${percentOf(d.done, d.size)})` : "–"],
    ["Downloaded", `${formatBytes(d.downloaded)} this session`],
    ["Uploaded", `${formatBytes(d.uploaded)} all time`],
    ["Ratio", d.ratio == null ? "–" : d.ratio.toFixed(2)],
    ["Speed", `↓ ${formatBytes(d.down)}/s  ↑ ${formatBytes(d.up)}/s`],
    ["Time left", d.timeRemaining ?? "–"],
    ["Per piece", d.pieceTimeMs == null ? "–" : `${(d.pieceTimeMs / 1000).toFixed(1)} s on average`],
  ];
  const peers = d.peers
    ? [
        ["Connected", d.peers.connected],
        ["Seen", d.peers.seen],
        ["Connecting", d.peers.connecting],
      ]
    : [["Connected", "– (not running)"]];
  if (incomingConnections != null) {
    peers.push(["Incoming", `${incomingConnections} through the forwarded port (all torrents)`]);
  }

  const trackers = d.trackers.map((t) => {
    const counts = [
      TRACKER_STATES[t.state] ?? t.state,
      `${t.seeds ?? "–"} seeds`,
      `${t.leeches ?? "–"} leeches`,
      `${t.completed ?? "–"} completed`,
    ];
    if (t.nextAnnounce != null) counts.push(`next in ${formatSeconds(t.nextAnnounce)}`);
    const info = [[counts.join(" · "), `tracker ${t.state}`]];
    if (t.message) info.push([t.message, "error"]);
    return { name: t.url, info };
  });
  const files = d.files.map((f) => ({
    name: f.name,
    info: [[`${formatBytes(f.size)} · ${percentOf(f.done, f.size)}`]],
  }));

  // Every tab is refilled every second; keep the scroll position.
  const scroll = $("details").scrollTop;
  $("details-general").replaceChildren(detailsRows(general));
  $("details-transfer").replaceChildren(detailsRows(transfer));
  $("details-peers").replaceChildren(detailsRows(peers));
  $("details-trackers").replaceChildren(...detailsList(trackers, "None: peers come from the DHT."));
  $("details-files").replaceChildren(...detailsList(files, "Not known until the metadata arrives."));
  $("details-tab-trackers").textContent = `Trackers (${d.trackers.length})`;
  $("details-tab-files").textContent = `Files (${d.files.length})`;
  $("details").scrollTop = scroll;
}

// Instead of the tabs: why there's nothing to show.
function showDetailsMessage(title, message) {
  $("details-name").textContent = title;
  $("details-message").textContent = message;
  $("details-message").hidden = false;
  $("details-body").hidden = true;
}

async function refreshDetails() {
  if (!detailsShown) return;
  const id = selectedId;
  if (id == null) {
    showDetailsMessage("Details", "Select a torrent to see its details.");
    return;
  }
  try {
    const details = await invoke("torrent_details", { id });
    if (detailsShown && id === selectedId) renderDetails(details); // not a stale answer
  } catch (error) {
    if (detailsShown && id === selectedId) showDetailsMessage("Details", String(error));
  }
}

function showDetails(shown) {
  detailsShown = shown;
  localStorage.setItem("detailsShown", shown);
  $("details").hidden = !shown;
  $("toggle-details").setAttribute("aria-pressed", shown);
  refreshDetails();
}
$("toggle-details").addEventListener("click", () => showDetails(!detailsShown));
showDetails(detailsShown);

// ---- Snackbar: messages that outlive a dialog, e.g. an add that failed later ----
let snackbarTimer;
function notify(message) {
  $("snackbar").textContent = message;
  $("snackbar").hidden = false;
  clearTimeout(snackbarTimer);
  snackbarTimer = setTimeout(() => ($("snackbar").hidden = true), 10000);
}
$("snackbar").addEventListener("click", () => ($("snackbar").hidden = true));

// ---- Dialogs ----
for (const button of document.querySelectorAll("[data-close]")) {
  button.addEventListener("click", () => button.closest("dialog").close());
}
$("open-add").addEventListener("click", () => {
  $("add-form").reset();
  $("add-error").textContent = "";
  $("add-dialog").showModal();
});

// ---- Settings page: replaces the torrent list; every change applies right away ----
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
  $("proxy-port-active").textContent = settings.activeProxyPort
    ? `In use now: ${settings.activeProxyPort}.`
    : settings.activeVpnMode
      ? "No port is in use now, so the torrent engine is off."
      : "Not in use: VPN mode is off.";
  $("vpn-mode").checked = settings.vpnMode;
  $("download-folder").placeholder = settings.defaultDownloadFolder;
  $("download-folder").value = settings.downloadFolder ?? "";
  $("start-when-added").checked = settings.startWhenAdded;
  $("download-limit").value = settings.downloadLimit ?? "";
  $("upload-limit").value = settings.uploadLimit ?? "";
  $("max-peers").value = settings.maxPeers;
  $("use-dht").checked = settings.useDht;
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
// settings page, the details sidebar) is its own group.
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
    // Up/Down for the vertical settings tabs, Left/Right for the sidebar's; either works on both.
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

// ---- Torrents tab ----
function reportInvalid(input) {
  if (input.checkValidity()) return false;
  notify(`${input.labels[0].textContent}: ${input.validationMessage}`);
  return true;
}
// All are saved together, so none are while one is invalid.
const torrentSettings = [
  "start-when-added", "download-limit", "upload-limit", "max-peers", "use-dht", "limit-ratio", "max-ratio",
].map($);
$("limit-ratio").addEventListener("change", () => {
  $("max-ratio").disabled = !$("limit-ratio").checked; // before the save below checks it
});
let saveTimer = null;
async function saveTorrentSettings() {
  clearTimeout(saveTimer);
  saveTimer = null;
  if (torrentSettings.some(reportInvalid)) return showSavedFolder();
  const limit = (id) => ($(id).value ? Number($(id).value) : null);
  const settings = {
    downloadFolder: $("download-folder").value || null,
    startWhenAdded: $("start-when-added").checked,
    downloadLimit: limit("download-limit"),
    uploadLimit: limit("upload-limit"),
    maxPeers: Number($("max-peers").value),
    useDht: $("use-dht").checked,
    ratioLimit: $("limit-ratio").checked ? Number($("max-ratio").value) : null,
  };
  try {
    await invoke("set_torrent_settings", { settings });
  } catch (error) {
    notify(String(error));
    showSavedFolder();
  }
}
// After a failed save: the folder field can't be edited, so it must not show one that isn't used.
async function showSavedFolder() {
  const settings = await invoke("get_settings").catch(() => null);
  if (settings) $("download-folder").value = settings.downloadFolder ?? "";
}
for (const input of torrentSettings) {
  input.addEventListener("change", () => {
    // Each click on a number's arrows is a change, and saving may restart the torrent engine.
    clearTimeout(saveTimer);
    saveTimer = setTimeout(saveTorrentSettings, input.type === "number" ? 800 : 0);
  });
}
$("browse-download-folder").addEventListener("click", async () => {
  try {
    const folder = await invoke("pick_download_folder");
    if (!folder) return; // cancelled
    $("download-folder").value = folder;
  } catch (error) {
    notify(`Couldn't choose a folder: ${error}`);
    return;
  }
  saveTorrentSettings();
});

$("add-form").addEventListener("submit", async (event) => {
  const magnet = $("magnet").value.trim();
  const file = $("torrent-file").files[0];
  let name;
  let args;
  if (magnet) {
    if (!magnet.startsWith("magnet:?")) {
      event.preventDefault();
      $("add-error").textContent = "That doesn't look like a magnet link.";
      return;
    }
    // The display name (dn) is optional; fall back to the info hash.
    const params = new URLSearchParams(magnet.slice("magnet:?".length));
    name = params.get("dn") || params.get("xt")?.split(":").pop() || "Unnamed torrent";
    args = { magnet };
  } else if (file) {
    name = file.name.replace(/\.torrent$/i, "");
    args = { torrentFile: Array.from(new Uint8Array(await file.arrayBuffer())) };
  } else {
    event.preventDefault();
    $("add-error").textContent = "Enter a magnet link or choose a .torrent file.";
    return;
  }

  // The dialog closes now; the torrent shows as pending until the engine has it.
  const entry = { id: `pending-${nextPendingId++}`, name, size: 0, progress: 0, status: "pending", down: 0, up: 0, peers: 0 };
  pending.push(entry);
  renderTorrents();
  try {
    await invoke("add_torrent", args);
  } catch (error) {
    notify(`Couldn't add ${name}: ${error}`);
  }
  pending.splice(pending.indexOf(entry), 1);
  refreshTorrents();
});

// ---- WireGuard profiles (VPN tab) ----
// Each: { id, name, address, dns, publicKey, endpoint, keyStore: "keyring" | "file" }
let profiles = [];
let connected = false;
let vpnMode = true; // of this run (from the status)

// `selected`: the id to select, else the current choice is kept if it still exists.
function showProfiles(settings, selected = $("profile").value) {
  profiles = settings.profiles;
  const select = $("profile");
  select.replaceChildren(
    ...profiles.map((p) => new Option(`${p.name} (${p.endpoint})`, p.id)),
  );
  if (!profiles.length) select.append(new Option("No profiles: import a WireGuard config", ""));
  if (profiles.some((p) => p.id === selected)) select.value = selected;
  updateProfileControls();
}

function updateProfileControls() {
  const none = profiles.length === 0;
  $("profile").disabled = connected || none; // switching needs a disconnect
  $("open-delete-profile").disabled = connected || none;
  $("start").disabled = connected || none || !vpnMode;
  $("vpn-mode-off").hidden = vpnMode;
}

$("open-import").addEventListener("click", () => {
  $("import-form").reset();
  $("import-error").textContent = "";
  $("import-dialog").showModal();
});
$("import-file").addEventListener("change", () => {
  const file = $("import-file").files[0];
  if (file) $("import-name").value = file.name.replace(/\.conf$/i, "");
});

// Kept while the keyring dialog asks whether to save the key in a file instead.
let pendingImport = null;

async function importProfile(args) {
  try {
    const settings = await invoke("import_profile", args);
    $("import-dialog").close();
    showProfiles(settings, settings.profiles.at(-1).id);
    notify(`Profile ${args.name} imported.`);
  } catch (error) {
    if (error.kind === "keyringUnavailable") {
      pendingImport = args;
      $("keyring-reason").textContent = `Reason: ${error.message}`;
      $("keyring-dialog").showModal();
    } else {
      $("import-error").textContent = error.message ?? String(error);
    }
  }
}

$("import-form").addEventListener("submit", async (event) => {
  event.preventDefault(); // stays open until the import succeeds
  $("import-error").textContent = "";
  const text = await $("import-file").files[0].text();
  importProfile({ name: $("import-name").value.trim(), text, useFile: false });
});
$("keyring-form").addEventListener("submit", () => {
  importProfile({ ...pendingImport, useFile: true });
});
$("keyring-dialog").addEventListener("close", () => (pendingImport = null));

$("open-delete-profile").addEventListener("click", () => {
  const profile = profiles.find((p) => p.id === $("profile").value);
  if (!profile) return;
  const where = profile.keyStore === "file" ? "the key file" : "the system keyring";
  $("delete-profile-text").textContent =
    `${profile.name} and its private key in ${where} will be deleted.`;
  $("delete-profile-error").textContent = "";
  $("delete-profile-dialog").showModal();
});
$("delete-profile-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  try {
    showProfiles(await invoke("delete_profile", { id: $("profile").value }));
    $("delete-profile-dialog").close();
  } catch (error) {
    $("delete-profile-error").textContent = String(error);
  }
});

// ---- Connection (the VPN bridge) ----
const CONNECTION_LABELS = {
  online: "Online",
  firewalled: "Firewalled",
  disconnected: "Disconnected",
  unknown: "Unknown",
};

let shownVpnError = null;

function showStatus(status) {
  incomingConnections = status.incomingConnections ?? null;
  if (status.vpnError !== shownVpnError) {
    shownVpnError = status.vpnError;
    if (shownVpnError) notify(shownVpnError);
  }
  vpnMode = status.vpnMode;
  const globe = $("connection");
  globe.dataset.state = status.connection;
  globe.title = `${CONNECTION_LABELS[status.connection]}: ${status.connectionReason}`;
  globe.setAttribute("aria-label", `Connection: ${globe.title}`);
  $("dht-nodes").textContent = status.dhtNodes ?? "off";
  $("vpn-state").textContent = status.running ? "Connected" : vpnMode ? "Disconnected" : "Off";
  $("vpn-icon").classList.toggle("on", status.running);
  $("vpn-icon").classList.toggle("off", !vpnMode);
  // Forwarded port, after the VPN state: only while connected with port forwarding on (granted,
  // or retrying with the reason in the tooltip).
  const granted = status.publicTcpPort != null;
  $("forwarded").hidden = !status.running || (!granted && !status.forwardingError);
  $("public-port").textContent = !granted
    ? "retrying…"
    : status.publicTcpPort === status.publicUdpPort
      ? String(status.publicTcpPort)
      : `TCP ${status.publicTcpPort}, UDP ${status.publicUdpPort}`;
  $("forwarded").title = status.forwardingError ? `Retrying: ${status.forwardingError}` : "";
  $("stop").disabled = !status.running;
  connected = status.running;
  updateProfileControls();
  $("port-forwarding").disabled = status.running;
}

async function callBridge(command, args) {
  $("connection-error").textContent = "";
  try {
    showStatus(await invoke(command, args));
  } catch (error) {
    $("connection-error").textContent = String(error);
    updateProfileControls();
  }
}

$("connection-form").addEventListener("submit", (event) => {
  event.preventDefault();
  $("start").disabled = true; // connecting takes a moment (handshake, port mapping)
  callBridge("start_bridge", {
    profileId: $("profile").value,
    portForwarding: $("port-forwarding").checked,
  });
});
$("stop").addEventListener("click", () => callBridge("stop_bridge"));

// Run `task` `ms` after the last run finished, so calls held up by a connect or an engine
// restart don't pile up and then all return at once.
function every(ms, task) {
  setTimeout(async () => {
    try {
      await task();
    } catch (error) {
      console.error(error); // the next run tries again
    }
    every(ms, task);
  }, ms);
}

refreshTorrents().then(() => every(1000, refreshTorrents));
every(1000, refreshDetails); // does nothing while the details are hidden
// Port forwarding finishes, retries and changes in the background.
every(2000, () => invoke("bridge_status").then(showStatus));
// Fill the VPN tab with the values from the last successful connect.
invoke("get_settings").then((settings) => {
  showProfiles(settings, settings.activeProfile);
  $("port-forwarding").checked = settings.portForwarding;
}, () => {}); // settings can't be read: bridge_status says so below
// Waits until the startup auto-connect has finished.
invoke("bridge_status").then((status) => {
  showStatus(status);
  if (status.settingsError) {
    notify(`Torrents are off: ${status.settingsError}. Fix the file, then restart Clutch.`);
    return;
  }
  if (status.proxyError) {
    notify(`The torrent engine is off: ${status.proxyError}. Choose another proxy port in the VPN tab in Settings, then restart Clutch.`);
  }
});
