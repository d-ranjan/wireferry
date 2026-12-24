<p align="center">
  <img src="website/logo.svg" alt="" width="96" height="96">
</p>

<h1 align="center">WireFerry</h1>

<p align="center">
  Send files, folders and messages between the PCs and phones on your network.<br>
  Fast, encrypted, and no internet or account needed.
</p>

<p align="center">
  <a href="https://wireferry.drhost.in/">Website and downloads</a> ·
  <a href="https://wireferry.drhost.in/guides/">Guides</a> ·
  <a href="#building-from-source">Building</a>
</p>

<p align="center">
  <img src="website/share/home.png" alt="The WireFerry window: nearby devices on the left, a conversation with a file being sent on the right">
</p>

WireFerry works like a chat app. Each device nearby gets its own conversation, and every message, file and folder shows up in it as a bubble. Conversations are kept between runs.

- **Fast.** Large files travel over several connections at once, and thousands of small files flow without pauses. Over 5 GHz Wi-Fi, a 3 GB video goes from a PC to a phone in under a minute and a half.
- **Private.** Every connection is encrypted, devices remember each other's keys, and nothing goes through a server. Your [contacts](https://wireferry.drhost.in/guides/contacts.html) can be the only ones who see you.
- **PCs and phones together.** The Windows, Mac, Linux and Android apps speak the same protocol, so any device can send to any other.
- **Picks up where it stopped.** A transfer cut off halfway continues from where it was.
- **Work on a folder together.** Keep a folder the same on two PCs, with older versions kept ([co-work](https://wireferry.drhost.in/guides/cowork.html), Windows, Mac and Linux).

## Windows, Mac, Linux and Android

| | Windows | Mac | Linux | Android |
|---|---|---|---|---|
| Runs on | Windows 7 or newer, 32- and 64-bit. No graphics card needed, so it works in virtual machines and over Remote Desktop | macOS 11 or newer, Apple-chip and Intel Macs | 64-bit PCs with distributions from 2018 on (glibc 2.28), Wayland or X11; Raspberry Pi 4 or newer with 64-bit Raspberry Pi OS (desktop) | Android 12 or newer, 64-bit phones |
| Install | `WireFerry-Setup-<version>.exe`: one installer for every PC, sets up Windows Firewall | `WireFerry-<version>.dmg`; not signed by Apple, so macOS asks once ([how](https://wireferry.drhost.in/#download)) | `.deb` (Ubuntu, Debian, Mint; the `arm64` one for the Raspberry Pi) or `.rpm` (Fedora, RHEL, openSUSE); opens the ports in firewalld or ufw | `WireFerry-<version>.apk` |
| Sending | Drop files on the window, press Ctrl+V in a chat, or **Send to many** | The same, with ⌘V | The same as on Windows | Share to WireFerry from any app, or pick files in a chat |
| In the background | Waits in the tray, starts at sign-in | Waits in the menu bar, starts at sign-in | Waits in the tray (or minimized where the desktop has none), starts at sign-in | Keeps a notification; accept files right from it |

All four are on the [website](https://wireferry.drhost.in/) and the [releases page](https://github.com/d-ranjan/wireferry/releases).

## Building from source

```powershell
cargo run --release                                   # the Windows, Mac or Linux app
powershell -ExecutionPolicy Bypass -File tools\build-installer.ps1   # dist\WireFerry-Setup-<version>.exe
cd android; .\gradlew assembleDebug                   # the Android app (needs Android Studio and the NDK)
```

Start it on two devices on the same network: each appears in the other's list within a couple of seconds. When running the Windows app without the installer, press **Allow** once in ⚙ Settings → Network so other devices can reach it.

## Guides

| | |
|---|---|
| [Sharing from your phone](https://wireferry.drhost.in/guides/phone.html) | Sharing from other apps, accepting from the notification, where files go |
| [Contacts and privacy](https://wireferry.drhost.in/guides/contacts.html) | Adding and removing contacts, hiding from everyone else, who can send you files |
| [Confirming a device](https://wireferry.drhost.in/guides/confirm-device.html) | Why a device shows as not confirmed, and the six-digit number that confirms it |
| [Sending to many at once](https://wireferry.drhost.in/guides/send-to-many.html) | The same message, files or folders to several devices |
| [Work on a folder together](https://wireferry.drhost.in/guides/cowork.html) | Keeping a folder the same on two PCs: Office files, conflicts, old versions |
| [Faster transfers](https://wireferry.drhost.in/guides/faster.html) | A 5 GHz hotspot, a USB or network cable, and picking up stopped transfers |

Questions and answers are on the [website](https://wireferry.drhost.in/#faq).

It started as a Rust reimagining of [NitroShare](https://github.com/nitroshare/nitroshare-desktop), sharing no code or protocol with it.

WireFerry is free software under the [GNU General Public License v3](LICENSE).
