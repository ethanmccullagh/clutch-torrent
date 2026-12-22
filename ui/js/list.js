// `pending`: torrents still being added (magnet links wait for metadata from peers).
let torrents = [];
const pending = [];
// Why the list can't be shown (e.g. the engine waits for the VPN), or null.
let engineError = null;
const EMPTY_TEXT = $("empty").textContent;
let nextPendingId = 1;
// The selected torrents' ids; the toolbar acts on them. The anchor is where a Shift+click
// range starts: the last row clicked without Shift.
let selectedIds = new Set();
let selectionAnchor = null;
const singleSelected = () => (selectedIds.size === 1 ? [...selectedIds][0] : null);

// Each sort orders the list; ties go newest first. librqbit's ids are given in the order torrents
// are added, so they stand in for the time added.
const SORTS = {
  newest: { label: "Newest", compare: (a, b) => b.id - a.id },
  oldest: { label: "Oldest", compare: (a, b) => a.id - b.id },
  ratio: { label: "Ratio", compare: (a, b) => (b.ratio ?? -1) - (a.ratio ?? -1) },
  status: { label: "Status", compare: (a, b) => STATUS_ORDER.indexOf(a.status) - STATUS_ORDER.indexOf(b.status) },
  down: { label: "Download speed", compare: (a, b) => b.down - a.down },
  up: { label: "Upload speed", compare: (a, b) => b.up - a.up },
};
const STATUS_ORDER = ["downloading", "seeding", "checking", "paused", "error"];
let sortBy = localStorage.getItem("sortBy") in SORTS ? localStorage.getItem("sortBy") : "newest";
const sortedTorrents = () => [...torrents].sort((a, b) => SORTS[sortBy].compare(a, b) || b.id - a.id);

// Click: just this one (again: none). Ctrl/Cmd+click: add or take away. Shift+click: the rows
// from the anchor to this one, in the order shown.
function selectRange(id) {
  const ids = sortedTorrents().map((t) => t.id);
  const [from, to] = [ids.indexOf(selectionAnchor), ids.indexOf(id)].sort((a, b) => a - b);
  if (from >= 0) selectedIds = new Set(ids.slice(from, to + 1));
}
function choose(id, event) {
  if (event.shiftKey && selectionAnchor !== null) {
    selectRange(id);
  } else {
    if (event.ctrlKey || event.metaKey) {
      if (!selectedIds.delete(id)) selectedIds.add(id);
    } else {
      selectedIds = singleSelected() === id ? new Set() : new Set([id]);
    }
    selectionAnchor = id;
  }
  renderTorrents();
  showDetails();
  // The pressed row was just rebuilt: focus its new one, for the arrow keys.
  $("torrent-rows").querySelector(`[data-focus-key="row-${id}"]`)?.focus({ preventScroll: true });
}

// Up/Down: the next row, selected alone. With Shift: the selection grows or shrinks from the
// anchor. With Ctrl/Cmd: focus moves, the selection stays (Ctrl+Space then adds the row).
function moveByKey(id, step, event) {
  const ids = sortedTorrents().map((t) => t.id);
  const next = ids[ids.indexOf(id) + step];
  if (next === undefined) return;
  if (event.shiftKey) {
    if (selectionAnchor === null || !selectedIds.size) selectionAnchor = id;
    selectRange(next);
  } else if (!(event.ctrlKey || event.metaKey)) {
    selectedIds = new Set([next]);
    selectionAnchor = next;
  }
  renderTorrents();
  showDetails();
  $("torrent-rows").querySelector(`[data-focus-key="row-${next}"]`)?.focus();
}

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
  for (const t of [...sortedTorrents(), ...pending]) {
    const tr = document.createElement("tr");
    if (t.status !== "pending") {
      tr.tabIndex = 0;
      tr.dataset.focusKey = `row-${t.id}`;
      tr.setAttribute("aria-selected", selectedIds.has(t.id));
      // On press, not click: a click needs the same element under press and release, and the
      // rows are rebuilt every second, so quick clicks were often lost.
      tr.addEventListener("pointerdown", (event) => event.button === 0 && choose(t.id, event));
      tr.addEventListener("mousedown", (event) => event.shiftKey && event.preventDefault()); // no text selection
      tr.addEventListener("keydown", (event) => {
        if (event.target !== tr) return;
        const step = { ArrowUp: -1, ArrowDown: 1 }[event.key];
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          choose(t.id, event);
        } else if (step) {
          event.preventDefault(); // not a scroll: focus() scrolls the row into view
          moveByKey(t.id, step, event);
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
    if (lead) state.append(lead, element("span", "meta-peers", t.peers), ` peer${t.peers === 1 ? "" : "s"}`);
    else state.textContent = sentence;
    if (t.error) state.title = t.error;
    status.append(state);
    if (["downloading", "seeding", "paused"].includes(t.status)) {
      const swarm = element("span", "meta-swarm");
      swarm.append("S: ", element("span", "meta-seeds", t.seeds ?? "–"), " L: ", element("span", "meta-leeches", t.leeches ?? "–"));
      status.append(swarm);
    }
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
  const list = $("torrent-list");
  $("status-bar").style.setProperty("--list-scrollbar", `${list.offsetWidth - list.clientWidth}px`);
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
  const gone = [...selectedIds].filter((id) => !torrents.some((t) => t.id === id)); // removed
  if (gone.length) {
    for (const id of gone) selectedIds.delete(id);
    showDetails();
  }
  renderTorrents();
}
// Ctrl/Cmd+A on the list selects every torrent.
$("torrent-rows").addEventListener("keydown", (event) => {
  if ((event.ctrlKey || event.metaKey) && event.key === "a") {
    event.preventDefault();
    selectedIds = new Set(torrents.map((t) => t.id));
    renderTorrents();
    showDetails();
  }
});
// A press on the list's empty space, below the torrents, unselects them all (not on its scrollbar).
$("torrent-list").addEventListener("pointerdown", (event) => {
  const list = event.currentTarget;
  if (event.button !== 0 || event.target.closest("tr") || event.offsetX >= list.clientWidth) return;
  if (!selectedIds.size) return;
  selectedIds = new Set();
  selectionAnchor = null;
  renderTorrents();
  showDetails();
});
