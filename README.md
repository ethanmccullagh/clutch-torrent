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

## Quickstart

1. **Download Clutch** for your system from the
   [latest release](https://github.com/ethanmccullagh/clutch-torrent/releases/latest):

   | System | File | |
   |---|---|---|
   | **Windows** (64-bit) | `Clutch_*_x64-setup.exe` (or `Clutch_*_x64_en-US.msi`) | [Download](https://github.com/ethanmccullagh/clutch-torrent/releases/latest) |
   | **macOS** (Apple Silicon and Intel) | `Clutch_*_universal.dmg` | [Download](https://github.com/ethanmccullagh/clutch-torrent/releases/latest) |
   | **Linux** (64-bit) | `Clutch_*_amd64.AppImage` | [Download](https://github.com/ethanmccullagh/clutch-torrent/releases/latest) |

2. **Install and open it.** Clutch isn't code-signed yet, so the first launch shows a warning:
   - **Windows:** run the installer. If SmartScreen says "Windows protected your PC", click
     **More info → Run anyway**.
   - **macOS:** open the `.dmg` and drag Clutch to Applications. The first time you open it,
     macOS blocks it: go to **System Settings → Privacy & Security** and click **Open Anyway**.
   - **Linux:** make the AppImage executable and run it:
     ```sh
     chmod +x Clutch_*.AppImage
     ./Clutch_*.AppImage
     ```
     AppImage managers such as Gear Lever can keep it up to date.
3. **Get a WireGuard config** from your VPN provider (see
   [Getting a WireGuard config](#getting-a-wireguard-config) below).
4. **Connect.** Open **Settings → VPN**, click **Import config…**, choose your `.conf` file, then
   click **Connect**. Clutch keeps a copy as a profile (the private key goes in your system
   keyring), so you can switch between several configs and delete the original file. Leave
   **Port forwarding** on if you use a Proton P2P server.
   No VPN? Turn off **VPN mode** in **Settings → VPN** and restart Clutch. Torrents then use
   your real IP address, like in any other torrent client.
5. **Add a torrent** with a magnet link or a `.torrent` file.

Downloads are saved to the `Clutch` folder in your Downloads folder, unless you choose another one
in **Settings → Torrents**.

The status bar shows whether the VPN is connected and, with port forwarding, the address and
port other peers use to reach you.

## Getting a WireGuard config

Most providers let you generate a WireGuard `.conf` file from your account on their website.
Make a new config for Clutch rather than reusing one from another device (see
[Good to know](#good-to-know)).

| Provider | Where to get it | Port forwarding in Clutch |
|---|---|---|
| **Proton VPN** | [Account → Downloads → WireGuard configuration](https://account.protonvpn.com/downloads): pick a P2P server and turn on **NAT-PMP (Port Forwarding)** | Yes |
| **Mullvad** | [WireGuard configuration generator](https://mullvad.net/en/account/wireguard-config) | No |
| **AirVPN** | [Config Generator](https://airvpn.org/generator/): choose WireGuard | No |
| **IVPN** | WireGuard config generator in the Client Area ([how to](https://www.ivpn.net/knowledgebase/general/do-you-offer-openvpn-wireguard-config-files)) | No |
| **Surfshark** | VPN → Manual setup → Desktop or mobile → WireGuard ([how to](https://support.surfshark.com/hc/en-us/articles/19262406140306)): generate a key pair *before* downloading the config | No |
| **Windscribe** (paid plans) | [Config Generator → WireGuard](https://windscribe.com/getconfig/wireguard) ([how to](https://windscribe.com/support/article/103/where-do-i-access-my-wireguard-configs)) | No |

NordVPN, Private Internet Access and ExpressVPN don't offer WireGuard config downloads, so
they can't be used with Clutch.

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
