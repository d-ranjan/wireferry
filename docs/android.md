# Android app

WireFerry for Android phones: one more device on the network. It runs the Rust engine (`src/lib.rs`) as a native library under its own UI in Kotlin and Jetpack Compose. Android 12 (API 31) or newer, 64-bit phones. The APK is installed by hand, not from the Play Store, and gets **All files access**. Like the PCs, it needs no internet and uses no Google services.

The phone does what chat does on a PC: finding devices and being found, files and folders (several streams, resuming), messages with editing and deleting, encryption and confirming a changed key, contacts and **Only contacts**, history and search. It leaves out co-work, Send to many, single instance, start at sign-in, the tray, the firewall card and profiles.

## How it fits together

```
┌──────────────────────── Android app (APK) ─────────────────────────┐
│  Kotlin / Compose UI      WireFerryService (foreground service)      │
│        │   reads views, calls actions          │ locks, notifications│
│        └──────────────┬────────────────────────┘                    │
│                 uniffi Kotlin bindings                              │
│ ─────────────────────── libwireferry_android.so ──────────────────── │
│                 android/rust  (bridge crate: views, actions, events)│
│                       │                                             │
│                 wireferry (the engine)                              │
│   discovery · send · recv · secure · history · model · proto        │
└─────────────────────────────────────────────────────────────────────┘
```

Kotlin reads plain snapshots ("views") and calls actions; Rust calls back when something changed. The wire protocol is the PCs': a phone's announcement says `"os": "android"`, and PCs then show a phone icon and no **Work on a folder together** button (`Contact::is_phone`, `src/view/contacts.rs`).

## The engine on Android

What only Android has is `#[cfg(target_os = "android")]` (`src/platform.rs`); the desktop modules (`cowork`, `tray`, `window`, `instance`, `autostart`, `firewall`, `sound`) aren't compiled. The differences:

- **Paths and name.** Kotlin passes them once, before anything starts (`platform::init`): data in `Context.filesDir` (config, key, `devices.json`, history), logs in `filesDir/logs`, received files in `Download/WireFerry`. The name is `Settings.Global.DEVICE_NAME`, or `Build.MODEL` when that is empty.
- **Logs** also go to logcat (tag `WireFerry`, through the system's `liblog`).
- **Small functions:** the UDP socket is a plain `socket2` one, `free_space` uses `statvfs`, and `open`/`reveal` don't exist (Kotlin opens files).
- **Co-work requests** get the "Working on folders together isn't available" error. The arrival sound is the app's notification sound.
- **The key** is plain bytes in `key.dat` in `filesDir`, the app's private storage, which Android encrypts with the screen lock: about as safe as DPAPI's "this Windows user". Backups are off (`allowBackup="false"`, `dataExtractionRules`), so the key never leaves the phone; a copied key would let another phone pass as this one.

## View logic shared by both UIs

The rules for the device list (online, contacts, unread, `cannot_send()`) and a conversation (order, unread divider, time left, error texts) live in the engine's `src/view/`, so the two apps can't drift apart. The desktop UI and the bridge both call them; what only the desktop needs (Slint types, Explorer) stays in `app/src/ui/`.

## The bridge crate (`android/rust`)

`wireferry-android` (`crate-type = ["cdylib", "lib"]`) depends on `wireferry` and uses [uniffi](https://mozilla.github.io/uniffi-rs/) 0.33 proc macros; `android/uniffi-bindgen` is uniffi's generator at the same version, which reads the built library and writes the Kotlin bindings ([Building](building.md#android)). Both are workspace members but not default members, and both apps share one `Cargo.lock`.

`lib.rs` has what Kotlin calls, `views.rs` the records it gets back:

- `start(paths, device_name, listener)` does what `main.rs` does before the window opens (logging, config, staging cleanup, `Shared::open`, history, `apply_ports`). It runs once per process; later calls return the same `Engine`.
- Views (`home`, `devices`, `conversation`, `transfer`, `settings`, …) are plain copies, safe to keep on the Kotlin side.
- Actions are the ones the desktop's `App::act` makes. A refused one returns `ActionError::Refused { reason }` with the text to show (`ActionException` in Kotlin).
- `Listener` is implemented in Kotlin: `changed` (read the views again), `arrived` (something to notify about) and `placed` (files received or deleted: rescan them).
- Times come as a `When` (milliseconds, "14:05", "Today"), so the phone shows dates as the PC does.

The bridge holds no rules of its own beyond turning model types into records.

### Threads and repaints

- The engine keeps its own threads. Kotlin never blocks them: views are copied under `model::lock` and returned at once.
- Change notifications wake the bridge's own thread (`bridge-events`), which calls the `Listener` at most about 10 times a second, so the engine's threads never wait for Kotlin. Kotlin reads the views on a background dispatcher and publishes them as `StateFlow`s.
- While a transfer runs, the chat screen reads `transfer(id)` every 250 ms for its progress.
- `Arrival` events report each thing once, and only what happens while the app runs, not what history loads.

## The Android app (`android/app`)

Kotlin, Jetpack Compose, Material 3, `minSdk 31`, `targetSdk 36` (so screens draw edge to edge and must work in any orientation). No Play services or network libraries: all networking happens in Rust. The launcher icon is the PC's (`src/icon.rs`) as an adaptive icon.

### Screens

The PC app's wording and colours: `ui/ChatColors.kt` is the PC's `palette(dark, accent)`, and `ui/theme/Theme.kt` turns it into the Material theme.

1. **Devices:** the list (contacts first), warnings, contact requests, **Let people find me**, search by name, and the PC's status line under the phone's name (`view::status`; only Wi-Fi, its own hotspot, Ethernet and USB tethering count as a network). **Quit** asks first with the PC's text (`quit_text`).
2. **Chat:** as on the PC, with **Files** and **Folder** buttons. Files pasted into the message box are sent at once, like Ctrl+V (`contentReceiver`); that works only from apps that put the file itself on the clipboard. **Search** loads older history as far as a result needs (`load_until`).
3. **Confirm the key:** a dialog over any screen, as on the PC.
4. **Settings:** the PC's sections, each page with its own **Save**. Streams aren't shown. With **Play a sound** off, notifications go to a silent channel (`arrivals-quiet`).
5. **Send to:** WireFerry in other apps' Share menu (`ACTION_SEND`, `SEND_MULTIPLE`, any type). Devices it can't send to are greyed with the reason. Shared text goes into the chosen chat's message box.
6. **First start:** one screen lists the missing permissions with one **Allow**: All files access, **Nearby devices** and **Notifications** (both Android 13+). A screen that needs a refused one says so and asks again.

### Storage and permissions

`MANAGE_EXTERNAL_STORAGE`, granted on the system's All files access page and checked at every start (it can be taken back). With it, `/storage/emulated/0/...` paths work with `std::fs`, so the engine's file handling is unchanged: the staging folder, moving into place (a rename, same storage), resuming, deleting.

- The gallery sees new files only after the media scanner has: on `Listener::placed` the app calls `MediaScannerConnection.scanFile`. The staging folder starts with a dot, so the scanner skips it.
- SD cards aren't supported.

### Choosing what to send

The engine takes paths, so `UriPaths.kt` turns picked documents into paths: external storage documents (`primary:Download/x.pdf`), media documents through MediaStore's `DATA` column, and the Downloads provider's `raw:` ids. Anything else (an app's own provider) is copied into `cacheDir/outgoing/<transfer>` and sent from there; the copy is deleted once the transfer can no longer be retried. Shared files go the same way.

### Opening received files

Through a `FileProvider` URI with `ACTION_VIEW`, under the same `util::opens_safely` rule as the PC. Anything else, APKs included, offers **Show in folder**.

### Background, Wi-Fi and the service

A phone cuts an app's network soon after it leaves the screen, so **WireFerryService** is a foreground service (type `connectedDevice`; `dataSync` is cut off after 6 hours a day on Android 15) with a notification ("Ready to receive", or what is being sent). It holds a `MulticastLock`, without which many phones drop broadcasts, and while a transfer runs a partial `WakeLock` and a `WifiLock` (`WIFI_MODE_FULL_HIGH_PERF`), so the screen turning off doesn't slow it.

It runs while the app is open, and after that while a transfer runs. Then the engine stops (`quit`) and the phone leaves the PCs' lists. There's no receiving in the background: that would need a permanent notification and keep Wi-Fi awake.

### Notifications

Two channels: **Transfers** (the service, silent) and **Messages and files**. An arrival while the app isn't in front posts one; tapping it opens that chat. A file waiting for an answer has **Accept** and **Decline** in its notification.

## Network

- The PCs' ports (UDP 41816, TCP 41818); Android needs no firewall setup.
- Permissions: `INTERNET`, `ACCESS_NETWORK_STATE`, `ACCESS_WIFI_STATE`, `CHANGE_WIFI_MULTICAST_STATE`, `WAKE_LOCK`, `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_CONNECTED_DEVICE`, `POST_NOTIFICATIONS`, and `NEARBY_WIFI_DEVICES` with `neverForLocation`. No location permission.
- **Nearby devices** is asked for on Android 13+, so the app keeps working once Android makes apps ask before reaching the local network.
- Addresses come from `getifaddrs` (`if-addrs`), read again for every announcement, so a new Wi-Fi network is noticed within seconds. When the phone is a hotspot, broadcasts go out on the hotspot interface too.

## Building

See [Building](building.md#the-app). Android Studio's **Run** or `.\gradlew assembleDebug` in `android\` builds the Rust library, its bindings and the APK.

- `arm64-v8a` only; `-Pemulator` adds `x86_64` to debug builds. No 32-bit build.
- Two Gradle tasks per variant (`android/app/build.gradle.kts`): `cargoNdk<Variant>` builds the library and `uniffiKotlin<Variant>` generates the bindings, both into `app/build/`, neither committed.
- The bindings reach the library through JNA; `app/src/main/keepRules/rules.keep` stops R8 renaming what JNA finds by name.
- The version is the workspace's (`Cargo.toml`), the same as the PC app's.
- One release key signs every version ([Signing](building.md#signing)): Android installs an update only over the same key.

## Testing

- `cargo test -p wireferry-android` (`android/rust/tests/bridge.rs`) drives two `Engine`s as Kotlin would, over loopback, with a `Listener` that records what it heard.
- **The emulator** sits behind its own network (it is `10.0.2.15`, the PC `10.0.2.2`), so it doesn't see the PC's broadcasts. To try it anyway, run a test engine on the PC listening on `127.0.0.1`: `adb forward tcp:42818 tcp:41818` lets it send to the phone at `127.0.0.1:42818`, and `adb emu redir add udp:41817:41816` carries its announcements in. Discovery itself needs a real phone.
- **On phones:** discovery both ways, also with the phone as hotspot; a 5 GB file and 10,000 small files with the screen off; resuming after Wi-Fi drops; a changed key; a Xiaomi or Samsung phone on default battery settings; Android 12 and the newest version.
