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
// option is its aria-activedescendant. `onPick(value)`: when the user chooses one. A button that
// isn't a field (`.dropdown-button`), like the sort menu's, gets a list as wide as its options,
// right-aligned under it.
function dropdown(button, list, onPick) {
  const field = button.classList.contains("dropdown-button");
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
    list.style.width = field ? `${at.width}px` : "";
    list.style.left = `${field ? at.left : at.right - list.offsetWidth}px`;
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

function detailsRows(rows) {
  const dl = element("dl");
  for (const [label, value] of rows) {
    const dd = element("dd");
    dd.append(value instanceof Node ? value : String(value));
    dl.append(element("dt", null, label), dd);
  }
  return dl;
}

// Each item: a name and lines of info (element or [text, className]).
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
  $("details-name").title = d.name;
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

  // Every tab is refilled every second; keep each one's scroll position.
  const panels = [...$("details-body").querySelectorAll('[role="tabpanel"]')];
  const scrolls = panels.map((panel) => panel.scrollTop);
  $("details-general").replaceChildren(detailsRows(general));
  $("details-transfer").replaceChildren(detailsRows(transfer));
  $("details-peers").replaceChildren(detailsRows(peers));
  $("details-trackers").replaceChildren(...detailsList(trackers, "None: peers come from the DHT."));
  $("details-files").replaceChildren(...detailsList(files, "Not known until the metadata arrives."));
  $("details-tab-trackers").textContent = `Trackers (${d.trackers.length})`;
  $("details-tab-files").textContent = `Files (${d.files.length})`;
  panels.forEach((panel, i) => (panel.scrollTop = scrolls[i]));
}

// Instead of the tabs: why there's nothing to show.
function showDetailsMessage(title, message) {
  $("details-name").textContent = title;
  $("details-name").title = title;
  $("details-message").textContent = message;
  $("details-message").hidden = false;
  $("details-body").hidden = true;
}

async function refreshDetails() {
  if (!selectedIds.size) return;
  const id = singleSelected();
  if (detailsCollapsed) {
    // The banner shows only the name, which the list already has.
    const name = id === null ? `${selectedIds.size} torrents selected` : (selectedTorrents()[0]?.name ?? "");
    $("details-name").textContent = name;
    $("details-name").title = name;
    return;
  }
  if (id === null) {
    showDetailsMessage(`${selectedIds.size} torrents selected`, "Select one torrent to see its details.");
    return;
  }
  try {
    const details = await invoke("torrent_details", { id });
    if (id === singleSelected()) renderDetails(details); // not a stale answer
  } catch (error) {
    if (id === singleSelected()) showDetailsMessage("Details", String(error));
  }
}

function showDetails() {
  $("details").hidden = !selectedIds.size;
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

// The panel's height, dragged by its top edge; css/details.css keeps it within the window.
function setDetailsHeight(px) {
  px = Math.round(Math.max(112, Math.min(px, $("torrents-view").clientHeight - 64))); // the CSS's 7rem and 4rem
  $("details").style.setProperty("--details-height", `${px}px`);
  localStorage.setItem("detailsHeight", px);
}
// Not clamped to this window: a taller one later gets the saved height back.
const savedHeight = localStorage.getItem("detailsHeight");
if (savedHeight) $("details").style.setProperty("--details-height", `${Number(savedHeight)}px`);
const resizer = $("details-resize");
resizer.addEventListener("pointerdown", (event) => {
  event.preventDefault(); // no text selection while dragging
  resizer.setPointerCapture(event.pointerId);
});
resizer.addEventListener("pointermove", (event) => {
  if (resizer.hasPointerCapture(event.pointerId))
    setDetailsHeight($("details").getBoundingClientRect().bottom - event.clientY);
});
resizer.addEventListener("keydown", (event) => {
  const step = { ArrowUp: 24, ArrowDown: -24 }[event.key];
  if (!step) return;
  event.preventDefault();
  setDetailsHeight($("details").offsetHeight + step);
});
showDetails();
