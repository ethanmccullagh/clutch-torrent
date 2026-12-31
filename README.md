<p align="center">
  <img src="ui/icons/clutch-logo.svg" alt="Clutch logo" width="128" height="128">
</p>

<h1 align="center">Clutch</h1>
<p align="center">Torrent client based on <a href="https://github.com/ikatson/rqbit">rqbit</a> with a built-in VPN connection.</p>

## Features
- **VPN Integration:** Always on VPN that captures all traffic without needing another app or an interface binding.
- **Userspace Tunnel:** Isolated tunnel that doesn't touch anything else on your machine.
- **Automatic Port Forwarding:** Forwarded port is fetched and used automatically if available.
- **Smart Sorting:** Automatically sort torrents into folders based on categories you set (can be turned off)

## What you need

- **WireGuard Config File** (`.conf`) from your VPN provider.
- **Port Forwarding (optional)** Turn on **NAT-PMP (Port Forwarding)** if the option is available.
  - This impacts uploading/seeding and requires your VPN provider to support it.

## Quickstart

1. **Download Clutch** from the
   [releases page](https://github.com/ethanmccullagh/clutch-torrent/releases/latest):

   | System | File | |
   |---|---|---|
   | **Windows** (64-bit) | `Clutch_x64-setup.exe` (or `Clutch_x64_en-US.msi`) | [Download](https://github.com/ethanmccullagh/clutch-torrent/releases/latest) |
   | **macOS** (Apple Silicon and Intel) | `Clutch_universal.dmg` | [Download](https://github.com/ethanmccullagh/clutch-torrent/releases/latest) |
   | **Linux** (64-bit) | `Clutch_amd64.AppImage` | [Download](https://github.com/ethanmccullagh/clutch-torrent/releases/latest) |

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
     It needs a system from 2024 or newer (glibc 2.39), such as Ubuntu 24.04 or Debian 13.

   On macOS and Linux, Clutch tells you when there is a new version and can install it (turn the check off in
   **Settings → General**).
3. **Get a WireGuard config** from your VPN provider (see
   [Getting a WireGuard config](#getting-a-wireguard-config) below).
## Connect 
- Open **Settings → VPN**, click **Import config…** and choose your `.conf` file. Clutch
   connects with it, and from then on stays connected: it reconnects by itself if the
   connection drops, with torrents stopped until it's back.
- Clutch keeps a copy as a profile (the private key goes in your system
   keyring), so you can switch between several configs and delete the original file.
- Leave **Port forwarding** on if your provider supports it.
- No VPN? Turn off **VPN mode** in **Settings → VPN** and restart Clutch. Torrents then use
   your real IP address, like in any other torrent client.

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
| **NordVPN** | [Nord Account](https://my.nordaccount.com/) → NordVPN → Set up NordVPN manually → Server recommendation: pick a server, choose WireGuard, click **Download config** ([how to](https://nordvpn.com/blog/nordvpn-config-files/)) | No |
| **ExpressVPN** | Not available: its manual setup offers only OpenVPN files, not WireGuard ([manual configuration](https://www.expressvpn.com/support/manage-account/find-manual-configuration-credentials/)), so it can't be used with Clutch | — |
| **Private Internet Access** | Not available: PIA doesn't let you generate or download WireGuard config files, so it can't be used with Clutch | — |
| **Mullvad** | [WireGuard configuration generator](https://mullvad.net/en/account/wireguard-config) | No |
| **AirVPN** | [Config Generator](https://airvpn.org/generator/): choose WireGuard | No |
| **IVPN** | WireGuard config generator in the Client Area ([how to](https://www.ivpn.net/knowledgebase/general/do-you-offer-openvpn-wireguard-config-files)) | No |
| **Surfshark** | VPN → Manual setup → Desktop or mobile → WireGuard ([how to](https://support.surfshark.com/hc/en-us/articles/19262406140306)): generate a key pair *before* downloading the config | No |
| **Windscribe** (paid plans) | [Config Generator → WireGuard](https://windscribe.com/getconfig/wireguard) ([how to](https://windscribe.com/support/article/103/where-do-i-access-my-wireguard-configs)) | No |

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
[DEVELOPMENT.md](docs/DEVELOPMENT.md).
