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
