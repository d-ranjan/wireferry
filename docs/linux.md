# Linux app (design)

AntarShare for Linux PCs: the same app as on Windows, with the same window (Slint), the same engine and the same network protocol, so Linux PCs, Windows PCs and phones all see each other. This page is the design and what is done; see [Order of work](#order-of-work).

## Scope

Phase 1, which this page describes, has everything chat does on Windows:

- finding devices and being found, sending files and folders, messages, history and search;
- encryption, remembered keys, confirming a changed key, contacts, **Only contacts**;
- the tray icon, notifications, the arrival sound, start at sign-in, one AntarShare per profile;
- the firewall card, for desktops that run firewalld or ufw;
- dropping files on the window and pasting copied files with Ctrl+V.

It leaves out **working on a folder together** ([co-work](cowork.md)) for now: the button doesn't show on a Linux PC, and Windows PCs don't show it for a Linux device. That is phase 2 (see [Working on a folder together](#working-on-a-folder-together)).

Packages: `.deb` (Ubuntu, Debian, Mint), `.rpm` (Fedora, RHEL, openSUSE) and an AUR package (Arch, Manjaro), for 64-bit x86 PCs. A repository that `apt upgrade` and `dnf upgrade` update from comes later; until then a new version is downloaded like the first.

## Which platform compiles what

The engine's desktop modules exist on Windows and Linux with the same functions; the Linux versions live in `src/linux/` and are picked in `src/lib.rs` with `#[cfg_attr(target_os = "linux", path = ...)]`, so the app calls `tray::start`, `window::show` and the rest the same way on both. There are no Cargo features.

| Module | Windows | Linux |
|---|---|---|
| `tray` | `Shell_NotifyIconW`, balloon notifications | StatusNotifierItem (`ksni`), desktop notifications (`notify-rust`) |
| `window` | subclasses the window by its handle | the window is Slint's; the app passes in what showing it and asking to quit do (`window::set_handlers`) and asks `window::close_to_tray` on every close request |
| `instance` | named mutex, message to the tray window | Unix socket in the abstract namespace, per user and profile |
| `autostart` | Run key | `~/.config/autostart/antarshare.desktop` |
| `firewall` | `netsh` through UAC | firewalld or ufw through `pkexec` |
| `sound` | `PlaySoundW` from memory | the same chime, played by `pw-play`, `paplay` or `aplay` |
| `announce` | shared: what the tray announces, each thing once | |

Every Linux dependency is pure Rust (D-Bus through `zbus`; the file pickers through the desktop portal), so building needs no `-devel` packages beyond a C compiler for SQLite, and the program needs no GTK or Qt.

## Paths

| What | Where |
|---|---|
| Config, keys, history, logs | `$XDG_DATA_HOME/antarshare`, normally `~/.local/share/antarshare` |
| Received files | the desktop's Downloads folder (`XDG_DOWNLOAD_DIR` in `~/.config/user-dirs.dirs`, in the user's language) + `/AntarShare` |
| Start at sign-in | `~/.config/autostart/antarshare[-profile].desktop` |
| The device's name | the computer's host name |

## The key

Windows encrypts the device key with DPAPI. Linux has no equivalent that works without a desktop keyring, so the key is kept as on Android: plain bytes in `key.dat`, a file only this user may read (mode `0600`, in a folder of mode `0700`), the way `ssh` keeps its keys.

## The window and the tray

Closing the window hides it to the tray, as on Windows, **if there is a tray**. KDE Plasma, Xfce, Cinnamon, MATE and Budgie show StatusNotifierItem icons; GNOME shows them only with the AppIndicator extension (installed by default on Ubuntu and Fedora's KDE spin, available for RHEL and Fedora Workstation). Without a tray, `tray::start` returns `None` and closing the window minimizes it instead (`window::minimize_on_close`): a hidden window would be listed nowhere, while a minimized one stays in Activities and the window list, and files keep arriving. Until the window has the focus again it counts as out of sight, so what arrives notifies and stays unread. Starting AntarShare from the apps again shows the window (`instance.rs`); Wayland can't bring back a minimized window, so the app makes it again. Clicking a notification opens it, and the power button at the bottom of the sidebar quits. Started at sign-in, AntarShare is hidden until it is opened from the apps.

Notifications work with or without a tray: a message or a request that arrives while the window is hidden shows the desktop's notification, and clicking it opens that conversation. Their text is escaped, since notification servers read a little HTML.

Wayland doesn't let programs place their own windows, so the window opens where the desktop puts it. The window's icon and name come from `antarshare.desktop`, matched through the app id (`slint::set_xdg_app_id("antarshare")`).

The Quit in the tray menu shows the window and asks there, like the window's own Quit (Windows uses a message box for it).

## Copy, paste and drop

Ctrl+V of files copied in the file manager reads the clipboard's file list (`text/uri-list`) through `arboard`, which uses X11; GNOME and KDE keep the X11 clipboard in step with Wayland's. GNOME Files under Wayland ends the last path with a carriage return there, which `clipboard_linux.rs` drops. Dropping files on the window works under X11 and Wayland; winit 0.30 has no drag and drop on Wayland, so `vendor/winit` adds it (`PATCHED.md`).

## Light and dark

**System** follows the desktop portal's colour scheme (`org.freedesktop.appearance color-scheme`), which GNOME and KDE set, and otherwise a GTK theme with "dark" in its name. It is read on a thread of its own every few seconds, so the window never waits for it.

## The firewall

Most Linux desktops let AntarShare's ports through. Where firewalld (Fedora, RHEL) or ufw (Ubuntu) is installed, the .deb and .rpm open the default ports when installed and close them when removed, as Windows Setup does (`packaging/linux/debian/postinst` and `prerm`, which the .rpm runs too); they leave `/var/lib/antarshare/firewall` behind so the app knows. For other ports, or after the AUR package (Arch leaves the firewall to the person), the card in Settings → Network offers **Allow**, which opens the two ports, for now and after a restart, asking for the administrator password through polkit (`pkexec`), the way Windows shows UAC. Neither firewall's rules can be read without that password (RHEL's `firewall-cmd` asks for it even to read), so AntarShare only asks systemd whether firewalld runs, and remembers which ports it opened in `firewall.txt` next to the config; a card for ports opened some other way offers Allow, which is harmless to repeat. The app never changes the firewall on its own.

## Working on a folder together

Phase 2. The shared-folder engine compiles on Linux, but `cowork::init` doesn't start it there, because two things are Windows-specific:

- **Watching the folder.** Windows has `ReadDirectoryChangesW` for a whole tree; Linux needs inotify, one watch per folder, added as folders appear, with an overflow meaning "look at everything".
- **Files open in another program.** Windows refuses to open a file that is being edited with write sharing, which tells AntarShare to wait; Linux doesn't lock files, so a document being edited has to be recognised another way (the editors' lock files, such as LibreOffice's `.~lock.*#`).

## Packages

`.github/workflows/linux.yml` builds them when a release is published (or by hand from the Actions tab, giving the release's tag) and attaches them to the release:

- `antarshare_<version>-1_amd64.deb` (`cargo deb -p antarshare-app`) and `antarshare-<version>-1.x86_64.rpm` (`cargo generate-rpm -p app`), described in `app/Cargo.toml`: the program in `/usr/bin`, `packaging/linux/antarshare.desktop` in `/usr/share/applications`, `website/logo.svg` as the icon in `/usr/share/icons/hicolor/scalable/apps`. Their dependencies are written out there: besides the C library, fontconfig and xkbcommon, which the program loads when it starts.
- `PKGBUILD` for the AUR's `antarshare-bin`, made from `packaging/linux/PKGBUILD.in` with the release's version and the `.deb`'s checksum; it unpacks the `.deb`. Publishing it: clone `ssh://aur@aur.archlinux.org/antarshare-bin.git` (needs an AUR account with an SSH key), put the `PKGBUILD` in, run `makepkg --printsrcinfo > .SRCINFO`, commit and push.

They're built in the `manylinux_2_28` container (AlmaLinux 8), so the program runs on distributions whose C library is glibc 2.28 or newer: RHEL 8 and 9, Debian 10, Ubuntu 20.04 and everything newer.

Building needs no `-devel` packages: the font library loads fontconfig when the program starts (`fontique`'s `fontconfig-dlopen`, switched on in `app/Cargo.toml`), and Wayland and X11 are loaded the same way. The window, tray and notifications talk to the desktop over D-Bus in Rust.

## Testing

`cargo test` runs on Linux too; the co-work tests and the ones that need Windows-only behaviour are Windows only. The app is tried in a RHEL 9 virtual machine (VirtualBox): a bridged adapter makes it a device on the network like any other, and a host-only adapter (192.168.56.x) keeps it reachable over SSH from the PC when the Wi-Fi changes.

## Order of work

1. **Engine on Linux:** paths, the key, one instance, start at sign-in, the folder button only for Windows devices. *Done.*
2. **Tray, notifications, sound, closing to the tray.** *Done.*
3. **App:** Ctrl+V of files, the firewall card's texts, light and dark. *Done.*
4. Build, test and lint on Linux and Windows. *Done.*
5. Packages and the GitHub Action; a Linux download on the website.
6. Trying it in the VM with a Windows PC and a phone.
7. Phase 2: working on a folder together.
