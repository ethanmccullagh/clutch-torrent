// In a block: classic scripts share one global scope, and js/list.js declares `torrents` too.
{
const params = new URLSearchParams(location.search);
window.__CLUTCH_THEME__ = params.get("theme") === "light" ? "light" : "dark";

// Before js/details.js reads it.
if (params.has("collapsed")) localStorage.setItem("detailsCollapsed", "true");
const GB = 2 ** 30;
const MB = 2 ** 20;
const torrents = params.has("empty")
  ? []
  : [
      { id: 1, name: "ubuntu-24.04-desktop-amd64.iso", size: 3.12 * GB, progress: 0.7057, status: "downloading", error: null, down: 10.26 * MB, up: 48 * 1024, peers: 56, connectedSeeds: 40, seeds: 310, leeches: 24, uploaded: 120 * MB, ratio: 0.04, largestFile: "ubuntu-24.04-desktop-amd64.iso" },
      { id: 2, name: "caltech-cs124-operating-systems", size: 808 * MB, progress: 0.2561, status: "downloading", error: null, down: 1047000, up: 0, peers: 256, connectedSeeds: 128, seeds: 9999, leeches: 9999, uploaded: 0, ratio: 0, largestFile: "lectures/os-intro.pdf" },
      { id: 3, name: "dnscensus2013-a-very-long-torrent-name-that-should-be-cut-off-with-an-ellipsis", size: 15.64 * GB, progress: 0.0783, status: "paused", error: null, down: 0, up: 0, peers: 0, connectedSeeds: 0, seeds: null, leeches: null, uploaded: 0, ratio: 0 },
      { id: 4, name: "Big_Buck_Bunny_1080p", size: 2.1 * GB, progress: 0.42, status: "checking", error: null, down: 0, up: 0, peers: 0, seeds: 12, leeches: 2, uploaded: 0, ratio: 0, largestFile: "Big_Buck_Bunny_1080p.mkv" },
      { id: 5, name: "The_Road_To_Greatness", size: 13.8 * MB, progress: 1, status: "seeding", error: null, down: 0, up: 2048, peers: 1, connectedSeeds: 0, seeds: 2, leeches: 1, uploaded: 6 * MB, ratio: 0.43, largestFile: "01 Intro.flac" },
      { id: 6, name: "broken-torrent", size: 700 * MB, progress: 0.4, status: "error", error: "No space left on device while writing piece 1234 to disk", down: 0, up: 0, peers: 0, seeds: null, leeches: null, uploaded: 0, ratio: 0 },
    ];

const settings = {
  vpnMode: true, proxyPort: 1080,
  portForwarding: true, profiles: [{ id: "p1", name: "Example", endpoint: "198.51.100.7:51820" }],
  activeProfile: "p1", downloadFolder: "/home/user/Downloads", defaultDownloadFolder: "/home/user/Downloads",
  categories: ["Movies", "TV Shows"], defaultCategory: null, smartSorting: true,
  startWhenAdded: true, downloadLimit: null, uploadLimit: null, maxPeers: 128, useDht: true, ratioLimit: null,
};

const off = params.has("off");
const status = {
  running: !off, vpnMode: true, connection: off ? "disconnected" : "online",
  connectionReason: off ? "the VPN is disconnected" : "peers connect in through the forwarded port",
  dhtNodes: off ? 0 : 312, publicTcpPort: off ? null : 51413, publicUdpPort: off ? null : 51413,
  incomingConnections: off ? null : 7, vpnError: null, proxyError: null, forwardingError: null, settingsError: null,
  hasProfile: true,
};

function details(id) {
  const t = torrents.find((t) => t.id === id);
  return {
    name: t.name, status: t.status, error: t.error, category: "Movies", folder: "/home/user/Downloads/Movies",
    infoHash: "c9e15763f722f23e98a29decdfae341b98d53056", size: t.size, done: t.size * t.progress,
    downloaded: t.size * t.progress, uploaded: t.uploaded, ratio: t.ratio, down: t.down, up: t.up,
    timeRemaining: t.status === "downloading" ? "1m 30s" : null, pieceTimeMs: 850,
    peers: { connected: t.peers, seen: t.peers + 4, connecting: 2 },
    trackers: [
      { url: "udp://tracker.example.org:6969/announce", state: "Working", seeds: t.seeds, leeches: t.leeches, completed: 1200, nextAnnounce: 1500, message: null },
      { url: "https://tracker.example.net/announce", state: "Error", seeds: null, leeches: null, completed: null, nextAnnounce: 600, message: "connection timed out" },
    ],
    files: [
      { name: `${t.name}/part-1`, size: t.size * 0.6, done: t.size * 0.6 * t.progress },
      { name: `${t.name}/part-2`, size: t.size * 0.4, done: t.size * 0.4 * t.progress },
    ],
  };
}

const commands = {
  list_torrents: () => {
    if (off) throw "Torrents are off until the VPN connects.";
    if (!window.mockOpened) {
      window.mockOpened = true;
      setTimeout(() => {
        // Rows select on press (js/list.js), not click.
        const press = (el, shiftKey) => el?.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, shiftKey }));
        if (params.has("select") || params.has("remove")) press(document.querySelector("#torrent-rows tr"));
        if (params.has("multi")) {
          const rows = document.querySelectorAll("#torrent-rows tr");
          press(rows[0]);
          press(rows[2], true);
        }
        if (params.has("sort")) document.getElementById("sort").click();
        if (params.has("remove")) document.getElementById("remove-torrent").click();
        if (params.has("settings")) document.getElementById("open-settings").click();
        // Once the page shows (opening it selects General first), switch to the tab asked for.
        const view = document.getElementById("settings-view");
        if (params.get("tab"))
          new MutationObserver((_, observer) => {
            if (view.hidden) return;
            observer.disconnect();
            document.getElementById(`tab-${params.get("tab")}`)?.click();
          }).observe(view, { attributes: true });
        if (params.has("add")) document.getElementById("open-add").click();
      }, 0);
    }
    return torrents;
  },
  torrent_details: ({ id }) => details(id),
  bridge_status: () => status,
  get_settings: () => settings,
  choose_vpn_profile: ({ profileId, portForwarding }) => {
    Object.assign(settings, { activeProfile: profileId, portForwarding });
    return status;
  },
  subcategories: () => ["Dune", "Arrival"],
  set_theme: () => null,
  update_settings: () => ({ supported: !params.has("noupdates"), version: "0.5.0", checkForUpdates: true }),
  set_check_for_updates: () => null,
  check_for_update: () => (params.has("update") ? "0.6.0" : null),
  install_update: async ({ progress }) => {
    for (let percent = 0; percent <= 100; percent += 5) {
      progress.onmessage(percent);
      await new Promise((done) => setTimeout(done, 100));
    }
    throw "there is nothing to restart in the mockup";
  },
  set_paused: () => null,
  // ?magnet: the mockup opens as if launched from a magnet link.
  take_magnet_links: () => (params.has("magnet") ? [params.get("magnet") || "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Example"] : []),
  magnet_handler: () => ({ clutch: false, name: "qBittorrent" }),
  make_magnet_default: () => true,
  remove_torrent: ({ ids }) => {
    for (const id of ids) torrents.splice(torrents.findIndex((t) => t.id === id), 1);
  },
};

window.__TAURI__ = {
  event: { listen: async () => () => {} },
  core: {
    Channel: class {},
    invoke: async (command, args) => {
      if (!commands[command]) throw `${command} isn't available in the mockup`;
      return commands[command](args ?? {});
    },
  },
};

// Auto-reload (served by tools/ui-mock/serve.py): poll each file's X-Mtime once a second. A new
// stylesheet is swapped in place, keeping the page's state; any other change reloads the page.
const seen = {};
async function poll() {
  const assets = [...document.querySelectorAll('link[rel="stylesheet"], script[src]')].map(
    (e) => (e.getAttribute("href") ?? e.getAttribute("src")).split("?")[0],
  );
  for (const file of ["index.html", ...assets]) {
    const mtime = await fetch(file, { method: "HEAD", cache: "no-store" })
      .then((r) => r.headers.get("X-Mtime"))
      .catch(() => null); // server stopped: keep the page, try again
    if (mtime == null) continue;
    if (seen[file] && seen[file] !== mtime) {
      if (!file.endsWith(".css")) return location.reload();
      document.querySelector(`link[href^="${file}"]`).href = `${file}?${mtime}`;
    }
    seen[file] = mtime;
  }
  setTimeout(poll, 1000);
}
if (location.protocol.startsWith("http")) poll();
}
