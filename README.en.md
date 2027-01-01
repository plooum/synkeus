<p align="center"><img src="crates/client/icons/128x128.png" alt="" width="96"></p>

# SynKeus

[Français](README.md) · **English**

[![CI](https://github.com/plooum/synkeus/actions/workflows/ci.yml/badge.svg)](https://github.com/plooum/synkeus/actions/workflows/ci.yml)
[![Latest version](https://img.shields.io/github/v/release/plooum/synkeus?label=version)](https://github.com/plooum/synkeus/releases/latest)

**Free, self-hosted remote control** for Linux, Windows, macOS and Android.

You host the relay server yourself. Clients connect to it over TLS and receive an easy-to-remember number, and anyone can take control of another device by entering its number.

> The name comes from the Greek *syn* ("together") and *Lynkeus* (Lynceus), the Argonaut whose sight pierced walls and reached far away.

**[Getting started](docs/guide.en.md)**: install the server, install a client, configure it.

The interface, the scripts and the code comments are in French only for now.

## Features

- **Self-hosted relay server**, installed by a guided script: TLS with post-quantum key exchange, passwords per client or per group, administration dashboard.
- **Stable number** for each device, 3 to 12 digits (configurable).
- **End-to-end encryption** between the two devices, with a security code to compare.
- **Two access modes**: standard (each request is accepted by hand) or unattended (access password).
- **H.264 video** at the screen's native size, up to 4K (JPEG as a fallback), all screens at once, zoom and full screen.
- **Mouse and keyboard**, accents included, and **up to 8 controllers** at the same time, each with their own cursor and colour.
- **Chat, files and clipboard** (text) in both directions.
- **Computer address book**: names, groups, search.
- **Web client**: take control from the browser, with nothing to install.
- **Session service** (hidden start) and **system service** (access before anyone logs in).

### By system

| Controlled device | Linux X11 | Linux Wayland | Windows | macOS | Android |
|---|---|---|---|---|---|
| Remote control | ✅ | ⚠️ once the desktop allows it | ✅ | ✅ once authorised | ✅ sharing accepted on the device |
| Cursors (remote device and controllers) | ✅ | ❌ | ✅ | ✅ | ❌ |
| Several controllers at once | ✅ | ⚠️ no cursors | ✅ | ✅ | ⚠️ no cursors |
| Ctrl+Alt+Del | — | — | ✅ with the system service | — | — |
| System service | ✅ | ❌ | ✅ | ✅ | ❌ |

## Roadmap

The essentials are in place. Still to be completed:

- [ ] **Windows**: check that the image resumes after a permission prompt (UAC) without the system service, and several screens with display scaling
- [ ] **Signed installers** for Windows and macOS, with no warning when opened
- [ ] **English interface**: application, dashboard and installation script
- [ ] **Android client**: try it on real phones (so far it has only run in the emulator, on Android 15), and sign it with a release key
- [ ] **iPhone and iPad client, controller**: control a computer from the device, with touch gestures and an on-screen keyboard
- [ ] **iPhone and iPad client, host**: share the device's screen, view only

Known limitations:

- **Linux**: the system service and full unattended access require X11, because Wayland imposes a desktop permission.
- **Android** (controlled): the system asks for permission each time the screen is shared, which rules out full unattended access; locking the device may stop sharing. Control also requires turning on the accessibility service by hand.
- **iPhone and iPad** (host, planned): iOS does not let an application control the device remotely. The screen can only be viewed, and sharing must be started on the device.

## Download

The installers and the relay server for each version are on the [releases page](https://github.com/plooum/synkeus/releases/latest):

| System | Client | Relay server |
|---|---|---|
| Linux x86_64 and ARM64 | `.AppImage`, `.deb`, `.rpm` | `synkeus-server-…-linux-musl.tar.gz` (static, any distribution) or `…-linux-gnu.tar.gz` (glibc 2.38 or later) |
| Windows 10/11 | `…-setup.exe` or `.msi` | `synkeus-server-…-windows-msvc.zip` |
| macOS (Apple Silicon and Intel) | `.dmg` | `synkeus-server-…-apple-darwin.tar.gz` |

The installers are not signed by a recognised publisher. On Windows, SmartScreen may ask for confirmation (*More info* → *Run anyway*). On macOS, the application is blocked the first time: allow it in *System Settings → Privacy & Security → Open Anyway*. On Linux, the system service requires the `.deb` or `.rpm` package rather than the AppImage.

## How it works

The controller and the host (the controlled computer) each open a TLS connection to the relay server, which assigns the numbers, forwards the requests and relays the sessions. Everything that passes between the two devices is end-to-end encrypted: the server cannot read it.

The repository is a Cargo workspace:

| Folder | Role |
|---|---|
| [`crates/proto`](crates/proto) | Shared protocol (JSON and binary messages) |
| [`crates/server`](crates/server) | `synkeus-server` relay server |
| [`crates/core`](crates/core) | Client core: connection, end-to-end encryption, capture and video, mouse/keyboard injection, files, clipboard |
| [`crates/e2e`](crates/e2e), [`crates/web`](crates/web) | End-to-end encryption, and its WebAssembly build for the web client |
| [`crates/system`](crates/system) | System integration: automatic start, system service and supervisor |
| [`crates/update`](crates/update) | Signed update catalog, and publishing tool |
| [`crates/client`](crates/client) | `synkeus` desktop application (Tauri) |
| [`crates/mobile`](crates/mobile) | Android application (Tauri): same interface, with the Kotlin code in [`gen/android`](crates/mobile/gen/android) |
| [`docs`](docs) | Getting-started guide, in French and English |
| [`deploy`](deploy) | Guided server installation, sample configuration, Docker Compose, systemd service |

## Hosting the server

### With Docker (recommended)

Step by step in the [getting started guide](docs/guide.en.md#1-install-the-server).

```bash
docker run -d --name synkeus --restart unless-stopped -p 8443:8443 -v synkeus-data:/data plooum/synkeus-server
docker logs synkeus   # shows the first-time setup code
```

Then open `https://<server address>:8443/` in a browser and enter that code: the page (in French; the [guide](docs/guide.en.md#set-it-up) translates it) asks for the server's address, the certificate and both passwords, then the server starts. Without the code, nobody can set it up in your place. For the certificate: automatic (self-signed), your own HTTPS reverse proxy, or your own PEM files.

The image exists for x86_64 and ARM64. It holds the server, which runs without administrator rights, and the applications of the same version, offered on its download page and as updates. Everything it keeps is in the `synkeus-data` volume. With Docker Compose, use [`deploy/docker-compose.yml`](deploy/docker-compose.yml); updating is then a single command:

```bash
docker compose pull && docker compose up -d
```

To redo the setup (forgotten administration password, new address) without losing the numbers or the clients' passwords:

```bash
docker exec synkeus /synkeus-server --reset-setup && docker restart synkeus
```

To build the image from source: `docker build -t plooum/synkeus-server .`

### Without Docker, with one script (Linux)

On a Linux server with systemd (x86_64 or ARM64), from a terminal:

```bash
curl -fsSLO https://raw.githubusercontent.com/plooum/synkeus/main/deploy/installer-serveur.sh
sudo sh installer-serveur.sh
```

The script asks the same questions (in French), then takes care of the rest: binary (SHA-256 checked), system account, configuration, service and firewall. It can also get and renew a **Let's Encrypt** certificate, with a domain name that points to this server and port 80 reachable from the Internet. Run it again to update the server or redo its configuration. If the server cannot reach GitHub, give it a version's archive: `sudo sh installer-serveur.sh synkeus-server-….tar.gz`.

### By hand

```bash
cargo build --release -p synkeus-server
./target/release/synkeus-server --listen 0.0.0.0:8443 --id-length 9
```

Main options (also available as `SYNKEUS_*` variables or in a TOML file, see [`deploy/synkeus-server.example.toml`](deploy/synkeus-server.example.toml)):

| Option | Role | Default |
|---|---|---|
| `--listen` | Listening address | `0.0.0.0:8443` |
| `--id-length` | Digits in the numbers (3 to 12) | `9` |
| `--password` | Shared client password, in addition to those created from the dashboard | none |
| `--admin-password` | Dashboard administration password (different from the clients' one) | none: dashboard disabled |
| `--hash-password` | Reads a password from standard input and prints its Argon2id hash, to use instead of the password | — |
| `--hash-config` | Replaces the clear-text passwords in the configuration file with their hashes | — |
| `--data-dir` | Assigned numbers, client passwords, self-signed certificate | `data` |
| `--tls-cert`, `--tls-key` | PEM certificate and key | self-signed |
| `--no-tls` | Only behind an HTTPS reverse proxy | — |
| `--frame-origins` | HTTPS sites allowed to show the server's pages in a frame (iframe), separated by commas. Signing in to the dashboard there only works if the site shares the server's domain | none |

Without any client password, anyone can connect to the server.

### Dashboard

The server also serves an administration page at its own address (for example `https://synkeus.example.org:8443/`). It opens only with the administration password. It shows the online devices, the pending requests and the current sessions, and manages the client passwords: one per person or per group. Deleting a password disconnects the devices that use it. ***Prendre la main*** (take control) opens the web client.

### Download page

`https://synkeus.example.org:8443/telecharger` hands the applications to your relatives, without going through GitHub. It asks for a client password, the one they will then use in the application, and offers the package for their device first, along with the server address to enter. It lists the packages published for updates. The password protects the page, not the packages: they are the same for everyone, and the applications download them without a password when they update.

## The client

See the [guide](docs/guide.en.md#2-install-a-client-linux) to install and configure it.

### System notes

- **macOS**: to be controlled, SynKeus needs two permissions, *Screen Recording* and *Accessibility*; the ***Réglages*** (settings) tab shows the missing ones and opens the right page. As the application is not signed by a recognised publisher, macOS asks for them again after an update: remove SynKeus from the list (−), then add it again. Since macOS 15, the system also asks, during the first session and then from time to time, whether SynKeus may access the screen directly: choose *Allow* (the image keeps coming, so the controller can answer remotely). Uninstall the system service from the application before deleting it.
- **Shortcuts between Mac and PC**: from a Mac, Command becomes Ctrl on a PC (⌘C copies); from a PC, the left Ctrl becomes Command on a Mac, and the Windows key becomes Ctrl. Option types the Mac's characters (@, {, €…) and becomes Alt with the other keys.
- **Linux, Wayland**: capture goes through the desktop portal, which asks for permission; unattended control is therefore limited. Under X11, everything works directly.
- **Windows**: windows started as administrator, permission prompts (UAC), the lock screen and Ctrl+Alt+Del require the system service. Without it, the image freezes during a permission prompt, then resumes.
- **Video**: on Linux, H.264 decoding relies on GStreamer (`gstreamer1.0-libav`); without it, the host sends JPEG.

Settings are in `~/.config/synkeus/config.toml` (Linux), `%APPDATA%\Synkeus\Synkeus\config\config.toml` (Windows) or `~/Library/Application Support/org.Synkeus.Synkeus/config.toml` (macOS).

### Build

Requires [Rust](https://rustup.rs) 1.92 or later. On Linux (Debian/Ubuntu), also install:

```bash
sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev libxcb1-dev libxrandr-dev libdbus-1-dev libpipewire-0.3-dev libwayland-dev libegl-dev libgbm-dev clang
```

Then:

```bash
cargo run -p synkeus-client          # run in development
cargo install tauri-cli --version '^2'
cd crates/client && cargo tauri build   # installers: .deb/.rpm/AppImage, .msi/.exe, .dmg
cargo test --workspace                  # tests
```

For Android: the SDK (platform 36, NDK 28), Java 21 and `rustup target add aarch64-linux-android`, with `ANDROID_HOME` and `NDK_HOME` set. Without a release key (`gen/android/keystore.properties`), the APK is signed with Android's debug key.

```bash
cd crates/mobile && cargo tauri android build --apk --target aarch64
```

## Security

- Everything goes through TLS 1.2/1.3, with a hybrid post-quantum key exchange when both sides support it. The client refuses `ws://` and `http://` addresses.
- **End-to-end encryption**: the two devices exchange X25519 keys, then encrypt messages, keystrokes, images, files and clipboard with ChaCha20-Poly1305. The server only sees the type of the binary messages, the device numbers, and the times and volumes of the sessions.
- **Without an access password, protection against a malicious server relies on comparing the security code**: do it every time.
- **The unattended access password is never transmitted**: it authenticates the key exchange through SPAKE2. After 5 failures in 10 minutes, unattended access is suspended.
- The controlled computer opens a session only if it has accepted it itself, whatever the server claims.
- The server stores passwords only as Argon2id hashes. The application stores a key derived from the server password, not the password; that key is enough to connect to the server, so protect the client's configuration file.
- **Web client**: its code is supplied by the server. It protects against a server that listens, not against a modified server that would send different code. If you do not trust the server, use the application.

The [French README](README.md#sécurité) gives more detail.

## Licence

[GNU AGPL v3 or later](LICENSE): any modified version made available, including over a network, must publish its source code.

---

AI-assisted.
