// In-app updates. Only the release for macOS has them: elsewhere nothing here shows.
let updateVersion = null; // the version found
let installingUpdate = false;
let autoCheckTimer;
const HOUR = 60 * 60 * 1000;

function showUpdate(version, current) {
  updateVersion = version;
  $("open-update").hidden = !version;
  if (!version) return;
  $("open-update").title = `Clutch ${version} is available`;
  $("update-text").textContent =
    `Clutch ${version} is available. You have ${current}. ` +
    "Clutch restarts to finish, and your torrents continue afterwards.";
}

async function checkForUpdate() {
  const { version: current } = await invoke("update_settings");
  const version = await invoke("check_for_update");
  showUpdate(version, current);
  return version ? `Clutch ${version} is available.` : `Clutch ${current} is the latest version.`;
}

// At startup, then every 6 hours; sooner after a failure (e.g. the VPN wasn't connected yet).
async function autoCheckForUpdate() {
  clearTimeout(autoCheckTimer);
  const settings = await invoke("update_settings").catch(() => null);
  if (!settings?.supported || !settings.checkForUpdates || updateVersion) return;
  let wait = 6 * HOUR;
  try {
    await checkForUpdate();
  } catch (error) {
    console.error(error); // nobody asked, so no message
    wait = HOUR / 6;
  }
  clearTimeout(autoCheckTimer); // another may have started meanwhile
  autoCheckTimer = setTimeout(autoCheckForUpdate, wait);
}

$("check-update").addEventListener("click", async () => {
  $("check-update").disabled = true;
  $("update-status").textContent = "Checking…";
  try {
    $("update-status").textContent = await checkForUpdate();
    if (updateVersion) openUpdate();
  } catch (error) {
    $("update-status").textContent = "";
    notify(`Couldn't check for updates: ${error}`);
  }
  $("check-update").disabled = installingUpdate;
});
$("auto-update-check").addEventListener("change", async () => {
  const on = $("auto-update-check").checked;
  try {
    await invoke("set_check_for_updates", { on });
  } catch (error) {
    $("auto-update-check").checked = !on;
    notify(`Couldn't change the update setting: ${error}`);
    return;
  }
  if (on) autoCheckForUpdate();
  else clearTimeout(autoCheckTimer);
});
$("open-settings").addEventListener("click", async () => {
  const settings = await invoke("update_settings").catch(() => null);
  $("updates-group").hidden = !settings?.supported;
  if (!settings) return;
  $("auto-update-check").checked = settings.checkForUpdates;
  $("update-status").textContent = updateVersion
    ? `Clutch ${updateVersion} is available.`
    : `You have Clutch ${settings.version}.`;
});

function openUpdate() {
  if (!installingUpdate) $("update-error").textContent = "";
  $("update-dialog").showModal();
}
$("open-update").addEventListener("click", openUpdate);

function showInstalling(on) {
  installingUpdate = on;
  $("update-progress").hidden = !on;
  $("install-update").disabled = on;
  $("check-update").disabled = on; // it would replace the update being installed
  $("install-update").textContent = on ? "Updating…" : "Update and restart";
  $("update-later").textContent = on ? "Hide" : "Later";
}
function showUpdateProgress(percent) {
  $("update-progress").style.setProperty("--progress", `${percent}%`);
  $("update-progress").setAttribute("aria-valuenow", String(percent));
}
$("update-form").addEventListener("submit", async (event) => {
  event.preventDefault(); // stays open to show the progress
  if (installingUpdate) return;
  $("update-error").textContent = "";
  showUpdateProgress(0);
  showInstalling(true);
  const progress = new window.__TAURI__.core.Channel();
  progress.onmessage = showUpdateProgress;
  try {
    await invoke("install_update", { progress }); // ends with the restart
  } catch (error) {
    showInstalling(false);
    $("update-error").textContent = `Couldn't update: ${error}`;
    if (!$("update-dialog").open) notify($("update-error").textContent);
  }
});

autoCheckForUpdate();
