<p align="center">
  <img src="website/logo.svg" alt="" width="96" height="96">
</p>

<h1 align="center">AntarShare</h1>

<p align="center">
  Send files, folders and messages between the PCs and phones on your network.<br>
  Fast, encrypted, and no internet or account needed.
</p>

<p align="center">
  <a href="https://antarshare.drhost.in/">Website and downloads</a> ·
  <a href="docs/using.md">How to use it</a> ·
  <a href="docs/building.md">Building</a>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/window-dark.png">
  <img src="docs/images/window-light.png" alt="The AntarShare window: nearby devices on the left, a conversation with a file being sent on the right">
</picture>

AntarShare works like a chat app. Each device nearby gets its own conversation, and every message, file and folder shows up in it as a bubble. Conversations are kept between runs.

- **Fast.** Large files travel over several connections at once, and thousands of small files flow without pauses. Over 5 GHz Wi-Fi, a 3 GB video goes from a PC to a phone in under a minute and a half.
- **Private.** Every connection is encrypted, devices remember each other's keys, and nothing goes through a server. Your [contacts](docs/using.md#contacts) can be the only ones who see you.
- **PCs and phones together.** The Windows and Android apps speak the same protocol, so any device can send to any other.
- **Picks up where it stopped.** A transfer cut off halfway continues from where it was.
- **Work on a folder together.** Keep a folder the same on two PCs, with older versions kept ([co-work](docs/cowork.md), Windows).

## Windows and Android

| | Windows | Android |
|---|---|---|
| Runs on | Windows 7 or newer, 32- and 64-bit. No graphics card needed, so it works in virtual machines and over Remote Desktop | Android 12 or newer, 64-bit phones |
| Install | `AntarShare-Setup-<version>.exe`: one installer for every PC, sets up Windows Firewall | `AntarShare-<version>.apk` |
| Sending | Drop files on the window, press Ctrl+V in a chat, or **Send to many** | Share to AntarShare from any app, or pick files in a chat |
| In the background | Waits in the tray, starts at sign-in | Keeps a notification; accept files right from it |

Both are on the [website](https://antarshare.drhost.in/).

## Building from source

```powershell
cargo run --release                                   # the Windows app
powershell -ExecutionPolicy Bypass -File tools\build-installer.ps1   # dist\AntarShare-Setup-<version>.exe
cd android; .\gradlew assembleDebug                   # the Android app (needs Android Studio and the NDK)
```

Start it on two devices on the same network: each appears in the other's list within a couple of seconds. When running the Windows app without the installer, press **Allow** once in ⚙ Settings → Network so other devices can reach it. [Building](docs/building.md) has the details, the Windows 7 build, signing the Android release and building without internet.

## Documentation

| | |
|---|---|
| [Using AntarShare](docs/using.md) | Sending and receiving, message states, contacts, conversation history |
| [Co-work](docs/cowork.md) | Keeping a folder in sync between two PCs |
| [Settings](docs/settings.md) | What each setting does |
| [Network and firewall](docs/network.md) | Ports, Windows Firewall, PCs with several IP addresses |
| [Android app](docs/android.md) | How the phone app is built on the same engine, and what it does |
| [Building](docs/building.md) | Installer, Windows 7 build, Android build and signing, website, building without internet |
| [Testing](docs/testing.md) | Tests, 32-bit tests, two instances on one PC |
| [Architecture](docs/architecture.md) | Code layout, threads, how the UI is organised, why it's fast |
| [Protocol](docs/protocol.md) | Discovery, transfer and message formats |
| [Security](docs/security.md) | Encryption, remembered devices, contacts, confirming a changed key |

*Antar* (अन्तर) means "between" in Sanskrit. AntarShare was called LANShare until version 0.1.7, and the two still work together. It started as a Rust reimagining of [NitroShare](https://github.com/nitroshare/nitroshare-desktop), sharing no code or protocol with it.

AntarShare is free software under the [GNU General Public License v3](LICENSE).
