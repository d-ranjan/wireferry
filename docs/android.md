# Android app (design)

A LANShare for Android phones: a plain file transfer and messaging app that is one more device on the network. It reuses the Rust engine (`src/lib.rs`) as a native library and has its own Android UI written in Kotlin and Jetpack Compose. This page is the design, with the decisions taken so far (see [Decisions](#decisions)). Nothing on it is built yet, and building it is postponed: no code changes for it until that is decided.

## Scope

The phone does what chat does on a PC:

- finds devices on the network and is found by them;
- sends and receives files and folders (several streams, resuming a failed transfer);
- text messages, editing them, **Delete for me** and **Delete for everyone**;
- encryption, remembered keys, and confirming a changed key with a number;
- contacts, contact requests, and **Only contacts** / **Let people find me**;
- conversation history, with **Show earlier**. Searching a conversation comes later; the engine's search stays compiled, since history needs it, so adding it later is UI and one bridge function.

It leaves out co-work, updates, single instance, start at sign-in, the tray, the firewall card, profiles and **Send to everyone** (which only the update master can do).

Target: Android 12 (API 31) and newer, on 64-bit phones. The APK is installed by hand ("sideloaded"), not from the Play Store, and gets **All files access**. Like the PCs, it needs no internet and uses no Google services.

## How it fits together

```
┌──────────────────────── Android app (APK) ─────────────────────────┐
│  Kotlin / Compose UI      LanShareService (foreground service)      │
│        │   reads views, calls actions          │ locks, notifications│
│        └──────────────┬────────────────────────┘                    │
│                 uniffi Kotlin bindings                              │
│ ─────────────────────── liblanshare_android.so ──────────────────── │
│                 android/rust  (bridge crate: views, actions, events)│
│                       │                                             │
│                 lanshare (the engine, unchanged in kind)            │
│   discovery · send · recv · secure · history · model · proto        │
└─────────────────────────────────────────────────────────────────────┘
```

The engine already keeps the UI apart: the UI only reads `Shared` and asks for changes. On Android that boundary becomes the bridge between Rust and Kotlin. Kotlin reads plain snapshots ("views") and calls actions; Rust calls back when something changed.

The wire protocol doesn't change. A PC sees the phone as an ordinary device whose announcement says `"os": "android"`, which `std::env::consts::OS` already gives. `util::os_label` already shows it as "Android".

## Engine changes

All of them keep the Windows build exactly as it is. Windows 7 included, Windows still compiles the same code.

### Which platform compiles what

One rule: what only the desktop app has is `#[cfg(windows)]`, and what only Android has is `#[cfg(target_os = "android")]`. No Cargo features. That way there is no third combination to test.

| Module | Windows | Android |
|---|---|---|
| `proto`, `send`, `recv`, `secure`, `history`, `search`, `model` | yes | yes |
| `discovery`, `config`, `logging`, `util` | yes | yes, with small per-platform parts (below) |
| `cowork`, `update` | yes | no |
| `tray`, `window`, `instance`, `autostart`, `firewall`, `sound`, `icon` | yes | no |
| `platform` (new, Android only) | no | yes |

- `lib.rs`: `compile_error!` becomes `#[cfg(not(any(windows, target_os = "android")))]`, and the desktop-only modules get `#[cfg(windows)]`.
- `Cargo.toml`: `egui`, `egui_software_backend`, `rfd`, `winreg`, `windows-sys` and `egui-phosphor` move to `[target.'cfg(windows)'.dependencies]`. Only the binary uses them, and the binary is never built for Android. `libc` and `android_logger` go under `[target.'cfg(target_os = "android")'.dependencies]`.

### `Shared`

- `cowork`, `update_master` and `updater` become `#[cfg(windows)]` fields. So do `is_update_master` and the cowork call in `remove_contact`. `only_contacts()` on Android is just `visible_to == Contacts`.
- `chime()` is Windows only. On Android the bridge reports "something arrived" (below), and the app plays the notification sound when it isn't in front.

### Requests the phone doesn't take

`recv::handle` keeps all its checks. Only two branches differ on Android:

- `Request::Cowork` answers with the existing "Working on folders together isn't available" error, the path `receive_cowork` already takes when `Shared::cowork` isn't set.
- `secure::Accepted::Update` closes the connection. The phone is never the update master, so no PC asks it for an update.

`discovery` reads the announcement's `update` field only on Windows. The phone ignores it.

### Paths and the device name

On Windows everything is found through `%APPDATA%`, known folders and the host name. On Android, Kotlin knows these and passes them in once, before anything starts:

```rust
// src/platform.rs (Android only)
pub struct Paths {
    pub data: PathBuf,        // Context.filesDir: config, key, devices.json, history.db
    pub logs: PathBuf,        // filesDir/logs
    pub downloads: PathBuf,   // /storage/emulated/0/Download
}
pub fn init(paths: Paths, device_name: String);   // stored in a OnceLock
```

- `config::data_file` uses `platform::paths().data` on Android (no profiles there). `default_download_dir()` becomes `Download/LANShare`.
- `Config::default()` takes the name from `platform::device_name()`: the phone's name from `Settings.Global.DEVICE_NAME`, or `Build.MODEL` if that is empty. On Android, `hostname` is just "localhost".
- `logging` writes the same `lanshare.log` under `paths().logs` and also to logcat (`android_logger`). The rule stays: never log message texts or file contents.

### Small per-platform functions

| Function | Windows (unchanged) | Android |
|---|---|---|
| `discovery::new_udp_socket` | `WSASocketW` without the no-inherit flag (for Win7) | `Socket::new(IPV4, DGRAM, UDP)` |
| `discovery::interfaces` | `if-addrs` | `if-addrs`, or the list Kotlin passes in (see [Network](#network)) |
| `util::free_space` | `GetDiskFreeSpaceExW` | `libc::statvfs` (`f_bavail * f_frsize`) |
| `util::open`, `reveal`, `map_file` | Explorer, file mapping | not compiled: only the desktop UI uses them, and Kotlin opens files itself |
| `config::documents_folder` | known folder | not compiled (co-work only) |

### The key: no DPAPI

`secure::identity` keeps `key.dat`, but on Android it stores the key as plain bytes in `filesDir`, which is the app's private storage:

- No other app can read it. Every phone with Android 10 or newer encrypts that storage with the screen lock (file-based encryption), so it is about as safe as DPAPI's "this Windows user".
- The manifest turns backups off (`android:allowBackup="false"` plus `dataExtractionRules` excluding everything), so the key never leaves the phone. A copied key would let another phone pretend to be this one.

`protect`/`unprotect` become Windows only. If stronger storage is wanted later, the Android Keystore can wrap the key without changing anything else.

## View logic shared by both UIs

Some UI-independent logic lives in the desktop binary today: `ui/contacts.rs` (the device list with online state, contact state, unread counts, `cannot_send()`, `target()`) and the timeline builder in `ui/chat/mod.rs`. The phone needs the same rules. Re-implementing them in Kotlin would let the two apps drift apart (which devices show, why sending is refused).

**Proposal:** move them unchanged into the library as `src/view/` (`view::contacts`, `view::timeline`), with their tests. The desktop UI calls them from there, and the bridge turns their results into uniffi records. Screenshot renders prove the move changed nothing visible (see [Testing](testing.md)).

## The bridge crate (`android/rust`)

A new crate `lanshare-android` (`crate-type = ["cdylib"]`) depends on `lanshare` and uses [uniffi](https://mozilla.github.io/uniffi-rs/) proc macros to generate the Kotlin bindings. The repository root becomes a workspace with `default-members = ["."]`, so the commands in `CLAUDE.md` work as before, and both apps share one `Cargo.lock` (the same versions of `snow`, `rusqlite` and the rest).

### What Kotlin can call

```rust
#[uniffi::export]
fn start(paths: Paths, device_name: String, listener: Arc<dyn Listener>) -> Arc<Engine>;

impl Engine {
    // Views: plain copies, safe to keep on the Kotlin side.
    fn devices(&self) -> Vec<DeviceView>;              // view::contacts
    fn conversation(&self, uuid: String) -> ConversationView;   // view::timeline, newest page
    fn show_earlier(&self, uuid: String);
    fn transfer(&self, id: String) -> Option<TransferView>;     // progress, cheap
    fn pairings(&self) -> Vec<PairingView>;
    fn contact_requests(&self) -> Vec<ContactRequestView>;
    fn warnings(&self) -> Vec<String>;
    fn take_toasts(&self) -> Vec<String>;
    fn settings(&self) -> SettingsView;

    // Actions: the same engine calls App::apply makes on the PC.
    fn send_files(&self, uuid: String, paths: Vec<String>) -> Result<(), CannotSend>;
    fn send_text(&self, uuid: String, text: String) -> Result<(), CannotSend>;
    fn edit_message(&self, uuid: String, id: String, text: String);
    fn delete_for_me(&self, id: String, delete_files: bool) -> Result<(), String>;
    fn delete_for_everyone(&self, uuid: String, id: String);
    fn retry(&self, transfer_id: String);
    fn cancel(&self, transfer_id: String);
    fn decide(&self, transfer_id: String, accept: bool);
    fn confirm_key(&self, uuid: String);                       // send::pair
    fn submit_number(&self, uuid: String, number: String) -> bool;
    fn close_pairing(&self, uuid: String);
    fn ask_contact(&self, uuid: String);
    fn answer_contact(&self, uuid: String, accept: bool);
    fn withdraw_contact(&self, uuid: String);
    fn remove_contact(&self, uuid: String);
    fn let_people_find(&self);
    fn mark_seen(&self, uuid: String);
    fn clear_conversation(&self, uuid: String);
    fn save_settings(&self, settings: SettingsView);           // applies ports like the PC does
    fn network_changed(&self, interfaces: Vec<Interface>);
    fn quit(&self);                                            // flush history, stop threads
}

#[uniffi::export(with_foreign)]
trait Listener: Send + Sync {
    fn changed(&self);                 // Shared::notify()
    fn arrived(&self, event: Arrival); // a message, an incoming transfer, a request, a pairing
    fn placed(&self, paths: Vec<String>);   // files moved into place or deleted: rescan them
}
```

`start` does what `main.rs` does before the window opens: `platform::init`, `Config::load`, `recv::clean_staging`, `Shared::open`, `history::init`, `send::start_outbox` (harmless: only the master creates waiting items) and `apply_ports`.

### Threads and repaints

- The engine keeps its own threads (listener, announce/discover, per-transfer streams and writer, history writer). Kotlin never blocks them: views are copied under the existing `model::lock` and returned at once.
- `changed()` can arrive many times a second. The Kotlin side merges these into at most about 10 refreshes per second and reads views on a background dispatcher, then publishes them to Compose as `StateFlow`s.
- While a transfer runs, the chat screen reads `transfer(id)` every 250 ms for its progress, the same way the desktop keeps repainting while it's busy.
- `Arrival` events let the app post notifications (only while it isn't in front) without reading every view.

The bridge holds no logic of its own beyond turning model types into records. Rules stay in the engine and `view::`, so the PC and the phone behave the same.

## The Android app (`android/app`)

Kotlin, Jetpack Compose, Material 3, `minSdk 31` (Android 12), `targetSdk 36` (Android 16). Targeting 36 means the screens draw edge to edge, behind the status and navigation bars, and must also work on tablets and foldables in any orientation. No Google Play services, no Firebase, no network libraries: all networking happens in Rust.

### Screens

The same plain wording as the PC app, without technical explanations.

1. **Devices**: the device list (online first, unread badges, contact marks), the warning banner (for example a port that couldn't be bound), and open contact requests. A **Let people find me** button appears while set to **Only contacts**.
2. **Chat**: messages and transfer bubbles with progress, Accept/Decline for incoming items, Retry, Cancel, open a received file, long-press for Edit / Delete for me / Delete for everyone, Show earlier. The composer has a text field, a **Files** button and a **Folder** button.
3. **Confirm the key**: the number to read out, or the field to type it in (`Pairing`).
4. **Settings**: name, download folder, ask before receiving, Who can see me (Everyone / Only contacts), replace files with the same name, keep history, ports. These are the existing `Config` fields, shown only where they make sense on a phone. Streams, announce interval and offline-after keep their defaults and aren't shown. There is no appearance setting: the app follows the phone's light/dark mode and takes its colours from the phone (Material You dynamic colours, available on every Android 12+ phone). LANShare's cyan is only in the app icon. `Config::appearance` and `accent` are ignored on Android.
5. **First start**: asks, one at a time, with one plain sentence each:
   - **All files access**: "to save received files to Download and send any file";
   - **Nearby devices** (Android 13+, see [Network](#network)): "to find the computers on your Wi-Fi";
   - **Notifications** (Android 13+; granted already on 12): "to tell you when something arrives".

   If one is refused, the screen that needs it says so and has a button to ask again.

### Storage and permissions

One way on every supported version: `MANAGE_EXTERNAL_STORAGE`, which the person grants on the system screen opened with `ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION`. The app checks `Environment.isExternalStorageManager()` at every start, because the person can take it back in the system settings.

With it, `/storage/emulated/0/...` paths work with `std::fs`, so the engine's file handling stays the same: the hidden `.lanshare-incoming-<id>` staging folder, moving files into place, resuming, `placed`, delete. The staging folder and `Download/LANShare/<device>` are on the same storage, so the move into place is a rename, as on Windows.

Two things specific to Android:

- **The gallery and other apps** only see new files after the media scanner has looked at them. On `Listener::placed`, the app calls `MediaScannerConnection.scanFile` for those paths. That covers both received files and files removed by Delete. The staging folder starts with a dot, so the scanner skips it while a transfer runs.
- **Speed**: since Android 11, shared storage goes through a FUSE layer. Throughput has to be measured on real phones (see [Testing on phones](#testing-on-phones)). The engine's 4 MB chunks and single in-order writer already suit it.

Files on an SD card are not part of version 1, which keeps permissions and paths simple.

### Choosing what to send

The engine takes paths. Kotlin turns what the person picked into paths:

- **Files** opens the system picker (`ACTION_OPEN_DOCUMENT`, several at once). **Folder** opens `ACTION_OPEN_DOCUMENT_TREE`.
- `UriPaths.kt` turns the result into a path:
  - external storage documents (`primary:Download/x.pdf`) map to `/storage/emulated/0/Download/x.pdf`;
  - media documents (`image:123`) and MediaStore URIs map through MediaStore's `DATA` column, which is readable with All files access;
  - the Downloads provider's `raw:/storage/...` ids map to the path after `raw:`.
- **Anything else** (an app's own provider) is copied into `cacheDir/outgoing/<transfer>` first and sent from there. The copy is deleted once the transfer has finished and can no longer be retried.
- **Share to LANShare**: the app is a share target (`ACTION_SEND` / `ACTION_SEND_MULTIPLE` for `*/*`). It resolves the URIs the same way, then asks which device to send to.

### Opening received files

Tapping a received file opens it with `ACTION_VIEW` through a `FileProvider` URI and `FLAG_GRANT_READ_URI_PERMISSION`. The same `util::opens_safely` rule applies (the bridge exposes it). Anything else, APKs included, offers **Show in folder**, which opens the system Files app at that folder.

### Background, Wi-Fi and the service

A phone stops an app's network access soon after it leaves the screen. **LanShareService** is a foreground service with a permanent notification ("Ready to receive" / "Sending 3 files to Ana · 45%"). While it runs:

- it holds a `WifiManager.MulticastLock`, without which many phones drop broadcast packets, so discovery wouldn't see anyone;
- while a transfer runs, it also holds a partial `WakeLock` and a `WifiLock` (`WIFI_MODE_FULL_HIGH_PERF`; `LOW_LATENCY` only works while the screen is on), so the screen turning off doesn't slow or stop the transfer. `HIGH_PERF` is deprecated since Android 14; testing on phones shows whether it still matters there;
- it uses the `connectedDevice` service type (allowed by `CHANGE_WIFI_MULTICAST_STATE`). The `dataSync` type would be cut off after 6 hours a day on Android 15.

When it runs:

- **always while the app is open**, and **while a transfer runs** after the person has left the app;
- after that, the engine stops (`quit`) when the app is swiped away or **Quit** is chosen in the notification, so the phone disappears from the PCs' lists.

That gives the "simple file transfer app" behaviour: open the app to be found, leave it while something is being sent. There is no receiving in the background: once the app is closed and nothing is being sent, the phone is gone from the network until it is opened again. That avoids a permanent notification and the battery cost of keeping Wi-Fi and the service awake.

Some brands (Xiaomi, Oppo, Vivo, Huawei, Samsung) stop even foreground services to save battery. Settings gets a line **Keep running in the background** that opens the phone's battery settings for LANShare. Nothing is changed for the person.

### Notifications

There are two channels: **Transfers** (the service notification, silent) and **Messages and files** (with sound). An `Arrival` while the app isn't in front posts a notification. Tapping it opens that chat (the same idea as `Shared::open_conversation`). Incoming transfers that wait for Accept/Decline get the two buttons right in the notification.

## Network

- **Ports** stay the same: UDP 41816 for discovery and TCP 41818 for transfers, so phones and PCs find each other with default settings. Android needs no firewall setup; ports above 1024 need no permission.
- **Permissions**: `INTERNET`, `ACCESS_NETWORK_STATE`, `ACCESS_WIFI_STATE`, `CHANGE_WIFI_MULTICAST_STATE`, `WAKE_LOCK`, `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_CONNECTED_DEVICE`, `POST_NOTIFICATIONS`, and `NEARBY_WIFI_DEVICES` with `android:usesPermissionFlags="neverForLocation"`. No location permission.
- **Local network protection**: Google has announced that Android will make apps ask before they reach devices on the local network, through the **Nearby devices** permission (`NEARBY_WIFI_DEVICES`). As far as known when this was written, Android 16 only offers it as an opt-in for testing, and a later version enforces it. The app asks for the permission from the start on Android 13+ (where it exists), so it keeps working when enforcement arrives. On Android 12 there's nothing to ask. The exact rules are to be checked when building starts, and the app is tested with the restriction switched on.
- **Addresses**: `discovery::interfaces()` must find the Wi-Fi address and netmask, for announcing all IPs and ranking the senders' addresses. `if-addrs` uses `getifaddrs`, which bionic provides. If a phone turns out to report nothing (Android 11+ restricts some of the netlink calls behind it), Kotlin passes the list from `ConnectivityManager.getLinkProperties` through `network_changed`, and `platform` uses that instead. Kotlin calls `network_changed` on every network change anyway, so moving to another Wi-Fi network is noticed at once.
- **Phone as hotspot**: PCs connected to the phone's hotspot are on the hotspot interface (`ap0`/`wlan1`). Broadcasts go to every interface's broadcast address, as on the PC, so this works the same way. It is on the test list.
- **Mobile data**: discovery broadcasts on mobile data reach no one. When no Wi-Fi or Ethernet interface has an IPv4 address, the devices screen says "Connect to Wi-Fi to find devices" instead of an empty list.

## Changes on the PC side

- The chat header hides **Work on a folder together** for a device whose `os` is `"android"`. The engine already refuses such a session with a clear error, but the button shouldn't be there at all.
- The device list shows a phone icon for Android devices.
- `src/view/` moves out of `src/ui/` (above).

There's no protocol change and no `PROTOCOL` bump: a phone running this version talks to PCs running the current version.

## Building

```powershell
rustup target add aarch64-linux-android x86_64-linux-android
cargo install cargo-ndk
cd android
.\gradlew assembleRelease      # runs cargo ndk, uniffi-bindgen, then builds the APK
```

- **ABIs**: `arm64-v8a`, which covers practically every Android 12+ phone, and `x86_64` for the emulator in debug builds. There is no 32-bit (`armeabi-v7a`) build. If a 32-bit phone turns up, adding it is one more `rustup` target and `-t armeabi-v7a`.
- Gradle runs `cargo ndk -t arm64-v8a -o app/src/main/jniLibs build --release -p lanshare-android`, then `uniffi-bindgen generate --language kotlin`. `rusqlite` (bundled) and the other crates build with the NDK's clang; `blake3` uses its `pure` feature as on Windows.
- **Building without internet**: as with the PC build (see [Building](building.md)), `cargo vendor` plus a local Gradle and Maven cache let the APK build on an offline machine.
- **Signing**: one release keystore, kept with the update key. Android only installs an update over an existing app when it is signed with the same key, so losing it means reinstalling (and the phone gets a new device key).
- **Installing**: send `LANShare-<version>.apk` to the phone with LANShare from a PC and open it from the Files app. The phone asks once to allow installing from that app.

## Testing

- **Engine**: the existing tests run unchanged on Windows. The Android-only code (`platform`, `free_space`, the socket) is small and gets unit tests that run on an emulator through `cargo ndk test` or `cargo dinghy`.
- **Bridge**: a Rust test drives `Engine` the way Kotlin would, against a second `Shared` on loopback (`recv::start_on` with `LOOPBACK`, as in `tests/transfer.rs`).
- **App**: Compose UI tests for the screens, using a fake `Engine` behind the generated Kotlin interface.

### Testing on phones

The things only real phones show:

- discovery both ways with a PC on the same Wi-Fi, and with the phone as hotspot;
- a 5 GB file and a folder of 10,000 small files in both directions, with the screen off (throughput through FUSE, wake and Wi-Fi locks);
- resuming after Wi-Fi drops during a transfer;
- a key change and confirming it with the number; Only contacts on both sides;
- a Xiaomi or Samsung phone with default battery settings;
- Android 12 (no notification or nearby-devices permission to ask for) and Android 16, with local network protection switched on.

## Order of work

1. **Engine portable** (1–1.5 weeks): `cfg` gating, target-specific dependencies, `platform`, paths, socket, `free_space`, key storage. Checked by `cargo ndk build` and by the Windows and Win7 builds staying unchanged.
2. **`src/view/` moved** (2–3 days), proven with screenshot comparisons.
3. **Bridge** (~1 week): uniffi API, `Listener`, the bridge test.
4. **App skeleton** (~1 week): service, locks, permissions, devices list, and a first file going PC → phone.
5. **Chat screen and the rest of the UI** (2.5–3.5 weeks): transfers, messages, pairing, contacts, settings, share target, notifications.
6. **PC-side changes** (1–2 days).
7. **Phone testing** (~1 week).

About 6.5–8.5 weeks for one developer in total.

## Decisions

- **Installed by hand with All files access**, Android 12 and newer, 64-bit only.
- **No receiving in the background.** The phone can be reached while the app is open or a transfer runs; after that it leaves the network.
- **Follows the phone's light/dark mode and colours** (Material You), with no appearance or accent setting.
- **No search in the first version.** History and **Show earlier** are in.
- **Postponed.** The design is kept here; no code changes for it, including the PC-side ones and the `src/view/` move, until building the app is decided.
