// The sort menu in the app bar ("Newest ▾"): the order of the torrent list (`SORTS` in js/list.js), remembered.
const sortDropdown = dropdown($("sort"), $("sort-options"), (value) => {
  sortBy = value;
  localStorage.setItem("sortBy", value);
  showSort();
  renderTorrents();
});
function showSort() {
  $("sort").title = `Sort: ${SORTS[sortBy].label}`;
  $("sort").setAttribute("aria-label", $("sort").title);
}
sortDropdown.setOptions(Object.entries(SORTS).map(([value, sort]) => ({ value, label: sort.label })));
sortDropdown.select(sortBy);
showSort();
