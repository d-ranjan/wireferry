# Android app (design)

A AntarShare for Android phones: a plain file transfer and messaging app that is one more device on the network. It reuses the Rust engine (`src/lib.rs`) as a native library and has its own Android UI written in Kotlin and Jetpack Compose. This page is the design, with the decisions taken so far (see [Decisions](#decisions)). Building it has started: see [Order of work](#order-of-work) for what is done.

## Scope

The phone does what chat does on a PC:

- finds devices on the network and is found by them;
- sends and receives files and folders (several streams, resuming a failed transfer);
- text messages, editing them, **Delete for me** and **Delete for everyone**;
- encryption, remembered keys, and confirming a changed key with a number;
- contacts, contact requests, and **Only contacts** / **Let people find me**;
- conversation history, with **Show earlier**, and searching a conversation as on the PC.

It leaves out co-work, single instance, start at sign-in, the tray, the firewall card and profiles.

Target: Android 12 (API 31) and newer, on 64-bit phones. The APK is installed by hand ("sideloaded"), not from the Play Store, and gets **All files access**. Like the PCs, it needs no internet and uses no Google services.

## How it fits together

```
┌──────────────────────── Android app (APK) ─────────────────────────┐
│  Kotlin / Compose UI      AntarShareService (foreground service)      │
│        │   reads views, calls actions          │ locks, notifications│
│        └──────────────┬────────────────────────┘                    │
│                 uniffi Kotlin bindings                              │
│ ─────────────────────── libantarshare_android.so ──────────────────── │
│                 android/rust  (bridge crate: views, actions, events)│
│                       │                                             │
│                 antarshare (the engine, unchanged in kind)          │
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
| `cowork` | yes | no |
| `tray`, `window`, `instance`, `autostart`, `firewall`, `sound` | yes | no |
| `icon` | yes | yes (plain Rust; `config` uses its accent colour) |
| `platform` (new, Android only) | no | yes |

- `lib.rs`: `compile_error!` becomes `#[cfg(not(any(windows, target_os = "android")))]`, and the desktop-only modules get `#[cfg(windows)]`.
- `Cargo.toml`: the engine's `winreg`, `windows-sys` and `hostname` are under `[target.'cfg(windows)'.dependencies]`, and `libc` under `[target.'cfg(target_os = "android")'.dependencies]`. Slint, `rfd` and the rest of the window are only in `ui/` and `app/`, which are never built for Android.

### `Shared`

- `cowork` becomes a `#[cfg(windows)]` field, and so does the cowork call in `remove_contact`.
- `chime()` is Windows only. On Android the bridge reports "something arrived" (below), and the app plays the notification sound when it isn't in front.

### Requests the phone doesn't take

`recv::handle` keeps all its checks. Only one branch differs on Android: `Request::Cowork` answers with the existing "Working on folders together isn't available" error, the path `receive_cowork` already takes when `Shared::cowork` isn't set.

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

- `config::data_file` uses `platform::paths().data` on Android (no profiles there). `default_download_dir()` becomes `Download/AntarShare`.
- `Config::default()` takes the name from `platform::device_name()`: the phone's name from `Settings.Global.DEVICE_NAME`, or `Build.MODEL` if that is empty. On Android, `hostname` is just "localhost".
- `logging` writes the same `antarshare.log` under `paths().logs` and also to logcat (tag `AntarShare`, through `__android_log_write` from the system's `liblog`, so no extra crate). The rule stays: never log message texts or file contents.

### Small per-platform functions

| Function | Windows (unchanged) | Android |
|---|---|---|
| `discovery::new_udp_socket` | `WSASocketW` without the no-inherit flag (for Win7) | `Socket::new(IPV4, DGRAM, UDP)` |
| `discovery::interfaces` | `if-addrs` | `if-addrs`, or the list Kotlin passes in (see [Network](#network)) |
| `util::free_space` | `GetDiskFreeSpaceExW` | `libc::statvfs` (`f_bavail * f_frsize`) |
| `util::open`, `reveal` | Explorer | not compiled: only the desktop UI uses them, and Kotlin opens files itself |
| `config::documents_folder` | known folder | not compiled (co-work only) |

### The key: no DPAPI

`secure::identity` keeps `key.dat`, but on Android it stores the key as plain bytes in `filesDir`, which is the app's private storage:

- No other app can read it. Every phone with Android 10 or newer encrypts that storage with the screen lock (file-based encryption), so it is about as safe as DPAPI's "this Windows user".
- The manifest turns backups off (`android:allowBackup="false"` plus `dataExtractionRules` excluding everything), so the key never leaves the phone. A copied key would let another phone pretend to be this one.

DPAPI (`protect`/`unprotect`) is Windows only; `identity`'s `seal`/`unseal` pick DPAPI or plain bytes. If stronger storage is wanted later, the Android Keystore can wrap the key without changing anything else.

## View logic shared by both UIs

The phone needs the same rules as the desktop for the device list (online state, contact state, unread counts, `cannot_send()`, `target()`) and a conversation (its items in order, the unread divider, time left, plain error texts). Re-implementing them in Kotlin would let the two apps drift apart (which devices show, why sending is refused).

So they are in the library, `src/view/` (`view::contacts`, `view::timeline`, `view::search`, `view::status`), moved unchanged from the desktop UI with their tests. The desktop UI calls them from there, and the bridge turns their results into uniffi records. What only the desktop needs stays in `app/src/ui/chat.rs`: how much history is loaded, what a click on a transfer does in Explorer, and the file icons and colours (Slint types).

## The bridge crate (`android/rust`)

The crate `antarshare-android` (`android/rust`, `crate-type = ["cdylib", "lib"]`) depends on `antarshare` and uses [uniffi](https://mozilla.github.io/uniffi-rs/) 0.33 proc macros. `android/uniffi-bindgen` is uniffi's generator at the same version; it reads the built library and writes the Kotlin bindings (see [Building](building.md#android)). Both are workspace members but not default members, so the commands in `CLAUDE.md` work as before, and both apps share one `Cargo.lock` (the same versions of `snow`, `rusqlite` and the rest).

### What Kotlin can call

`src/lib.rs` has the functions, `src/views.rs` the records Kotlin gets. In Kotlin the names are camelCase (`sendFiles`), and `ActionError` becomes `ActionException`.

```rust
fn start(paths: Paths, device_name: String, listener: Arc<dyn Listener>) -> Arc<Engine>; // Android only
fn opens_safely(path: String) -> bool;    // util::opens_safely
fn version() -> String;
fn keep_label(keep: Keep) -> String;  // "7 days", as the PC's Settings say it
fn accents() -> Vec<AccentView>;      // the PC's accent colours, for Appearance

impl Engine {
    // Views: plain copies, safe to keep on the Kotlin side.
    fn home(&self) -> HomeView;                      // name, warnings, Only contacts, being found, appearance and accent
    fn devices(&self) -> Vec<DeviceView>;            // view::contacts, with cannot_send / cannot_pair
    fn conversation(&self, uuid: String) -> ConversationView;  // view::timeline; newest page first time
    fn transfer(&self, id: String) -> Option<TransferView>;    // progress, cheap; `detail` is the PC's line (view::timeline::transfer_detail)
    fn running(&self) -> Vec<TransferView>;        // not finished yet: the service's notification
    fn pairings(&self) -> Vec<PairingView>;
    fn contact_requests(&self) -> Vec<ContactRequestView>;
    fn take_toasts(&self) -> Vec<String>;
    fn settings(&self) -> SettingsView;             // with sound, announce/offline seconds, appearance, accent
    fn about(&self) -> AboutView;                    // version, protocol, device ID
    fn quit_text(&self) -> String;                   // the Quit dialog's text, with running transfers
    fn received_folder(&self, uuid: String) -> String;  // "Open received files"
    fn search(&self, uuid: String, text: String) -> SearchView;  // search::search; marks in UTF-16 units

    // The conversation on screen.
    fn open_conversation(&self, uuid: String);       // notes the unread divider, marks it read
    fn close_conversation(&self);
    fn mark_seen(&self, uuid: String);               // what arrives while it is on screen
    fn show_earlier(&self, uuid: String);
    fn load_until(&self, uuid: String, ms: i64);    // older pages until a search result is loaded

    // Actions: the engine calls the desktop's App::act makes.
    fn send_files(&self, uuid: String, paths: Vec<String>) -> Result<(), ActionError>;
    fn send_text(&self, uuid: String, text: String) -> Result<(), ActionError>;
    fn edit_message(&self, id: String, text: String) -> Result<(), ActionError>;
    fn retry(&self, id: String) -> Result<(), ActionError>;   // a message or a transfer
    fn cancel(&self, id: String);
    fn decide(&self, id: String, accept: bool);
    fn delete_for_me(&self, id: String, delete_files: bool) -> Result<(), ActionError>;
    fn delete_for_everyone(&self, id: String) -> Result<(), ActionError>;
    fn remove_placeholder(&self, id: String);
    fn clear_conversation(&self, uuid: String);
    fn confirm_key(&self, uuid: String) -> Result<(), ActionError>;   // send::pair
    fn submit_number(&self, uuid: String, number: String) -> bool;
    fn close_pairing(&self, uuid: String);
    fn ask_contact(&self, uuid: String) -> Result<(), ActionError>;
    fn answer_contact(&self, uuid: String, accept: bool) -> Result<(), ActionError>;
    fn withdraw_contact(&self, uuid: String) -> Result<(), ActionError>;
    fn remove_contact(&self, uuid: String);
    fn let_people_find(&self);
    fn stop_findable(&self);
    fn save_settings(&self, settings: SettingsView); // applies ports like the PC does
    fn quit(&self);                                  // stores history; then the app ends its process
}

enum ActionError {
    Refused { reason: String },   // plain text to show, e.g. "Ana is offline"
    NotFound,
}

#[uniffi::export(with_foreign)]
trait Listener: Send + Sync {
    fn changed(&self);                     // read the views again
    fn arrived(&self, arrival: Arrival);   // a message, incoming files, a contact request, a key to confirm, a confirmed key
    fn placed(&self, paths: Vec<String>);  // files received or deleted: rescan them
}
```

`start` does what `main.rs` does before the window opens: `platform::init`, `logging::init`, `Config::load`, `recv::clean_staging`, `Shared::open`, `history::init` and `apply_ports`. It runs once per process; later calls return the same `Engine`.

Times come as a `When`: milliseconds, the time ("14:05") and the day label ("Today"), so the phone shows dates exactly as the PC does. Error texts come twice: `reason`, as plain as the desktop shows it, and `detail`, the full text.

Not built yet: `network_changed`. Discovery reads the addresses again for every announcement, so a new Wi-Fi network is picked up within a few seconds anyway. A list from Kotlin is only needed if a phone turns out to report no addresses through `getifaddrs` (see [Network](#network)).

### Threads and repaints

- The engine keeps its own threads (listener, announce/discover, per-transfer streams and writer, history writer). Kotlin never blocks them: views are copied under the existing `model::lock` and returned at once.
- The engine's change notifications don't call Kotlin directly: they wake the bridge's own thread (`bridge-events`), which calls the `Listener` at most about 10 times a second. The engine's threads never wait for Kotlin. Kotlin reads the views on a background dispatcher and publishes them to Compose as `StateFlow`s.
- While a transfer runs, the chat screen reads `transfer(id)` every 250 ms for its progress, the same way the desktop keeps repainting while it's busy.
- `Arrival` events let the app post notifications (only while it isn't in front) without reading every view. Each thing is reported once, and only what happens while the app runs, not what history loads. `placed` reports received files once they are in place, and files **Delete for me** removed.

The bridge holds no logic of its own beyond turning model types into records. Rules stay in the engine and `view::`, so the PC and the phone behave the same.

## The Android app (`android/app`)

Kotlin, Jetpack Compose, Material 3, `minSdk 31` (Android 12), `targetSdk 36` (Android 16). Targeting 36 means the screens draw edge to edge, behind the status and navigation bars, and must also work on tablets and foldables in any orientation. No Google Play services, no Firebase, no network libraries: all networking happens in Rust.

### Icon

The launcher icon is the PC's (`src/icon.rs`): the white bolt with the network symbol on the cyan, as an adaptive icon (`res/drawable/ic_launcher_*.xml`, written from the same shapes), with the bolt alone for themed icons.

### Screens

The same plain wording as the PC app, without technical explanations.

1. **Devices**: the device list (contacts first, unread badges), the warning banner (for example a port that couldn't be bound), and open contact requests. A **Let people find me** button appears while set to **Only contacts**. The lines between rows start after the avatar, as on the PC. Above the list is the PC's **Search devices** field, which filters by name. The top bar shows AntarShare's icon and this phone's name with the PC's status line under it (**Ready to share**, **Not connected to a network**, **Can't receive files**: `view::status`; on a phone only Wi-Fi, a hotspot it runs, Ethernet and USB tethering count as a network, not mobile data, `discovery::on_local_network`), then **Settings** and **Quit AntarShare**, which always asks first with the PC's wording ("this phone", and the transfers that would stop, `quit_text`), then stops like Quit in the notification.
2. **Chat**: messages and transfer bubbles with progress, Accept/Decline for incoming items, Retry, Cancel, open a received file, long-press for Edit / Delete for me / Delete for everyone, Show earlier. The composer has a text field, a **Files** button and a **Folder** button. Files pasted into the text field, or put in by the keyboard, are sent at once, as **Ctrl+V** does on the PC (`contentReceiver`, so the field is the `TextFieldState` kind); pasted text stays in the field. Only apps that put the file itself on the clipboard can be pasted from (a browser's **Copy image**, the keyboard's clipboard); Android's Files app keeps its copies to itself. The emulator passes its clipboard through the computer's as text, so a file can't be pasted there. The top bar has **Search** and **Open received files** (the device's own folder if there is one, else the download folder: `received_folder`, as on the PC). Search lists this conversation's messages and files, newest first and at most 100, with the PC's lines (`view::search::snippet`: "You: ", "File: ", the search words marked); tapping one loads older history as far as needed (`load_until`), scrolls to it and marks it for a moment.
3. **Confirm the key**: the number to read out, or the field to type it in (`Pairing`). A dialog over any screen, worded like the PC's; a chat whose device changed its key has the PC's banner with **Confirm again**. When a device asks while the app is in front its chat opens under the number, as on the PC; in the background a notification does that.
4. **Settings**: a list of the PC's sections with their icons and descriptions (General, Receiving, Privacy, Network, Appearance, About), each a page with its own **Save**, laid out like the PC's: title and hint on the left, the control on the right, in the PC's 40 dp fields with the unit after the number. General: name, download folder (**Change…**), keep history. Receiving: ask before receiving, ask for devices not in contacts, **Play a sound** (with **Test**), replace files with the same name. Privacy: Who can see this phone, as the PC's two tiles (Everyone, Only contacts). Network: the two ports, **Announce every** (1–60 s) and **Show offline after** (2–600 s). Streams keep their default and aren't shown. **Play a sound** plays the phone's notification sound for new messages and files while the app is in front, as the PC does; in the background, notifications go to a second channel without sound while it is off (`Notify`, channel `arrivals-quiet`). **Appearance** is the PC's: System, Light or Dark, and the accent colour (`accents`); the page shows the choice before it is saved. The whole app takes the PC's colours from it (`ui/ChatColors.kt`, the PC's `palette(dark, accent)`, and `ui/theme/Theme.kt` turns it into the Material theme), including the conversation's bubble shapes and file colours (`view::timeline::file_type`, `file_color`, in `ui/Bubbles.kt`). **About** shows the version, protocol, this phone's name and its device ID (`about`).
5. **Send to**: AntarShare in other apps' Share menu (`ACTION_SEND`, `SEND_MULTIPLE`, any type). The screen lists the devices, those it can go to first, the others greyed with the reason; picking one sends the files and opens its chat. Shared text without files goes into that chat's message box instead, to be checked before sending.
6. **First start**: one screen lists what is still missing, with one plain sentence each, and one **Allow**. Android has no single dialog for all three: Allow opens the All files access page, and on return the system's own dialogs ask for the other two, back to back. **Not now** skips them all.
   - **All files access**: "to save received files to Download and send any file";
   - **Nearby devices** (Android 13+, see [Network](#network)): "to find the computers on your Wi-Fi";
   - **Notifications** (Android 13+; granted already on 12): "to tell you when something arrives".

   If one is refused, the screen that needs it says so and has a button to ask again.

### Storage and permissions

One way on every supported version: `MANAGE_EXTERNAL_STORAGE`, which the person grants on the system screen opened with `ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION`. The app checks `Environment.isExternalStorageManager()` at every start, because the person can take it back in the system settings.

With it, `/storage/emulated/0/...` paths work with `std::fs`, so the engine's file handling stays the same: the hidden `.antarshare-incoming-<id>` staging folder, moving files into place, resuming, `placed`, delete. The staging folder and `Download/AntarShare/<device>` are on the same storage, so the move into place is a rename, as on Windows.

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
- **Share to AntarShare**: the app is a share target (`ACTION_SEND` / `ACTION_SEND_MULTIPLE` for `*/*`). It resolves the URIs the same way, then asks which device to send to.

### Opening received files

Tapping a received file opens it with `ACTION_VIEW` through a `FileProvider` URI and `FLAG_GRANT_READ_URI_PERMISSION`. The same `util::opens_safely` rule applies (the bridge exposes it). Anything else, APKs included, offers **Show in folder**, which opens the system Files app at that folder.

### Background, Wi-Fi and the service

A phone stops an app's network access soon after it leaves the screen. **AntarShareService** is a foreground service with a permanent notification ("Ready to receive" / "Sending 3 files to Ana · 45%"). While it runs:

- it holds a `WifiManager.MulticastLock`, without which many phones drop broadcast packets, so discovery wouldn't see anyone;
- while a transfer runs, it also holds a partial `WakeLock` and a `WifiLock` (`WIFI_MODE_FULL_HIGH_PERF`; `LOW_LATENCY` only works while the screen is on), so the screen turning off doesn't slow or stop the transfer. `HIGH_PERF` is deprecated since Android 14; testing on phones shows whether it still matters there;
- it uses the `connectedDevice` service type (allowed by `CHANGE_WIFI_MULTICAST_STATE`). The `dataSync` type would be cut off after 6 hours a day on Android 15.

When it runs:

- **always while the app is open**, and **while a transfer runs** after the person has left the app;
- after that, the engine stops (`quit`) when the app is swiped away or **Quit** is chosen in the notification or the device list, so the phone disappears from the PCs' lists.

That gives the "simple file transfer app" behaviour: open the app to be found, leave it while something is being sent. There is no receiving in the background: once the app is closed and nothing is being sent, the phone is gone from the network until it is opened again. That avoids a permanent notification and the battery cost of keeping Wi-Fi and the service awake.

Some brands (Xiaomi, Oppo, Vivo, Huawei, Samsung) stop even foreground services to save battery. Settings gets a line **Keep running in the background** that opens the phone's battery settings for AntarShare. Nothing is changed for the person.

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

Both done, through `Contact::is_phone` (`src/view/contacts.rs`, from the announcement's `os`):

- The chat header hides **Work on a folder together** for a device whose `os` is `"android"`. The engine already refuses such a session with a clear error, but the button shouldn't be there at all.
- The device list shows a phone icon after an Android device's name (screen readers hear "{name}, phone").

There's no protocol change and no `PROTOCOL` bump: a phone running this version talks to PCs running the current version.

## Building

See [Building](building.md#the-app) for the setup and commands. In short, Android Studio's **Run** or `.\gradlew assembleDebug` in `android\` builds the Rust library, its Kotlin bindings and the APK in one go.

- **ABIs**: `arm64-v8a`, which covers practically every Android 12+ phone, and `x86_64` for the emulator in debug builds built with `-Pemulator`. There is no 32-bit (`armeabi-v7a`) build. If a 32-bit phone turns up, adding it is one more `rustup` target and `-t armeabi-v7a`.
- Two Gradle tasks per variant in `android/app/build.gradle.kts`: `cargoNdk<Variant>` runs `cargo ndk build --release -p antarshare-android` into `app/build/`, and `uniffiKotlin<Variant>` generates the bindings from that library into `app/build/` too. Neither output is committed. The Rust build always runs; Cargo finishes at once when nothing changed. `rusqlite` (bundled) and the other crates build with the NDK's clang; `blake3` uses its `pure` feature as on Windows.
- The bindings call the library through JNA (`net.java.dev.jna:jna`, as an `.aar`, which carries JNA's own native part); `app/src/main/keepRules/rules.keep` stops R8 from renaming what JNA finds by name.
- The app's version is the workspace's (`[workspace.package] version` in `Cargo.toml`), the same as the PC app's.
- **Building without internet**: as with the PC build (see [Building](building.md)), `cargo vendor` plus a local Gradle and Maven cache let the APK build on an offline machine.
- **Signing**: one release keystore, kept safe and off the network. Android only installs an update over an existing app when it is signed with the same key, so losing it means reinstalling (and the phone gets a new device key).
- **Installing**: send `AntarShare-<version>.apk` to the phone with AntarShare from a PC and open it from the Files app. The phone asks once to allow installing from that app.

## Testing

- **Engine**: the existing tests run unchanged on Windows. The Android-only code (`platform`, `free_space`, the socket) is small and gets unit tests that run on an emulator through `cargo ndk test` or `cargo dinghy`.
- **Bridge**: `android/rust/tests/bridge.rs` drives two `Engine`s the way Kotlin would, over loopback (`recv::start_on` with `LOOPBACK`, as in `tests/transfer.rs`), with a `Listener` that records what it heard: `cargo test -p antarshare-android`.
- **App**: Compose UI tests for the screens, using a fake `Engine` behind the generated Kotlin interface.

### The emulator

The emulator sits behind its own network (it is `10.0.2.15`, the PC is `10.0.2.2`), so it doesn't see the PC's broadcasts, and the PC can't reach it. To try receiving anyway, run a test engine on the PC (a temporary test in `tests/`, `Shared::new` with a new uuid each run, listening on `127.0.0.1` with `recv::start_on`):

- `adb forward tcp:42818 tcp:41818` lets it send to the phone at `127.0.0.1:42818`;
- `adb emu redir add udp:41817:41816` carries announcements it sends to `127.0.0.1:41817` into the phone. With an empty `ips` list the phone answers at `10.0.2.2`, which is the PC's `127.0.0.1`, so the device shows as online and the phone could send to it.

A real PC on the same Wi-Fi is still needed for discovery itself.

### Testing on phones

The things only real phones show:

- discovery both ways with a PC on the same Wi-Fi, and with the phone as hotspot;
- a 5 GB file and a folder of 10,000 small files in both directions, with the screen off (throughput through FUSE, wake and Wi-Fi locks);
- resuming after Wi-Fi drops during a transfer;
- a key change and confirming it with the number; Only contacts on both sides;
- a Xiaomi or Samsung phone with default battery settings;
- Android 12 (no notification or nearby-devices permission to ask for) and Android 16, with local network protection switched on.

## Order of work

1. **Engine portable** (done): `cfg` gating, target-specific dependencies, `platform`, paths, socket, `free_space`, key storage, logcat. Checked by `cargo ndk -t arm64-v8a check -p antarshare` (see [Building](building.md#android)) and by the Windows and Win7 builds staying unchanged.
2. **`src/view/` moved** (done), proven by its tests.
3. **Bridge** (done): uniffi API, `Listener`, the bridge test, the Kotlin bindings generated from the Android library.
4. **App skeleton** (done): the Gradle tasks, `AntarShareService` with its locks, the first-start permission screens, the devices list (with Accept/Decline for a waiting transfer and contact requests), notifications, and a first file going PC → phone.
5. **Chat screen and the rest of the UI** (done): transfers, messages, pairing, contacts, settings, share target, notifications.
   - Done, tried on the emulator: the chat (day labels, unread divider, Show earlier), message and transfer bubbles with progress, Accept/Decline, Cancel, Retry, Send again, tapping a received file to open it, the long-press menu (Edit, Copy, Delete for me, Delete for everyone) with the PC's rules, Clear conversation, the composer with Files and Folder (`UriPaths.kt`), and notifications that open their chat.
   - Also done: confirming a changed key, both ways, and declining; contacts as on the PC: the list grouped into Contacts and Others on the network, Add to contacts and Remove from contacts in the chat's menu, the request banners above the chat (Accept/Decline, Waiting… with Cancel), requests on the device list, and their notifications.
   - Settings: opened from the gear on the device list, as a list of the PC's sections (General, Receiving, Privacy, Network, Appearance, About), each a page saved with its own **Save** (leaving with changes asks first; a value out of range can't be saved). See [Screens](#screens) for what each holds.
   - Also: the launcher icon, Quit, search (devices and a conversation), Open received files, the status line under the phone's name, and pasting files into the message box.
   - Sharing from other apps (`Sharing.kt`, `ui/SendTo.kt`).
   - Notifications: a file waiting for an answer has **Decline** and **Accept** in its notification (`Decide.kt`); the service's notification names what runs ("Sending to Ana", the file and the PC's progress line, with a bar) or, for several, "3 transfers in progress" with a line each, read again every second while something runs.
6. **PC-side changes** (done): see [Changes on the PC side](#changes-on-the-pc-side).
7. **Phone testing** (~1 week).

About 6.5–8.5 weeks for one developer in total.

## Decisions

- **Installed by hand with All files access**, Android 12 and newer, 64-bit only.
- **No receiving in the background.** The phone can be reached while the app is open or a transfer runs; after that it leaves the network.
- **Appearance as on the PC**: System, Light or Dark, and the PC's accent colours for the whole app, instead of the phone's colours (Material You); first planned without, added at the user's request.
- **Search as on the PC**: devices by name, and a conversation through the engine's search (it was planned for later, and moved into the first version).
- **UI in Kotlin and Jetpack Compose**, with the engine through uniffi (not Slint on Android).
- **Building started** in December 2026, in the order above.
