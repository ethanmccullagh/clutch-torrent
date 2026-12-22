// ---- Connection (the VPN bridge) ----
const CONNECTION_LABELS = {
  online: "Online",
  firewalled: "Firewalled",
  disconnected: "Disconnected",
  unknown: "Unknown",
};

let shownVpnError = null;

function showStatus(status) {
  incomingConnections = status.incomingConnections ?? null;
  if (status.vpnError !== shownVpnError) {
    shownVpnError = status.vpnError;
    if (shownVpnError) notify(shownVpnError);
  }
  vpnMode = status.vpnMode;
  const globe = $("connection");
  globe.dataset.state = status.connection;
  globe.title = `${CONNECTION_LABELS[status.connection]}: ${status.connectionReason}`;
  globe.setAttribute("aria-label", `Connection: ${globe.title}`);
  $("dht-nodes").textContent = status.dhtNodes ?? "off";
  $("vpn-state").textContent = status.running
    ? "Connected"
    : !vpnMode
      ? "Off"
      : status.hasProfile
        ? "Connecting…"
        : "No profile";
  $("vpn-icon").classList.toggle("on", status.running);
  $("vpn-icon").classList.toggle("off", !vpnMode);
  // Forwarded port, after the VPN state: only while connected with port forwarding on (granted,
  // or retrying with the reason in the tooltip).
  const granted = status.publicTcpPort != null;
  $("forwarded").hidden = !status.running || (!granted && !status.forwardingError);
  $("public-port").textContent = !granted
    ? "retrying…"
    : status.publicTcpPort === status.publicUdpPort
      ? String(status.publicTcpPort)
      : `TCP ${status.publicTcpPort}, UDP ${status.publicUdpPort}`;
  $("forwarded").title = status.forwardingError ? `Retrying: ${status.forwardingError}` : "";
  updateProfileControls();
}

async function callBridge(command, args) {
  $("connection-error").textContent = "";
  try {
    showStatus(await invoke(command, args));
  } catch (error) {
    $("connection-error").textContent = String(error);
    updateProfileControls();
  }
}

$("connection-form").addEventListener("submit", (event) => event.preventDefault()); // nothing to submit
// Port forwarding is part of the connection: changing it reconnects.
$("port-forwarding").addEventListener("change", () => {
  if (activeProfile) chooseProfile(activeProfile);
});

// Run `task` `ms` after the last run finished, so calls held up by a connect or an engine
// restart don't pile up and then all return at once.
function every(ms, task) {
  setTimeout(async () => {
    try {
      await task();
    } catch (error) {
      console.error(error); // the next run tries again
    }
    every(ms, task);
  }, ms);
}

refreshTorrents().then(() => every(1000, refreshTorrents));
every(1000, refreshDetails); // does nothing while nothing is selected or it's collapsed
// Port forwarding finishes, retries and changes in the background.
every(2000, () => invoke("bridge_status").then(showStatus));
// Fill the VPN tab with the values from the last successful connect.
invoke("get_settings").then((settings) => {
  showProfiles(settings);
  $("port-forwarding").checked = settings.portForwarding;
}, () => {}); // settings can't be read: bridge_status says so below
// Waits until the startup auto-connect has finished.
invoke("bridge_status").then((status) => {
  showStatus(status);
  if (status.settingsError) {
    notify(`Torrents are off: ${status.settingsError}. Fix the file, then restart Clutch.`);
    return;
  }
  if (status.proxyError) {
    notify(`The torrent engine is off: ${status.proxyError}. Choose another proxy port in the VPN tab in Settings, then restart Clutch.`);
  }
});
