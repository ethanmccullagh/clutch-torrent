<p align="center">
  <img src="desktop/ui/icons/clutch-logo.svg" alt="Clutch logo" width="128" height="128">
</p>

<h1 align="center">Clutch</h1>

<p align="center">A torrent client with its own built-in VPN connection.</p>

Clutch connects to your WireGuard VPN by itself and sends all of its torrent traffic through
it, and only its torrent traffic. The rest of your computer stays on your normal connection: no
system-wide VPN to switch on, no admin rights, nothing to install besides the app.

## Why Clutch

- **Nothing leaks.** Peers, trackers, the DHT and even DNS lookups all go through the VPN. If
  the VPN is disconnected, Clutch doesn't fall back to your real connection: torrents stop
  until it's back.
- **Only torrents use the VPN.** Browsing, games and video calls keep your normal speed and
  location.
- **Port forwarding, automatically.** With Proton VPN, Clutch asks the server for a forwarded
  port and uses it, so other peers can connect to you. That means faster downloads and better
  seeding, with no scripts or manual port setup.
- **Picks up where you left off.** Your torrents and progress are kept between restarts, and
  Clutch reconnects to the VPN when it starts.
- **Light and dark themes.**

## What you need

- **A WireGuard configuration file** (`.conf`) from your VPN provider.
- **For port forwarding: Proton VPN**, using a P2P server. When you create the WireGuard
  configuration in your Proton account, turn on **NAT-PMP (Port Forwarding)**. Without port
  forwarding, Clutch still works with any WireGuard VPN; you just can't receive incoming
  connections.
- **Linux.** Windows and macOS builds aren't available yet.

## Getting started

1. Download the latest `Clutch_*.AppImage` from the
   [Releases](https://github.com/ethanmccullagh/socks5-vpn-bridge/releases) page.
2. Make it executable and run it:
   ```sh
   chmod +x Clutch_*.AppImage
   ./Clutch_*.AppImage
   ```
3. Open **Settings → VPN**, click **Import config…**, choose your WireGuard `.conf` file, then
   click **Connect**. Clutch keeps a copy as a profile (the private key goes in your system
   keyring), so you can switch between several configs and delete the original file. Leave **Port forwarding** on if you use a Proton P2P server.
   No VPN? Turn off **VPN mode** in **Settings → General** and restart Clutch. Torrents then use
   your real IP address, like in any other torrent client.
4. Add a torrent with a magnet link or a `.torrent` file.

Downloads are saved to the `Clutch` folder in your Downloads folder, unless you choose another one
in **Settings → Torrents**.

The status bar shows whether the VPN is connected and, with port forwarding, the address and
port other peers use to reach you.

## Good to know

- **Use each VPN configuration in one place only.** Don't use the same WireGuard config in
  Clutch and somewhere else (another app, or your system's VPN) at the same time. The VPN
  server allows one connection per key, so both connections would break.
- **Port forwarding can take a moment.** Proton's servers sometimes don't answer right away;
  Clutch keeps retrying and shows why in the status bar until the port is ready.
- **IPv4 only.** Peers reachable only over IPv6 are skipped.
- **Other apps can use the VPN too.** Clutch runs a SOCKS5 proxy on `127.0.0.1:1080` (port
  changeable in Settings) that any app with proxy support can use while Clutch is connected
  to the VPN.

## Status

Clutch is a work in progress: the basics (VPN connection, downloading, seeding, port
forwarding) work, and more torrent features are on the way.

## For developers

Building from source, running the tests and how it all works: see
[DEVELOPMENT.md](DEVELOPMENT.md).
