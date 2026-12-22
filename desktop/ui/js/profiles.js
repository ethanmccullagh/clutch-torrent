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
