const STARTABLE = ["paused", "error"];
const STOPPABLE = ["checking", "downloading", "seeding"];
const selectedTorrents = () => torrents.filter((t) => selectedIds.has(t.id));

function updateToolbar() {
  const statuses = selectedTorrents().map((t) => t.status);
  // One button: Stop while any selected torrent runs, otherwise Start (disabled if none can).
  const stoppable = statuses.some((s) => STOPPABLE.includes(s));
  const startStop = $("start-stop");
  startStop.disabled = !stoppable && !statuses.some((s) => STARTABLE.includes(s));
  startStop.title = stoppable ? "Stop" : "Start";
  startStop.setAttribute("aria-label", startStop.title);
  $("icon-start").toggleAttribute("hidden", stoppable); // SVG elements have no .hidden
  $("icon-stop").toggleAttribute("hidden", !stoppable);
  $("remove-torrent").disabled = !statuses.length;
}

// "ubuntu.iso" for one torrent, "3 torrents" for several.
const describe = (list) => (list.length === 1 ? list[0].name : `${list.length} torrents`);

async function setPaused(paused) {
  const affected = selectedTorrents().filter((t) => (paused ? STOPPABLE : STARTABLE).includes(t.status));
  if (!affected.length) return;
  try {
    await invoke("set_paused", { ids: affected.map((t) => t.id), paused });
  } catch (error) {
    notify(`Couldn't ${paused ? "stop" : "start"} ${describe(affected)}: ${error}`);
  }
  refreshTorrents();
}
$("start-stop").addEventListener("click", () =>
  setPaused(selectedTorrents().some((t) => STOPPABLE.includes(t.status))),
);
let removing = [];
function removeText() {
  const one = removing.length === 1;
  const what = describe(removing);
  $("remove-torrent-text").textContent = $("remove-torrent-files").checked
    ? `${what} will be removed, and ${one ? "its" : "their"} downloaded files deleted for good (not moved to the trash).`
    : `${what} will be removed from the list. ${one ? "Its" : "Their"} downloaded files stay where they are.`;
}
$("remove-torrent").addEventListener("click", () => {
  removing = selectedTorrents();
  if (!removing.length) return;
  $("remove-torrent-title").textContent = removing.length === 1 ? "Remove torrent?" : `Remove ${removing.length} torrents?`;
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
      ids: removing.map((t) => t.id),
      deleteFiles: $("remove-torrent-files").checked,
    });
    $("remove-torrent-dialog").close();
  } catch (error) {
    $("remove-torrent-error").textContent = String(error);
  }
  refreshTorrents();
});
