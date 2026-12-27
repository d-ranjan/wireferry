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

- **Fast.** Large files travel over several connections at once, and thousands of small files flow without pauses. Over 5 GHz Wi-Fi, 500 small files go from a PC to a phone in 2.3 seconds, and a 1 GB video in 27.
- **Private.** Every connection is encrypted, devices remember each other's keys, and nothing goes through a server. Your [contacts](https://wireferry.drhost.in/guides/contacts.html) can be the only ones who see you.
- **PCs and phones together.** The Windows, Mac, Linux and Android apps speak the same protocol, so any device can send to any other.
- **Picks up where it stopped.** A transfer cut off halfway continues from where it was.
- **Work on a folder together.** Keep a folder the same on two PCs, with older versions kept ([co-work](https://wireferry.drhost.in/guides/cowork.html), Windows, Mac and Linux).

## Windows, Mac, Linux and Android

| | Windows | Mac | Linux | Android |
|---|---|---|---|---|
| Runs on | Windows 7 or newer, 32- and 64-bit. No graphics card needed, so it works in virtual machines and over Remote Desktop | macOS 11 or newer, Apple-chip and Intel Macs | 64-bit PCs with distributions from 2018 on (glibc 2.28), Wayland or X11; Raspberry Pi 4 or newer with 64-bit Raspberry Pi OS (desktop) | Android 12 or newer, 64-bit phones |
| Install | `WireFerry-Setup-<version>.exe` (64-bit Windows 10 and 11) or `WireFerry-Setup-<version>-win7-x86.exe` (older or 32-bit Windows); sets up Windows Firewall | `WireFerry-<version>.dmg`; not signed by Apple, so macOS asks once ([how](https://wireferry.drhost.in/#download)) | `.deb` (Ubuntu, Debian, Mint; the `arm64` one for the Raspberry Pi) or `.rpm` (Fedora, RHEL, openSUSE), which open the ports in firewalld or ufw; `.AppImage` for others, such as Arch or a Steam Deck, or to run it without installing | `WireFerry-<version>.apk` |
| Sending | Drop files on the window, press Ctrl+V in a chat, or **Send to many** | The same, with ⌘V | The same as on Windows | Share to WireFerry from any app, or pick files in a chat |
| In the background | Waits in the tray, starts at sign-in | Waits in the menu bar, starts at sign-in | Waits in the tray (or minimized where the desktop has none), starts at sign-in | Keeps a notification; accept files right from it |

All four are on the [website](https://wireferry.drhost.in/) and the [releases page](https://github.com/d-ranjan/wireferry/releases).

## Speed

Sending 500 small files from a PC to a phone, WireFerry was 4 times faster than LocalSend. With photos and big files it was a tie: there, the Wi-Fi is the limit.

| Seconds, lower is better | WireFerry | LocalSend |
|---|---:|---:|
| 500 files of 64 KB | **2.28** | 9.41 |
| 100 photos of 3 MB | 8.18 | 8.30 |
| One 1 GB file | 27.13 | 26.94 |

WireFerry 0.2.3 and LocalSend 1.19.1, over the phone's own 5 GHz hotspot, on 27 December 2026: middle times of five tries (three for the photos and the big file), every copy checked. [How it was measured](tools/benchmark/results/2026-12-27-wifi.md).

### Next to more apps

Inside one Linux computer, without any Wi-Fi, WireFerry finished first in 5 of 7 tests against similar apps, in both of two runs. Each app sent the same files, encrypted. These are the first run's times:

| Seconds, lower is better | WireFerry | croc | Bytween | LocalSend |
|---|---:|---:|---:|---:|
| One 128 MB file | **0.20** | 0.33 | 0.30 | 3.02 |
| One 512 MB file | **0.67** | 0.93 | 1.21 | 4.54 |
| One 1 GB file | **1.18** | 1.28 | 2.50 | 6.27 |
| Four 64 MB files | **0.37** | 0.55 | 0.57 | 3.21 |
| 128 small files | **0.04** | 0.21 | 0.13 | 2.72 |
| One 32 MB file, slow connection | 3.35 | **3.27** | 3.65 | 5.60 |
| 32 small files, slow connection | **0.34** | 0.61 | 0.51 | 3.54 |

Middle times of five tries with WireFerry 0.2.2; every copy was checked. In the second run, on other computers, croc was also ahead for the 512 MB file (0.58 s, WireFerry 0.61 s). LocalSend is its command-line version, which spends about 2.6 seconds looking for devices first. The slow connection is 100 Mbit/s with a 20 ms round trip and 0.1% loss each way.

- **Waiting for the disk:** Bytween waits until files are safely on the disk, the others leave that to the system. With that wait counted for all four, Bytween was first in three tests and then four, WireFerry in three and then two, and croc in one both times; the 1 GB file took Bytween 2.50 s and WireFerry 3.47 s.
- **Not a Wi-Fi test:** everything ran inside one computer. At home the Wi-Fi is usually the slowest part, so the apps will be closer together.

[Full results of both runs](tools/benchmark/results/README.md), also with scp, rsync, rclone and tar over SSH (in the second run, rsync and tar were also faster than WireFerry with the 32 MB file on the slow connection), from the [benchmark](.github/workflows/benchmark.yml), which builds on [Bytween's test setup](https://github.com/AppsForMac/Bytween/tree/main/tool/lab).

## Building from source

```powershell
cargo run --release                                   # the Windows, Mac or Linux app
powershell -ExecutionPolicy Bypass -File tools\build-installer.ps1   # dist\WireFerry-Setup-<version>*.exe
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
