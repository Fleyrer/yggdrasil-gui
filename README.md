# Yggdrasil GUI

**Join the [Yggdrasil](https://yggdrasil-network.github.io/) mesh network on Linux and Windows with one click.**

Yggdrasil is an encrypted IPv6 network where every computer gets its own permanent address, and nodes route traffic for each other with no central servers. Setting it up by hand means editing a config file, finding peers and running a daemon as root. This app does all of that for you: a single AppImage on Linux, a normal installer on Windows.

<p align="center">
  <img src="docs/images/connected.png" width="270" alt="Connected: your address, the VPN interface and live peers">
  <img src="docs/images/public-nodes.png" width="270" alt="Public node browser sorted by latency">
  <img src="docs/images/settings.png" width="270" alt="Settings for every Yggdrasil option">
</p>

> Unofficial community project. Not affiliated with the Yggdrasil developers.

## Features

- **One button.** On the first run it creates your node identity, tests the public nodes from where you are, connects to the 3 fastest, and starts the node.
- **A real system VPN.** On Linux desktops with NetworkManager (GNOME, KDE, …) the connection shows up in your network settings and `nmcli`, so you can turn it on and off without the app or a password.
- **Your address at a glance.** It shows your Yggdrasil IPv6 address and /64 subnet (one click copies the address), the VPN interface, and live peers with latency and traffic.
- **Public node browser.** Every public node, tested from your connection and sorted fastest first. Search by country or host, and connect or disconnect each node live.
- **Every setting.** Everything in `yggdrasil.conf` can be edited in a form: peers, listen addresses, allowed keys, local discovery, interface name and MTU, node info, private key and admin socket. Each value is checked by Yggdrasil itself before it is saved.
- **Lives in the tray.** Closing the window keeps you connected. Right-click the tray icon and choose "Quit and turn off VPN" to stop everything.
- **Self-contained.** The official Yggdrasil binary (pinned by SHA-256) and the public peer list ship inside the app. Nothing to install first.

## Install

### Linux

1. Download `Yggdrasil.GUI_x.y.z_amd64.AppImage` from the [Releases](../../releases) page.
2. Make it executable and run it:

   ```sh
   chmod +x Yggdrasil*.AppImage
   ./Yggdrasil*.AppImage
   ```

   Or right-click the file → Properties → "Allow executing as program", then double-click it.

Requirements: a 64-bit Linux desktop with glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36 or later) and `pkexec` (polkit). For the system VPN you also need NetworkManager and `python3-gobject`, which most desktops ship by default. Where SELinux is on (Fedora, Ultramarine), the system VPN reaches public peers but does not discover nodes on your local network.

### Windows

1. Download `Yggdrasil.GUI_x.y.z_x64-setup.exe` from the [Releases](../../releases) page and run it.
2. Open **Yggdrasil GUI** from the Start menu. Windows asks to allow it to make changes (UAC) each time it starts: the network adapter Yggdrasil creates (Wintun, the same driver WireGuard uses) needs administrator rights.

Requirements: Windows 10 or 11, 64-bit. The installer adds Microsoft Edge WebView2 if it's missing.
If you already run the official Yggdrasil Windows service, stop it first: both would create an adapter called "Yggdrasil".

## How to use it

1. Click the big button. On Linux your desktop asks for your password **once**, to install the VPN plugin (see below).
2. Wait a few seconds. When it says **Connected**, your address is shown. Any Yggdrasil address (`200::/7`) is now reachable: `ping` it or open its services like on any IPv6 network.
3. Share your address with friends: they can reach you directly, from anywhere, as long as both of you are on Yggdrasil.
4. Click the button again to disconnect.

From then on, on Linux, you can also connect from your system's network menu: it's the VPN called **Yggdrasil**.

### Picking peers

Peers are the nodes you connect to on the internet. The globe icon opens the public node list, already sorted by latency. Click **Connect** next to a node to add it right away, with no restart. To keep a peer for good, add it under Settings → Peers. "Choose peers automatically" is on by default and picks the 3 fastest at each connect.

### Settings

The sliders icon opens every Yggdrasil option, grouped as Peers, Incoming connections, Local discovery, Network interface, Privacy, Identity and Advanced. Some useful ones:

- **Interface name → `none`** runs the node without a VPN interface. It needs no root and no password. Useful for running a relay or for testing.
- **Show in system network settings** is on by default. Turn it off to remove everything the app installed in the system.
- **Identity** lets you show, copy or replace your private key. Your address comes from it, so back it up if you want to keep the address.

## What it installs, and security

**Windows:** the installer puts the app, `yggdrasil.exe` and `wintun.dll` in `Program Files` (only administrators can change them). The app runs as administrator and starts the node as its own child process. The node stops when you disconnect or quit from the tray. Its admin API listens on `127.0.0.1:9101`, on this computer only. Your settings live in `%APPDATA%\io.github.yggdrasil-gui`. To remove it: Settings → Apps → Yggdrasil GUI → Uninstall.

The rest of this section is about **Linux**. The app runs as you. Only the node needs root, because it creates the network interface.

**With NetworkManager** (default), the first Connect installs, after your password:

| Path | What |
| --- | --- |
| `/usr/local/libexec/yggdrasil-gui/` | yggdrasil and the VPN plugin (`nm/nm-yggdrasil-service`) |
| `/etc/NetworkManager/VPN/nm-yggdrasil-service.name` | tells NetworkManager about the plugin |
| `/etc/dbus-1/system.d/nm-yggdrasil-service.conf` | D-Bus policy: only root may own or call the plugin |

It also adds a VPN connection called "Yggdrasil" that only your user may use. After an app update the files differ, so the next Connect asks for your password once more, to update them.

**Without NetworkManager**, the app asks for your password at each Connect and stops the node when you disconnect or quit.

What protects you:

- Root only installs or runs a copy of yggdrasil and the plugin whose SHA-256 matches the one inside the AppImage. A program that tampers with the files in your home folder can't use the password prompt to get root.
- Root reads your config and key files with your own permissions, so they can't be links to root-only files.
- A root node always uses the app's own admin socket in `/run`, which only root can create. The admin API never listens beyond `localhost`.
- Your config, which holds your private key, is saved as mode `600`.

To remove everything: turn off **Settings → Network interface → Show in system network settings**, quit the app, then delete the AppImage and the folders listed below.

### Your files

- `~/.config/io.github.yggdrasil-gui/yggdrasil.conf`: your node config and private key
- `~/.config/io.github.yggdrasil-gui/settings.json`: app settings
- `~/.local/share/io.github.yggdrasil-gui/`: logs and the copy of yggdrasil handed to root
- `/run/yggdrasil-gui/`: the running node's files in VPN mode (cleared on reboot)

## Build from source

The Windows installer and the Linux AppImage are built by GitHub Actions ([`.github/workflows/release.yml`](.github/workflows/release.yml)) for every `v*` tag. On a Windows machine, `./build.sh` from Git Bash does the same (it needs Rust, `cargo-tauri`, Node, `curl` and 7-Zip). On Linux:

Needs `cargo` and `cargo-tauri` (v2), `curl`, `ar`, `node` and `python3`, plus the usual Tauri system libraries (`webkit2gtk-4.1`, `libappindicator-gtk3`, `librsvg2`).

```sh
./build.sh                    # Yggdrasil 0.5.16 by default
YGG_VERSION=0.5.16 ./build.sh # only versions with a pinned checksum in build.sh
```

The script:

1. downloads the official Yggdrasil `.deb`, checks its SHA-256 and extracts the binary;
2. takes a snapshot of the public peer list;
3. runs all the tests (`node --test tests/config-form.test.js`, `python3 -I tests/test_plugin.py`, `cargo test`);
4. builds `dist/Yggdrasil GUI_x.y.z_amd64.AppImage` (on Windows: `dist/Yggdrasil GUI_x.y.z_x64-setup.exe`).

An AppImage only starts on systems with the same glibc as the build machine or a newer one. To share your build, make it on Ubuntu 22.04 or with the GitHub workflow.

### Project layout

```
src-tauri/src/main.rs   Rust backend: config, peers, starting/stopping the node, tray, root scripts
ui/                     the window: plain HTML, CSS and JavaScript, no build step
  config-form.js        reads and checks the Settings form (shared with the tests)
nm/                     NetworkManager VPN plugin (Python) and its system files
tests/                  tests for the Settings form and the VPN plugin (the Rust ones are in main.rs)
docs/images/            screenshots for this README
build.sh                download, test, bundle
dist/                   finished packages (made by build.sh, not in git)
CHANGELOG.md            what changed in each version
```

## Contributing

Issues and pull requests are welcome. Please run `./build.sh` before you send a change; it runs every test. Add a line to [CHANGELOG.md](CHANGELOG.md) under "Unreleased" if users will notice the change.

## License

MIT, see [LICENSE](LICENSE). The bundled Yggdrasil binary is LGPL-3.0, from [yggdrasil-network/yggdrasil-go](https://github.com/yggdrasil-network/yggdrasil-go).
