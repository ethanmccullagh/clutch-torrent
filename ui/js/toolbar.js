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
let removing = null;
function removeText() {
  $("remove-torrent-text").textContent = $("remove-torrent-files").checked
    ? `${removing.name} will be removed, and its downloaded files deleted for good (not moved to the trash).`
    : `${removing.name} will be removed from the list. Its downloaded files stay where they are.`;
}
$("remove-torrent").addEventListener("click", () => {
  removing = selectedTorrent();
  if (!removing) return;
  $("remove-torrent-files").checked = false;
  $("remove-torrent-error").textContent = "";
  removeText();
  $("remove-torrent-dialog").showModal();
});
$("remove-torrent-files").addEventListener("change", removeText);
$("remove-torrent-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  try {
    await invoke("remove_torrent", {
      id: removing.id,
      deleteFiles: $("remove-torrent-files").checked,
    });
    $("remove-torrent-dialog").close();
  } catch (error) {
    $("remove-torrent-error").textContent = String(error);
  }
  refreshTorrents();
});
