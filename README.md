# AntarShare

Send files, folders and text messages to other Windows PCs on your local network, fast. The UI works like a chat app. Nearby devices are listed on the left, and each message and transfer shows up as a bubble in that device's conversation. Conversations are kept between runs.

AntarShare started as a Rust reimagining of [NitroShare](https://github.com/nitroshare/nitroshare-desktop). It shares no code or protocol with it.

- **Fast.** Large transfers use several connections at once, and thousands of small files flow without pauses.
- **Runs anywhere Windows does.** Windows 10 and 11, plus a 32-bit build for Windows 7. No GPU needed, so it works in virtual machines and over Remote Desktop.
- **Nothing to install.** Each build is a single `.exe`.
- **Stays out of the way.** Closing the window keeps AntarShare running in the tray, ready to receive.

## Quick start

```powershell
cargo run --release
```

Start it on two PCs on the same network. Each one appears in the other's list within a couple of seconds. Select the device, then type a message and press **Enter**, or drop files anywhere in the window.

When running it without the installer, open ⚙ Settings → Network on each PC once and press **Allow** on the Windows Firewall card, so the other PCs can reach it.

## Install

`tools\build-installer.ps1` builds `dist\AntarShare-Setup-<version>.exe`, one installer for every PC from Windows 7 to 11. It adds Start menu and desktop shortcuts and sets up Windows Firewall, so AntarShare works on a PC right after installing. See [Building](docs/building.md#installer).

## Builds

| Build | Runs on | How to build |
|---|---|---|
| 64-bit | Windows 10 and 11 | `cargo build --release` → `target\release\antarshare.exe` |
| 32-bit | Windows 7 SP1 and later | `tools\build-win7.ps1` → `dist\antarshare-win7-x86.exe` |

Both builds work together on the same network.

## Documentation

| | |
|---|---|
| [Using AntarShare](docs/using.md) | Sending and receiving, message states, conversation history |
| [Co-work](docs/cowork.md) | Keeping a folder in sync between two PCs |
| [Settings](docs/settings.md) | What each setting does |
| [Network and firewall](docs/network.md) | Ports, Windows Firewall, PCs with several IP addresses |
| [Building](docs/building.md) | Release builds, the Windows 7 build, building without internet |
| [Testing](docs/testing.md) | Tests, 32-bit tests, two instances on one PC |
| [Architecture](docs/architecture.md) | Code layout, threads, how the UI is organised, why it's fast |
| [Protocol](docs/protocol.md) | Discovery, transfer and message formats |
| [Security](docs/security.md) | Encryption, remembered devices, contacts, confirming a changed key |
| [Android app](docs/android.md) | Design of the Android app (being built) |

Everything AntarShare sends is encrypted, and each PC remembers the others' keys. The PCs you work with are your [contacts](docs/using.md#contacts): add one with a request the other PC accepts.

AntarShare is free software under the [GNU General Public License v3](LICENSE).
