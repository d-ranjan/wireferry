# Mac app

WireFerry for Macs: the same app as on Windows and Linux, with the same window (Slint), the same engine and the same network protocol, so Macs, PCs and phones all see each other. This page is the design and what is done; see [Order of work](#order-of-work). It is released from 0.1.9 on, before anyone has tried it on a real Mac: people who find problems report them on GitHub.

## Scope

Everything the Linux app does: finding devices, sending files and folders, messages, history and search, encryption and contacts, the menu-bar icon, notifications, the arrival sound, start at sign-in, one WireFerry per profile, dropping and pasting files, and [working on a folder together](cowork.md).

One disk image, `WireFerry-<version>.dmg`, for Apple-chip and Intel Macs with macOS 11 (Big Sur) or newer. It isn't signed with an Apple developer account or notarized, so macOS asks once before opening it ([Installing](#installing)).

## Which platform compiles what

The Mac versions of the engine's desktop modules live in `src/macos/` and are picked in `src/lib.rs` with `#[cfg_attr(target_os = "macos", path = ...)]`, as the Linux ones are. The window is Slint's on both, so the Mac uses Linux's `window` module as it is. No Cargo features.

| Module | Mac |
|---|---|
| `tray` | a menu-bar icon (`tray-icon`) with Open and Quit; notifications through the notification centre (`notify-rust`) |
| `window` | Linux's (`src/linux/window.rs`): the app passes in what showing it and asking to quit do |
| `instance` | a Unix socket in the data folder (macOS has no abstract socket names); a socket left by a crash accepts nothing, so the next start replaces it |
| `autostart` | a LaunchAgent, `~/Library/LaunchAgents/in.drhost.wireferry.plist` |
| `firewall` | nothing to do ([The firewall](#the-firewall)) |
| `sound` | the same chime, played by `afplay` |
| `cowork::fsx::Watcher` | FSEvents, one stream for the whole folder |

In the app, `clipboard_linux.rs` (`arboard`) serves the Mac too, and the palette asks `defaults read -g AppleInterfaceStyle` for dark mode every few seconds on a thread of its own.

## Paths

- Data (config, keys, history, logs): `~/Library/Application Support/WireFerry`.
- Received files: `~/Downloads/WireFerry`; shared folders: `~/Documents/WireFerry`.
- Profiles add `-<profile>` to file names, as elsewhere.

## The key

As on Linux: `key.dat` readable only by the user (mode 600). The Keychain would ask for permission in ways an unsigned app can't control.

## The window and the menu bar

The icon sits in the menu bar; clicking it shows Open and Quit. macOS wants it made on the main thread once the event loop runs, so `tray::start` only prepares it and the app calls `tray::show_icon` from a timer in the event loop. Closing the window hides it, and WireFerry keeps receiving; the menu-bar icon brings it back.

Known gaps:

- Clicking the Dock icon while the window is hidden doesn't show it (winit doesn't pass macOS's "reopen" on). The menu-bar icon does.
- Clicking a notification brings WireFerry forward but doesn't open the conversation.

## The firewall

macOS's firewall is off unless the person switched it on, and then macOS itself asks whether WireFerry may accept incoming connections. So `firewall::is_allowed` is always true and the Settings card never shows.

On macOS 15 and newer, macOS asks once whether WireFerry may find devices on the local network (`NSLocalNetworkUsageDescription` in `Info.plist`). Without that, discovery and sending fail.

## Working on a folder together

As on Linux, with FSEvents instead of inotify. FSEvents names a folder moved in, or made with files already in it, but not what it holds, so the watcher walks it and reports those too. It reports paths with links resolved (`/private/var/…`), so both that and the folder as given are recognised. When events are lost (`MustScanSubDirs`, dropped events, the folder itself moved) it reports `""` and the whole folder is looked at.

Mac disks usually ignore capitals, like Windows, so two names that differ only in capitals can't occur there.

## Installing

1. Open the `.dmg` and drag WireFerry onto Applications.
2. Open WireFerry from Applications. macOS says it can't check it for malware: press **Done**.
3. In **System Settings → Privacy & Security**, press **Open Anyway** next to WireFerry, then **Open**. That's needed once.
4. Allow it to find devices on the local network when macOS asks.

Running it straight from the disk image works, but start at sign-in waits until it runs from Applications (the disk image's place is gone at the next sign-in).

## Building

`.github/workflows/mac.yml`, on every published release (or by hand, with a tag to attach to), on GitHub's Mac runner:

1. `cargo test --workspace --exclude wireferry-android`.
2. `packaging/macos/build-dmg.sh`: builds for both chips and joins them with `lipo`, adds `packaging/macos/Info.plist` and the icon (`examples/mac_iconset.rs` draws it from `src/icon.rs`, `iconutil` packs it), signs it ad hoc (Apple-chip Macs run nothing unsigned), and makes the disk image with a link to Applications.
3. Attaches the `.dmg` to the release.

A Mac compile check from Windows works with `cargo check --target aarch64-apple-darwin`, if the C parts (SQLite, `ring`) are given a stand-in compiler: nothing is linked, so empty objects do.

## Testing

GitHub's runner runs the tests (engine, encryption, shared folders with the FSEvents watcher) but can't show the window. The window, menu-bar icon, notifications and start at sign-in are tried on a real Mac.

## Order of work

1. The engine builds and its tests pass on a Mac. **Done** (GitHub's Mac runner).
2. The app: window, menu-bar icon, start at sign-in. **Done in code; not yet tried on a Mac.**
3. The disk image, the release workflow, the website's Mac tab. **Done** (0.1.9).
