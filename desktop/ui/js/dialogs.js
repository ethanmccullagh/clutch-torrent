// ---- Snackbar: messages that outlive a dialog, e.g. an add that failed later ----
let snackbarTimer;
function notify(message) {
  $("snackbar").textContent = message;
  $("snackbar").hidden = false;
  clearTimeout(snackbarTimer);
  snackbarTimer = setTimeout(() => ($("snackbar").hidden = true), 10000);
}
$("snackbar").addEventListener("click", () => ($("snackbar").hidden = true));

// ---- Dialogs ----
for (const button of document.querySelectorAll("[data-close]")) {
  button.addEventListener("click", () => button.closest("dialog").close());
}
