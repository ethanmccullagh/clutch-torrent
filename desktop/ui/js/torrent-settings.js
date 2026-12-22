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
