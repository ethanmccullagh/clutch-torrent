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
