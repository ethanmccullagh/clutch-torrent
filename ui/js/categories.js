// For the Add dialog's "Saved in" line.
let addFolder = null;

// The engine checks the same.
function folderNameProblem(name) {
  if (!name) return "can't be empty";
  if (name.length > 100) return "is longer than 100 characters";
  if (/[/\\:*?"<>|\x00-\x1f\x7f]/.test(name)) return `can't contain / \\ : * ? " < > |`;
  if (name.startsWith(".") || name.endsWith(".")) return "can't start or end with a dot";
  return null;
}

function showAddFolder() {
  const category = chosenCategory;
  const subcategory = $("add-subcategory").value.trim();
  $("add-folder").hidden = !addFolder;
  if (!addFolder) return;
  const sep = addFolder.includes("\\") ? "\\" : "/";
  const folder = [addFolder, category, subcategory].filter(Boolean).join(sep);
  $("add-folder").textContent = folder;
}

$("open-add").addEventListener("click", () => openAdd());
// `magnet`: a link opened from the OS, filled in for the user to confirm.
async function openAdd(magnet = "") {
  $("add-form").reset();
  $("magnet").value = magnet;
  $("add-error").textContent = "";
  addSettings = null;
  $("add-submit").textContent = "Add";
  $("add-dialog").showModal();
  addSettings = await invoke("get_settings").catch(() => null); // none: no categories offered
  if (addSettings?.categories.length) $("add-submit").textContent = "Next";
}

// Magnet links opened from the OS (src/magnet.rs), one Add dialog after another.
const openedLinks = [];
function addNextLink() {
  if (!openedLinks.length || $("add-dialog").open || $("category-dialog").open) return;
  openAdd(openedLinks.shift());
}
async function takeOpenedLinks() {
  openedLinks.push(...(await invoke("take_magnet_links").catch(() => [])));
  addNextLink();
}
window.__TAURI__.event.listen("magnet-links", takeOpenedLinks);
takeOpenedLinks(); // links that came before the page
$("add-dialog").addEventListener("close", addNextLink); // after a category step opened, it's open
$("category-dialog").addEventListener("close", addNextLink);
let addSettings = null; // read when the Add dialog opens
let addingTorrent = null; // { name, args }: chosen in the Add dialog, waiting for a category

function chooseCategoryFor(torrent) {
  addingTorrent = torrent;
  smartSorting = addSettings.smartSorting;
  suggestedSubcategory = smartSorting ? plainTitle(torrent.name) : "";
  subcategoryEdited = false;
  $("category-form").reset();
  $("category-error").textContent = "";
  $("category-torrent").textContent = torrent.name;
  $("subcategory-options").replaceChildren();
  addFolder = addSettings.downloadFolder ?? addSettings.defaultDownloadFolder;
  categoryChosen = false;
  const picked = categoryFor(mediaKind(torrent.name, null));
  setCategoryOptions(addSettings.categories, picked ?? addSettings.defaultCategory ?? "");
  $("category-dialog").showModal();
  showPreview(torrent);
}

// Add doesn't wait for the files.
async function showPreview(torrent) {
  // Messages go in the box, which has a fixed height: the dialog doesn't resize when files arrive.
  const say = (text) => $("preview-files").replaceChildren(element("p", "preview-message", text));
  $("preview-summary").textContent = "Files";
  say(torrent.args.magnet ? "Getting the file list from peers…" : "Reading the file list…");
  let preview;
  try {
    preview = await invoke("preview_torrent", torrent.args);
  } catch (error) {
    if (addingTorrent === torrent) say(`No file list: ${error}`);
    return;
  }
  if (addingTorrent !== torrent) return; // closed, or another torrent, meanwhile
  const { name, files } = preview;
  if (name) {
    $("category-torrent").textContent = name;
    if (smartSorting) suggestedSubcategory = plainTitle(name); // the real name, if the magnet link had none
    suggestSubcategory();
  }
  // The files can tell a show from a movie where the name couldn't.
  const picked = categoryFor(mediaKind(name || torrent.name, files));
  if (picked && !categoryChosen && picked !== chosenCategory) chooseCategory(picked);
  const size = files.reduce((sum, f) => sum + f.size, 0);
  $("preview-summary").textContent = `${files.length} ${files.length === 1 ? "file" : "files"}, ${formatBytes(size)}`;
  $("preview-files").replaceChildren(fileTree(files));
}

// A file tree from paths in the torrent ("Subs/English.srt"): each folder once, then what's in it
// indented below; folders before files.
const FILE_ICONS = {
  video: "M18 4l2 4h-3l-2-4h-2l2 4h-3l-2-4H8l2 4H7L5 4H4c-1.1 0-1.99.9-1.99 2L2 18c0 1.1.9 2 2 2h16c1.1 0 2-.9 2-2V4h-4z",
  audio: "M12 3v10.55c-.59-.34-1.27-.55-2-.55-2.21 0-4 1.79-4 4s1.79 4 4 4 4-1.79 4-4V7h4V3h-6z",
  disc: "M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2zm0 14.5c-2.49 0-4.5-2.01-4.5-4.5S9.51 7.5 12 7.5s4.5 2.01 4.5 4.5-2.01 4.5-4.5 4.5zm0-5.5c-.55 0-1 .45-1 1s.45 1 1 1 1-.45 1-1-.45-1-1-1z",
  book: "M18 2H6c-1.1 0-2 .9-2 2v16c0 1.1.9 2 2 2h12c1.1 0 2-.9 2-2V4c0-1.1-.9-2-2-2zM6 4h5v8l-2.5-1.5L6 12V4z",
  text: "M14 2H6c-1.1 0-1.99.9-1.99 2L4 20c0 1.1.89 2 1.99 2H18c1.1 0 2-.9 2-2V8l-6-6zm2 16H8v-2h8v2zm0-4H8v-2h8v2zm-3-5V3.5L18.5 9H13z",
  other: "M6 2c-1.1 0-1.99.9-1.99 2L4 20c0 1.1.89 2 1.99 2H18c1.1 0 2-.9 2-2V8l-6-6H6zm7 7V3.5L18.5 9H13z",
};
const VIDEO = /\.(mkv|mp4|m4v|avi|mov|wmv|webm|mpe?g|ts|flv)$/i;
const AUDIO = /\.(flac|mp3|m4a|aac|ogg|opus|wav|alac|ape|wv)$/i;
const DISC = /\.(iso|img|dmg|nrg|mdf)$/i;
const BOOK = /\.(epub|mobi|azw3?|pdf|djvu|fb2|cbz|cbr)$/i;
const TEXT = /\.(txt|nfo|md|log|srt|sub|ass|ssa|vtt)$/i;
const FILE_KINDS = { video: VIDEO, audio: AUDIO, disc: DISC, book: BOOK, text: TEXT };
// A key of FILE_ICONS.
const fileKind = (name) => Object.keys(FILE_KINDS).find((k) => FILE_KINDS[k].test(name ?? "")) ?? "other";
console.assert(fileKind("a/b.ISO") === "disc" && fileKind("x.epub") === "book" && fileKind(null) === "other");

function fileTree(files) {
  const root = { folders: new Map(), files: [] };
  for (const f of files) {
    const parts = f.name.split(/[\\/]/);
    let node = root;
    for (const folder of parts.slice(0, -1)) {
      if (!node.folders.has(folder)) node.folders.set(folder, { folders: new Map(), files: [] });
      node = node.folders.get(folder);
    }
    node.files.push({ ...f, base: parts.at(-1) });
  }
  const ul = element("ul", "file-tree");
  const row = (d, name, depth, title) => {
    const li = element("li");
    li.style.setProperty("--depth", depth); // CSSOM: allowed by the CSP, unlike style=
    li.append(icon(d), element("span", null, name));
    li.title = title; // the name may be cut short
    ul.append(li);
  };
  const add = (node, depth) => {
    for (const [name, folder] of node.folders) {
      row(FOLDER_ICON, name, depth, name);
      add(folder, depth + 1);
    }
    for (const f of node.files) {
      row(FILE_ICONS[fileKind(f.base)], f.base, depth, `${f.name} (${formatBytes(f.size)})`);
    }
  };
  add(root, 0);
  return ul;
}

// "" is no category.
let chosenCategory = "";
const optionLabel = (value) => value || "No category";
const categoryDropdown = dropdown($("add-category"), $("add-category-options"), (value) => {
  categoryChosen = true;
  chooseCategory(value);
});

function setCategoryOptions(names, chosen) {
  categoryDropdown.setOptions([...names, ""].map((value) => ({ value, label: optionLabel(value) })));
  chosenCategory = null; // so choosing fetches its subcategories
  chooseCategory(chosen);
}

async function chooseCategory(category) {
  const changed = category !== chosenCategory;
  chosenCategory = category;
  categoryDropdown.select(category);
  $("add-subcategory").disabled = !category;
  if (!category) $("add-subcategory").value = "";
  suggestSubcategory();
  if (!changed) return;
  $("subcategory-options").replaceChildren();
  if (!category) return;
  const names = await invoke("subcategories", { category }).catch(() => []);
  if (chosenCategory !== category) return; // changed meanwhile
  $("subcategory-options").replaceChildren(...names.map((name) => new Option(name)));
  suggestSubcategory(); // an existing folder's spelling
}

// The subcategory box starts filled with the torrent's plain title, until the user types in it.
let suggestedSubcategory = "";
let subcategoryEdited = false;
function suggestSubcategory() {
  if (chosenCategory && !subcategoryEdited) {
    // An existing folder by that name (in any case) keeps its spelling: one folder, not two.
    const lower = suggestedSubcategory.toLowerCase();
    const existing = [...$("subcategory-options").options].find((o) => o.value.toLowerCase() === lower);
    $("add-subcategory").value = existing?.value ?? suggestedSubcategory;
  }
  showAddFolder();
}

// Smart Sorting: what a torrent is, from its name and, once known, its files (paths). Release
// names follow conventions: S01E02 or "Season 1" for shows, a year for movies, the repacker for
// games. Anything else (an ISO, software, books) is misc.
const EPISODE = /\b(S\d{1,2}E\d{1,3}|\d{1,2}x\d{2}|E\d{2,3})\b/i;
function mediaKind(name, files) {
  const words = name.replace(/[._]+/g, " ");
  const known = files ?? [];
  const count = (re) => known.filter((f) => re.test(f.name)).length;
  if (/\b(S\d{1,2}(E\d{1,3})?|Season \d+|\d{1,2}x\d{2}|Complete Series)\b/i.test(words)) return "show";
  if (known.filter((f) => VIDEO.test(f.name) && EPISODE.test(f.name.replace(/[._]+/g, " "))).length >= 2) {
    return "show";
  }
  if (count(AUDIO) > known.length / 2 || /\b(flac|mp3|\d{3} ?kbps|discography|album|lossless)\b/i.test(words)) {
    return "music";
  }
  if (
    /\b(fitgirl|dodi|elamigos|gog|codex|plaza|skidrow|reloaded|empress|tenoke|flt|rune|razor1911|cpy|repack|steamrip)\b/i.test(words) ||
    count(/(^|\/)setup\.exe$/i) > 0
  ) {
    return "game";
  }
  const looksLikeMovie = /\b(19|20)\d{2}\b|\b(480|576|720|1080|2160)[pi]\b/i.test(words);
  if (looksLikeMovie && (!files || count(VIDEO) > 0)) return "movie";
  return "misc";
}

const KIND_CATEGORY = {
  show: /\b(tv|shows?|series)\b/i,
  movie: /\b(movies?|films?|cinema)\b/i,
  music: /\b(music|audio|songs?)\b/i,
  game: /\b(games?|gaming)\b/i,
  misc: /\b(misc\w*|other|everything else)\b/i,
};
function categoryFor(kind) {
  if (!smartSorting) return null;
  return addSettings?.categories.find((c) => KIND_CATEGORY[kind].test(c)) ?? null;
}
let smartSorting = true; // of the open dialog (settings.json smartSorting)
let categoryChosen = false; // by the user, in this dialog: the files don't change it then

// "Clayface (2026) [1080p]" → "Clayface", "Game.of.Thrones.S01E01.720p.WEB" → "Game of Thrones":
// the title before the release details. "" if nothing usable is left.
function plainTitle(name) {
  let title = name.replace(/^\s*\[[^\]]*\]\s*/, ""); // a leading [Group]
  if (!/\s/.test(title)) title = title.replace(/[._]+/g, " "); // dots or underscores as spaces
  title = title.replace(/_+/g, " ");
  const details = [
    /[[({]/, // anything bracketed
    /\b(S\d{1,2}(E\d{1,3})?|Season \d+|\d{1,2}x\d{2})\b/i, // S01E02, Season 1, 1x02
    /\b((480|576|720|1080|2160)[pi]|4k|uhd)\b/i,
    /\b(blu-?ray|bdrip|brrip|web-?dl|web-?rip|web|hdtv|dvd(rip|scr)?|hdrip|cam|x26[45]|h ?26[45]|hevc|avc|xvid|divx|aac|ac3|dts|remux|complete|extended|unrated|proper|repack|limited|multi|internal)\b/i,
  ];
  let end = title.length;
  for (const re of details) {
    const at = re.exec(title)?.index;
    if (at > 0) end = Math.min(end, at); // never the whole name
  }
  // A year: the last one before the details, so "Blade Runner 2049 2017" keeps 2049.
  const years = [...title.slice(0, end).matchAll(/\b(19|20)\d{2}\b/g)].filter((m) => m.index > 0);
  if (years.length) end = years.at(-1).index;
  title = title
    .slice(0, end)
    .replace(/[\\/:*?"<>|]/g, " ")
    .replace(/\s+/g, " ")
    .replace(/^[\s.\-–]+|[\s.,\-–([{]+$/g, "");
  return folderNameProblem(title) ? "" : title;
}

$("add-subcategory").addEventListener("input", () => {
  subcategoryEdited = true;
  showAddFolder();
});
