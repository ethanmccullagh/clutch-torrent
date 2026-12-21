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
  // Three significant figures: 3.12 GB, 15.6 GB, 808 MB.
  const decimals = !i || bytes >= 100 ? 0 : bytes >= 10 ? 1 : 2;
  return `${bytes.toFixed(decimals)} ${units[i]}`;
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
        showDetails();
      };
      tr.addEventListener("click", choose);
      tr.addEventListener("keydown", (event) => {
        if (event.target === tr && (event.key === "Enter" || event.key === " ")) {
          event.preventDefault();
          choose();
        }
      });
    }
    // The status shows mostly as the bar's colour (CSS, from data-status).
    tr.dataset.status = t.status; // not a class: .error is the error-message style
    const td = document.createElement("td");
    const item = element("div", "torrent");
    const name = element("span", "torrent-name", t.name);
    name.title = t.name;

    // Under the name: how much is done and how long is left, or, when finished, what was
    // uploaded.
    const percent = (t.progress * 100).toFixed(2);
    let amount;
    if (t.status === "pending") amount = "Magnetized transfer"; // the status says "Fetching metadata…"
    else if (t.progress < 1) {
      amount = `${formatDoneOf(t.size * t.progress, t.size)} (${percent}%)`;
      const left = t.size * (1 - t.progress);
      if (t.status === "downloading" && t.down && left > 0)
        amount += ` - ${formatRemaining(Math.ceil(left / t.down))} remaining`;
    } else {
      amount = `${formatBytes(t.size)}, uploaded ${formatBytes(t.uploaded ?? 0)}`;
    }

    const bar = element("div", "progress");
    bar.style.setProperty("--progress", `${t.progress * 100}%`);
    bar.setAttribute("role", "progressbar");
    bar.setAttribute("aria-valuemin", "0");
    bar.setAttribute("aria-valuemax", "100");
    bar.setAttribute("aria-valuenow", String(Math.floor(t.progress * 100)));
    bar.setAttribute("aria-label", `${t.name} progress`);
    bar.append(element("div", "progress-fill"));

    // Status line: the status with the connected peers; the swarm's seeders and leechers from
    // the trackers ("–" until one answers); the ratio at the right end.
    const lead = { downloading: "Downloading from ", seeding: "Seeding to " }[t.status];
    const sentence = t.status === "error" ? (t.error ? `Error: ${t.error}` : "Error") : STATUS_LABELS[t.status] ?? t.status;
    const status = element("div", `torrent-meta status ${t.status}`);
    const state = element("span", "meta-state");
    if (lead) state.append(lead, element("span", "meta-peers", `${t.peers} peer${t.peers === 1 ? "" : "s"}`));
    else state.textContent = sentence;
    if (t.error) state.title = t.error;
    status.append(state);
    if (["downloading", "seeding", "paused"].includes(t.status))
      status.append(element("span", "meta-swarm", `S: ${t.seeds ?? "–"} L: ${t.leeches ?? "–"}`));
    const ratio = element("span", "meta-ratio", `Ratio: ${t.ratio == null ? "–" : t.ratio.toFixed(2)}`);
    ratio.title = `Uploaded ${formatBytes(t.uploaded ?? 0)} ÷ size`;
    status.append(ratio);

    // shortcut: one generic file icon for every torrent; pick by file type once the list has it.
    const fileIcon = icon("M6 2c-1.1 0-2 .9-2 2v16c0 1.1.9 2 2 2h12c1.1 0 2-.9 2-2V8l-6-6H6zm7 7V3.5L18.5 9H13z");
    fileIcon.classList.add("torrent-icon");
    const top = element("div", "torrent-top");
    top.append(name, element("div", "torrent-amount", amount));
    item.append(fileIcon, top, bar, status);
    // Two columns at the end, under the list header: down, up.
    const columns = element("div", "torrent-columns");
    const down = element("span", t.down ? null : "idle", `↓ ${formatSpeed(t.down)}`);
    down.title = "Download speed";
    const up = element("span", t.up ? null : "idle", `↑ ${formatSpeed(t.up)}`);
    up.title = "Upload speed";
    columns.append(down, up);
    item.append(columns);
    td.append(item);
    tr.append(td);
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

// "2.2 of 3.12 GB": the unit once when both share it.
function formatDoneOf(done, size) {
  if (!size) return "–";
  const [d, du] = formatBytes(done).split(" ");
  const total = formatBytes(size);
  return du === total.split(" ")[1] ? `${d} of ${total}` : `${d} ${du} of ${total}`;
}

// Speeds in KB/s at least, so idle reads "0.0 KB/s".
const formatSpeed = (bytes) => (bytes < 1024 ? `${(bytes / 1024).toFixed(1)} KB/s` : `${formatBytes(bytes)}/s`);

// "1 min., 30 sec.", "2 hrs, 3 min.", "1 day, 4 hrs": the two largest units.
function formatRemaining(seconds) {
  const units = [
    [86400, "day", "days"],
    [3600, "hr", "hrs"],
    [60, "min.", "min."],
    [1, "sec.", "sec."],
  ];
  const parts = [];
  for (const [size, one, many] of units) {
    const n = Math.floor(seconds / size);
    if (n || parts.length) parts.push(`${n} ${n === 1 ? one : many}`);
    seconds %= size;
    if (parts.length === 2) break;
  }
  return parts.join(", ") || "0 sec.";
}
console.assert(formatRemaining(90) === "1 min., 30 sec." && formatRemaining(7380) === "2 hrs, 3 min.");
console.assert(formatDoneOf(2.2 * 2 ** 30, 3.12 * 2 ** 30) === "2.20 of 3.12 GB");
console.assert(formatBytes(808 * 2 ** 20) === "808 MB" && formatBytes(15.64 * 2 ** 30) === "15.6 GB");

async function refreshTorrents() {
  try {
    torrents = await invoke("list_torrents");
    engineError = null;
  } catch (error) {
    torrents = [];
    engineError = String(error);
  }
  if (selectedId !== null && !torrents.some((t) => t.id === selectedId)) {
    selectedId = null; // removed
    showDetails();
  }
  renderTorrents();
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

// ---- Details panel (F14): the selected torrent, read only, refreshed while shown ----
// Shown while a torrent is selected. Collapsed to its header with its button; remembered.
let detailsCollapsed = localStorage.getItem("detailsCollapsed") === "true";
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

// A Material icon (24×24 path) for building in JS, hidden from screen readers.
function icon(d) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  path.setAttribute("d", d);
  svg.append(path);
  return svg;
}

// A drop-down instead of a native <select>, whose macOS menu doesn't match the app: a button that
// opens a listbox (ARIA "select-only combobox"). Focus stays on the button; the highlighted
// option is its aria-activedescendant. `onPick(value)`: when the user chooses one.
function dropdown(button, list, onPick) {
  let options = []; // { value, label }
  let value = null;
  let active = 0;
  const items = () => [...list.children];
  const highlight = (i) => {
    active = Math.max(0, Math.min(options.length - 1, i));
    for (const [j, li] of items().entries()) li.classList.toggle("active", j === active);
    button.setAttribute("aria-activedescendant", items()[active].id);
    items()[active].scrollIntoView({ block: "nearest" });
  };
  const close = () => {
    list.hidden = true;
    button.setAttribute("aria-expanded", "false");
    button.removeAttribute("aria-activedescendant");
  };
  const open = () => {
    if (!options.length) return;
    list.hidden = false;
    button.setAttribute("aria-expanded", "true");
    // Fixed (a dialog's scrolling area doesn't clip it): under the button, or above it if
    // there's no room below; as wide as the button.
    const at = button.getBoundingClientRect();
    const height = list.offsetHeight;
    const below = innerHeight - at.bottom - 4 >= height || at.top - 4 < height;
    list.style.left = `${at.left}px`;
    list.style.width = `${at.width}px`;
    list.style.top = `${below ? at.bottom + 4 : at.top - 4 - height}px`;
    highlight(Math.max(0, options.findIndex((o) => o.value === value)));
  };
  const pick = (i) => {
    close();
    control.select(options[i].value);
    onPick(options[i].value);
  };
  // Fixed, it would be left where the button was; scrolling the list itself is fine.
  addEventListener("resize", close);
  addEventListener("scroll", (event) => event.target !== list && close(), true);
  button.addEventListener("click", () => (list.hidden ? open() : close()));
  button.addEventListener("blur", close);
  button.addEventListener("keydown", (event) => {
    const key = event.key;
    if (list.hidden) {
      if (["ArrowDown", "ArrowUp", "Enter", " "].includes(key)) {
        event.preventDefault(); // Enter would submit the form, Space would click
        open();
      }
      return;
    }
    const move = { ArrowDown: active + 1, ArrowUp: active - 1, Home: 0, End: Infinity }[key];
    if (move !== undefined) {
      event.preventDefault();
      highlight(move);
    } else if (key === "Enter" || key === " ") {
      event.preventDefault();
      pick(active);
    } else if (key === "Escape") {
      event.preventDefault(); // closes the list, not the dialog
      event.stopPropagation();
      close();
    } else if (key === "Tab") {
      close();
    }
  });
  const control = {
    get value() {
      return value;
    },
    setOptions(next) {
      options = next;
      list.replaceChildren(
        ...options.map((o, i) => {
          const li = element("li", null, o.label);
          li.id = `${list.id}-${i}`;
          li.setAttribute("role", "option");
          li.addEventListener("mousedown", (event) => event.preventDefault()); // focus stays put
          li.addEventListener("click", () => pick(i));
          return li;
        }),
      );
      close();
    },
    // Shows `v` as chosen, without calling onPick.
    select(v) {
      value = v;
      const i = options.findIndex((o) => o.value === v);
      button.textContent = options[i]?.label ?? "";
      for (const [j, li] of items().entries()) li.setAttribute("aria-selected", j === i);
    },
  };
  close();
  return control;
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
  copy.append(
    icon(
      "M16 1H4c-1.1 0-2 .9-2 2v14h2V3h12V1zm3 4H8c-1.1 0-2 .9-2 2v14c0 1.1.9 2 2 2h11c1.1 0 2-.9 2-2V7c0-1.1-.9-2-2-2zm0 16H8V7h11v14z",
    ),
  );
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
    ["Category", d.category ?? "None"],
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
  const id = selectedId;
  if (id == null || detailsCollapsed) return;
  try {
    const details = await invoke("torrent_details", { id });
    if (id === selectedId) renderDetails(details); // not a stale answer
  } catch (error) {
    if (id === selectedId) showDetailsMessage("Details", String(error));
  }
}

function showDetails() {
  $("details").hidden = selectedId === null;
  $("details").classList.toggle("collapsed", detailsCollapsed);
  const button = $("collapse-details");
  button.setAttribute("aria-expanded", !detailsCollapsed);
  const label = detailsCollapsed ? "Expand details" : "Collapse details";
  button.title = label;
  button.setAttribute("aria-label", label);
  refreshDetails();
}
$("collapse-details").addEventListener("click", () => {
  detailsCollapsed = !detailsCollapsed;
  localStorage.setItem("detailsCollapsed", detailsCollapsed);
  showDetails();
});
showDetails();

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
// ---- Categories (F15): a folder per category, subcategories typed when adding ----
// The download folder, for the Add dialog's "Saved in" line; null until settings are read.
let addFolder = null;

// Why `name` can't be a category or subcategory, or null. The engine checks the same.
function folderNameProblem(name) {
  if (!name) return "can't be empty";
  if (name.length > 100) return "is longer than 100 characters";
  if (/[/\\:*?"<>|\x00-\x1f\x7f]/.test(name)) return `can't contain / \\ : * ? " < > |`;
  if (name.startsWith(".") || name.endsWith(".")) return "can't start or end with a dot";
  return null;
}

function showAddFolder() {
  const category = chosenCategory;
  const subcategory = $("add-subcategory").value.trim();
  $("add-folder").hidden = !addFolder;
  if (!addFolder) return;
  const sep = addFolder.includes("\\") ? "\\" : "/";
  const folder = [addFolder, category, subcategory].filter(Boolean).join(sep);
  $("add-folder").textContent = folder;
}

$("open-add").addEventListener("click", async () => {
  $("add-form").reset();
  $("add-error").textContent = "";
  addSettings = null;
  $("add-submit").textContent = "Add";
  $("add-dialog").showModal();
  addSettings = await invoke("get_settings").catch(() => null); // none: no categories offered
  if (addSettings?.categories.length) $("add-submit").textContent = "Next";
});
let addSettings = null; // read when the Add dialog opens
let addingTorrent = null; // { name, args }: chosen in the Add dialog, waiting for a category

// Opens the category dialog for the torrent just chosen in the Add dialog.
function chooseCategoryFor(torrent) {
  addingTorrent = torrent;
  smartSorting = addSettings.smartSorting;
  suggestedSubcategory = smartSorting ? plainTitle(torrent.name) : "";
  subcategoryEdited = false;
  $("category-form").reset();
  $("category-error").textContent = "";
  $("category-torrent").textContent = torrent.name;
  $("subcategory-options").replaceChildren();
  addFolder = addSettings.downloadFolder ?? addSettings.defaultDownloadFolder;
  categoryChosen = false;
  const picked = categoryFor(mediaKind(torrent.name, null));
  setCategoryOptions(addSettings.categories, picked ?? addSettings.defaultCategory ?? "");
  $("category-dialog").showModal();
  showPreview(torrent);
}

// The torrent's files under its name; Add doesn't wait for them.
async function showPreview(torrent) {
  // Messages go in the box, which has a fixed height: the dialog doesn't resize when files arrive.
  const say = (text) => $("preview-files").replaceChildren(element("p", "preview-message", text));
  $("preview-summary").textContent = "Files";
  say(torrent.args.magnet ? "Getting the file list from peers…" : "Reading the file list…");
  let preview;
  try {
    preview = await invoke("preview_torrent", torrent.args);
  } catch (error) {
    if (addingTorrent === torrent) say(`No file list: ${error}`);
    return;
  }
  if (addingTorrent !== torrent) return; // closed, or another torrent, meanwhile
  const { name, files } = preview;
  if (name) {
    $("category-torrent").textContent = name;
    if (smartSorting) suggestedSubcategory = plainTitle(name); // the real name, if the magnet link had none
    suggestSubcategory();
  }
  // The files can tell a show from a movie where the name couldn't.
  const picked = categoryFor(mediaKind(name || torrent.name, files));
  if (picked && !categoryChosen && picked !== chosenCategory) chooseCategory(picked);
  const size = files.reduce((sum, f) => sum + f.size, 0);
  $("preview-summary").textContent = `${files.length} ${files.length === 1 ? "file" : "files"}, ${formatBytes(size)}`;
  $("preview-files").replaceChildren(fileTree(files));
}

// A file tree from paths in the torrent ("Subs/English.srt"): each folder once, then what's in it
// indented below; folders before files.
const FILE_ICONS = {
  video: "M18 4l2 4h-3l-2-4h-2l2 4h-3l-2-4H8l2 4H7L5 4H4c-1.1 0-1.99.9-1.99 2L2 18c0 1.1.9 2 2 2h16c1.1 0 2-.9 2-2V4h-4z",
  text: "M14 2H6c-1.1 0-1.99.9-1.99 2L4 20c0 1.1.89 2 1.99 2H18c1.1 0 2-.9 2-2V8l-6-6zm2 16H8v-2h8v2zm0-4H8v-2h8v2zm-3-5V3.5L18.5 9H13z",
  other: "M6 2c-1.1 0-1.99.9-1.99 2L4 20c0 1.1.89 2 1.99 2H18c1.1 0 2-.9 2-2V8l-6-6H6zm7 7V3.5L18.5 9H13z",
};
const VIDEO = /\.(mkv|mp4|m4v|avi|mov|wmv|webm|mpe?g|ts|flv)$/i;
const TEXT = /\.(txt|nfo|md|log|srt|sub|ass|ssa|vtt)$/i;

function fileTree(files) {
  const root = { folders: new Map(), files: [] };
  for (const f of files) {
    const parts = f.name.split(/[\\/]/);
    let node = root;
    for (const folder of parts.slice(0, -1)) {
      if (!node.folders.has(folder)) node.folders.set(folder, { folders: new Map(), files: [] });
      node = node.folders.get(folder);
    }
    node.files.push({ ...f, base: parts.at(-1) });
  }
  const ul = element("ul", "file-tree");
  const row = (d, name, depth, title) => {
    const li = element("li");
    li.style.setProperty("--depth", depth); // CSSOM: allowed by the CSP, unlike style=
    li.append(icon(d), element("span", null, name));
    li.title = title; // the name may be cut short
    ul.append(li);
  };
  const add = (node, depth) => {
    for (const [name, folder] of node.folders) {
      row(FOLDER_ICON, name, depth, name);
      add(folder, depth + 1);
    }
    for (const f of node.files) {
      const kind = VIDEO.test(f.base) ? "video" : TEXT.test(f.base) ? "text" : "other";
      row(FILE_ICONS[kind], f.base, depth, `${f.name} (${formatBytes(f.size)})`);
    }
  };
  add(root, 0);
  return ul;
}

// The category drop-down (see `dropdown`); "" is no category.
let chosenCategory = "";
const optionLabel = (value) => value || "No category";
const categoryDropdown = dropdown($("add-category"), $("add-category-options"), (value) => {
  categoryChosen = true;
  chooseCategory(value);
});

function setCategoryOptions(names, chosen) {
  categoryDropdown.setOptions([...names, ""].map((value) => ({ value, label: optionLabel(value) })));
  chosenCategory = null; // so choosing fetches its subcategories
  chooseCategory(chosen);
}

async function chooseCategory(category) {
  const changed = category !== chosenCategory;
  chosenCategory = category;
  categoryDropdown.select(category);
  $("add-subcategory").disabled = !category;
  if (!category) $("add-subcategory").value = "";
  suggestSubcategory();
  if (!changed) return;
  $("subcategory-options").replaceChildren();
  if (!category) return;
  const names = await invoke("subcategories", { category }).catch(() => []);
  if (chosenCategory !== category) return; // changed meanwhile
  $("subcategory-options").replaceChildren(...names.map((name) => new Option(name)));
  suggestSubcategory(); // an existing folder's spelling
}

// The subcategory box starts filled with the torrent's plain title, until the user types in it.
let suggestedSubcategory = "";
let subcategoryEdited = false;
function suggestSubcategory() {
  if (chosenCategory && !subcategoryEdited) {
    // An existing folder by that name (in any case) keeps its spelling: one folder, not two.
    const lower = suggestedSubcategory.toLowerCase();
    const existing = [...$("subcategory-options").options].find((o) => o.value.toLowerCase() === lower);
    $("add-subcategory").value = existing?.value ?? suggestedSubcategory;
  }
  showAddFolder();
}

// Smart Sorting: what a torrent is, from its name and, once known, its files (paths). Release
// names follow conventions: S01E02 or "Season 1" for shows, a year for movies, the repacker for
// games. Anything else (an ISO, software, books) is misc.
const EPISODE = /\b(S\d{1,2}E\d{1,3}|\d{1,2}x\d{2}|E\d{2,3})\b/i;
const AUDIO = /\.(flac|mp3|m4a|aac|ogg|opus|wav|alac|ape|wv)$/i;
function mediaKind(name, files) {
  const words = name.replace(/[._]+/g, " ");
  const known = files ?? [];
  const count = (re) => known.filter((f) => re.test(f.name)).length;
  if (/\b(S\d{1,2}(E\d{1,3})?|Season \d+|\d{1,2}x\d{2}|Complete Series)\b/i.test(words)) return "show";
  if (known.filter((f) => VIDEO.test(f.name) && EPISODE.test(f.name.replace(/[._]+/g, " "))).length >= 2) {
    return "show";
  }
  if (count(AUDIO) > known.length / 2 || /\b(flac|mp3|\d{3} ?kbps|discography|album|lossless)\b/i.test(words)) {
    return "music";
  }
  if (
    /\b(fitgirl|dodi|elamigos|gog|codex|plaza|skidrow|reloaded|empress|tenoke|flt|rune|razor1911|cpy|repack|steamrip)\b/i.test(words) ||
    count(/(^|\/)setup\.exe$/i) > 0
  ) {
    return "game";
  }
  const looksLikeMovie = /\b(19|20)\d{2}\b|\b(480|576|720|1080|2160)[pi]\b/i.test(words);
  if (looksLikeMovie && (!files || count(VIDEO) > 0)) return "movie";
  return "misc";
}

// The category for a kind, by its name; null if none fits.
const KIND_CATEGORY = {
  show: /\b(tv|shows?|series)\b/i,
  movie: /\b(movies?|films?|cinema)\b/i,
  music: /\b(music|audio|songs?)\b/i,
  game: /\b(games?|gaming)\b/i,
  misc: /\b(misc\w*|other|everything else)\b/i,
};
function categoryFor(kind) {
  if (!smartSorting) return null;
  return addSettings?.categories.find((c) => KIND_CATEGORY[kind].test(c)) ?? null;
}
let smartSorting = true; // of the open dialog (settings.json smartSorting)
let categoryChosen = false; // by the user, in this dialog: the files don't change it then

// "Clayface (2026) [1080p]" → "Clayface", "Game.of.Thrones.S01E01.720p.WEB" → "Game of Thrones":
// the title before the release details. "" if nothing usable is left.
function plainTitle(name) {
  let title = name.replace(/^\s*\[[^\]]*\]\s*/, ""); // a leading [Group]
  if (!/\s/.test(title)) title = title.replace(/[._]+/g, " "); // dots or underscores as spaces
  title = title.replace(/_+/g, " ");
  const details = [
    /[[({]/, // anything bracketed
    /\b(S\d{1,2}(E\d{1,3})?|Season \d+|\d{1,2}x\d{2})\b/i, // S01E02, Season 1, 1x02
    /\b((480|576|720|1080|2160)[pi]|4k|uhd)\b/i,
    /\b(blu-?ray|bdrip|brrip|web-?dl|web-?rip|web|hdtv|dvd(rip|scr)?|hdrip|cam|x26[45]|h ?26[45]|hevc|avc|xvid|divx|aac|ac3|dts|remux|complete|extended|unrated|proper|repack|limited|multi|internal)\b/i,
  ];
  let end = title.length;
  for (const re of details) {
    const at = re.exec(title)?.index;
    if (at > 0) end = Math.min(end, at); // never the whole name
  }
  // A year: the last one before the details, so "Blade Runner 2049 2017" keeps 2049.
  const years = [...title.slice(0, end).matchAll(/\b(19|20)\d{2}\b/g)].filter((m) => m.index > 0);
  if (years.length) end = years.at(-1).index;
  title = title
    .slice(0, end)
    .replace(/[\\/:*?"<>|]/g, " ")
    .replace(/\s+/g, " ")
    .replace(/^[\s.\-–]+|[\s.,\-–([{]+$/g, "");
  return folderNameProblem(title) ? "" : title;
}

$("add-subcategory").addEventListener("input", () => {
  subcategoryEdited = true;
  showAddFolder();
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

// ---- Torrents tab ----
function reportInvalid(input) {
  if (input.checkValidity()) return false;
  notify(`${input.labels[0].textContent}: ${input.validationMessage}`);
  return true;
}
// All are saved together, so none are while one is invalid.
const torrentSettings = [
  "start-when-added", "download-limit", "upload-limit", "max-peers", "use-dht", "limit-ratio", "max-ratio",
  "smart-sorting",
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
    smartSorting: $("smart-sorting").checked,
    ratioLimit: $("limit-ratio").checked ? Number($("max-ratio").value) : null,
    categories,
    defaultCategory,
  };
  try {
    await invoke("set_torrent_settings", { settings });
  } catch (error) {
    notify(String(error));
    showSavedFolder();
  }
}
// After a failed save: the folder field can't be edited, so it must not show one that isn't used.
// The category list likewise goes back to the saved one.
async function showSavedFolder() {
  const settings = await invoke("get_settings").catch(() => null);
  if (!settings) return;
  $("download-folder").value = settings.downloadFolder ?? "";
  categories = settings.categories;
  defaultCategory = settings.defaultCategory;
  renderCategories();
}

// Settings → Categories: saved with the other torrent settings (set_torrent_settings) on every change.
let categories = [];
let defaultCategory = null; // one of categories, chosen when the Add dialog opens
const STAR_ICON = "M12 17.27 18.18 21l-1.64-7.03L22 9.24l-7.19-.61L12 2 9.19 8.63 2 9.24l5.46 4.73L5.82 21z";
// A tree: each category folds out to its subcategories, the folders in it on disk (read when
// opened, so always current). Which are open survives a redraw.
const FOLDER_ICON = "M10 4H4c-1.1 0-1.99.9-1.99 2L2 18c0 1.1.9 2 2 2h16c1.1 0 2-.9 2-2V8c0-1.1-.9-2-2-2h-8l-2-2z";
const openCategories = new Set();

async function showSubcategories(name, list) {
  const names = await invoke("subcategories", { category: name }).catch(() => null);
  if (names == null) {
    list.replaceChildren(element("li", "category-none", "Couldn't read its folder."));
  } else if (!names.length) {
    list.replaceChildren(element("li", "category-none", "No subcategories yet."));
  } else {
    list.replaceChildren(
      ...names.map((sub) => {
        const li = element("li", "category-sub");
        li.append(icon(FOLDER_ICON), element("span", null, sub));
        return li;
      }),
    );
  }
}

function renderCategories() {
  if (!categories.length) {
    $("category-list").replaceChildren(element("li", "category-none", "No categories yet."));
    return;
  }
  $("category-list").replaceChildren(
    ...categories.map((name) => {
      const li = element("li");
      const folder = element("details");
      const summary = element("summary");
      summary.append(icon(FOLDER_ICON), element("span", null, name));
      const subs = element("ul", "category-subs");
      subs.setAttribute("aria-label", `Subcategories of ${name}`);
      folder.append(summary, subs);
      folder.addEventListener("toggle", () => {
        if (folder.open) {
          openCategories.add(name);
          showSubcategories(name, subs);
        } else {
          openCategories.delete(name);
        }
      });
      folder.open = openCategories.has(name); // fires toggle, which fills it

      const star = element("button", "button text icon-only category-default");
      star.type = "button";
      star.append(icon(STAR_ICON));
      star.setAttribute("aria-label", `Default category: ${name}`);
      star.title = name === defaultCategory ? "The default category" : "Make this the default category";
      star.setAttribute("aria-pressed", name === defaultCategory);
      star.addEventListener("click", () => {
        defaultCategory = name === defaultCategory ? null : name;
        renderCategories();
        saveTorrentSettings();
      });

      const remove = element("button", "button text", "Remove");
      remove.type = "button";
      remove.setAttribute("aria-label", `Remove ${name}`);
      remove.addEventListener("click", () => {
        categories = categories.filter((c) => c !== name);
        if (defaultCategory === name) defaultCategory = null;
        openCategories.delete(name);
        renderCategories();
        saveTorrentSettings();
      });
      li.append(folder, star, remove);
      return li;
    }),
  );
}
function addCategory() {
  const name = $("new-category").value.trim();
  const problem = folderNameProblem(name);
  if (problem) return notify(`The category ${problem}.`);
  if (categories.some((c) => c.toLowerCase() === name.toLowerCase())) {
    return notify(`There is already a category ${name}.`);
  }
  categories = [...categories, name];
  $("new-category").value = "";
  renderCategories();
  saveTorrentSettings();
}
$("save-category").addEventListener("click", addCategory);
$("new-category").addEventListener("keydown", (event) => {
  if (event.key === "Enter") {
    event.preventDefault();
    addCategory();
  }
});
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
  // Checked first: the dialog can only be kept open before anything is awaited.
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
  if (addSettings?.categories.length) chooseCategoryFor({ name, args });
  else addTorrent({ name, args }, null, null);
});

$("category-form").addEventListener("submit", (event) => {
  const category = chosenCategory || null;
  const subcategory = (category && $("add-subcategory").value.trim()) || null;
  const problem = subcategory && folderNameProblem(subcategory);
  if (problem) {
    event.preventDefault();
    $("category-error").textContent = `The subcategory ${problem}.`;
    return;
  }
  addTorrent(addingTorrent, category, subcategory);
});
// Back to the Add dialog, which still holds the magnet link or file.
$("category-back").addEventListener("click", () => {
  $("category-dialog").close();
  $("add-dialog").showModal();
});
$("category-dialog").addEventListener("close", () => {
  addingTorrent = null; // Cancel or Escape drops the torrent
});

async function addTorrent({ name, args }, category, subcategory) {
  // The dialog has closed; the torrent shows as pending until the engine has it.
  const entry = { id: `pending-${nextPendingId++}`, name, size: 0, progress: 0, status: "pending", down: 0, up: 0, peers: 0 };
  pending.push(entry);
  renderTorrents();
  try {
    await invoke("add_torrent", { ...args, category, subcategory });
  } catch (error) {
    notify(`Couldn't add ${name}: ${error}`);
  }
  pending.splice(pending.indexOf(entry), 1);
  refreshTorrents();
}

// ---- WireGuard profiles (VPN tab) ----
// Each: { id, name, address, dns, publicKey, endpoint, keyStore: "keyring" | "file" }
let profiles = [];
let activeProfile = null; // the chosen one (settings.activeProfile), if any
let vpnMode = true; // of this run (from the status)

// Picking a profile uses it from now on: Clutch reconnects with it.
const profileDropdown = dropdown($("profile"), $("profile-options"), (id) => {
  if (id) chooseProfile(id);
});
// Shows the chosen profile; with none chosen (the one in use was deleted), "Choose a profile".
function showProfiles(settings) {
  profiles = settings.profiles;
  activeProfile = profiles.some((p) => p.id === settings.activeProfile)
    ? settings.activeProfile
    : null;
  const options = profiles.map((p) => ({ value: p.id, label: `${p.name} (${p.endpoint})` }));
  if (!options.length) options.push({ value: "", label: "No profiles: import a WireGuard config" });
  else if (!activeProfile) options.unshift({ value: "", label: "Choose a profile" });
  profileDropdown.setOptions(options);
  profileDropdown.select(activeProfile ?? "");
  updateProfileControls();
}

function updateProfileControls() {
  const none = profiles.length === 0;
  $("profile").disabled = none; // with VPN mode off, a choice is only saved
  $("open-delete-profile").disabled = !activeProfile; // deletes the one shown, the chosen one
  $("port-forwarding").disabled = !activeProfile;
  $("vpn-mode-off").hidden = vpnMode;
}

async function chooseProfile(id) {
  activeProfile = id;
  updateProfileControls();
  await callBridge("choose_vpn_profile", { profileId: id, portForwarding: $("port-forwarding").checked });
  showProfiles(await invoke("get_settings")); // drops "Choose a profile"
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
    showProfiles(settings); // the first one is chosen, and Clutch connects with it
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
  const profile = profiles.find((p) => p.id === profileDropdown.value);
  if (!profile) return;
  const where = profile.keyStore === "file" ? "the key file" : "the system keyring";
  const inUse =
    profile.id === activeProfile && vpnMode
      ? " It's in use: the VPN disconnects, and torrents stay stopped until you choose another profile."
      : "";
  $("delete-profile-text").textContent =
    `${profile.name} and its private key in ${where} will be deleted.${inUse}`;
  $("delete-profile-error").textContent = "";
  $("delete-profile-dialog").showModal();
});
$("delete-profile-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  try {
    showProfiles(await invoke("delete_profile", { id: profileDropdown.value }));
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
  $("vpn-state").textContent = status.running
    ? "Connected"
    : !vpnMode
      ? "Off"
      : status.hasProfile
        ? "Connecting…"
        : "No profile";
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
  updateProfileControls();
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

$("connection-form").addEventListener("submit", (event) => event.preventDefault()); // nothing to submit
// Port forwarding is part of the connection: changing it reconnects.
$("port-forwarding").addEventListener("change", () => {
  if (activeProfile) chooseProfile(activeProfile);
});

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
every(1000, refreshDetails); // does nothing while nothing is selected or it's collapsed
// Port forwarding finishes, retries and changes in the background.
every(2000, () => invoke("bridge_status").then(showStatus));
// Fill the VPN tab with the values from the last successful connect.
invoke("get_settings").then((settings) => {
  showProfiles(settings);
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
