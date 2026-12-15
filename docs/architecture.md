# Architecture

WireFerry is a Cargo workspace of three packages:

- **The engine** (`wireferry`, the repository root: `src/lib.rs` and everything it declares): discovery, transfers, messages, history and the state they share. It knows nothing about the UI, so it is tested headless.
- **The window** (`wireferry-ui`, in `ui/`): the window made with [Slint](https://slint.dev), `ui/*.slint`, compiled into Rust by `ui/build.rs`. It knows nothing about the engine either: it only shows the `Store` global and reports what the person did.
- **The program** (`wireferry-app`, in `app/`, which builds `wireferry.exe`): `app/src/main.rs` starts the engine and opens the window; `app/src/ui/` is the Rust side that fills the window from the engine's state.

The window is its own package for two reasons. It is most of the program's code, so a change to the engine or to `app/` doesn't compile it again (a `.slint` change still takes a few minutes in release builds). And it is optimised for size rather than speed (`[profile.release.package.wireferry-ui]` in `Cargo.toml`), which saves about 5 MB without slowing the engine.

## Code layout

### Engine

| File | Purpose |
|---|---|
| `src/discovery.rs` | Announcing this PC and listening for others (UDP broadcast on every interface, or only to contacts when hidden) |
| `src/send.rs` | Sending transfers and messages |
| `src/recv.rs` | The listener: receiving transfers and messages, approval, writing to disk |
| `src/proto.rs` | Wire format, path sanitising, chunk scheduling |
| `src/secure/` | Encryption: this PC's key (`identity`), the encrypted connection (`channel`), remembered device keys and contacts (`trust`), confirming a changed key with a number (`pairing`) |
| `src/model/` | State shared by the threads and the UI: `peer`, `transfer`, `message`, and `shared` (the hub that holds them) |
| `src/cowork/` | Shared folders (see [Co-work](cowork.md)): the engine (`mod`), connections (`session`), messages (`wire`), one shared folder's worker (`folder`), decisions, path checks, file helpers and the folder watcher, old versions, database |
| `src/history.rs` | Conversation history in SQLite: retention, paging, search, background writer |
| `src/search.rs` | Search matching (every word, any case) and highlighting; searches memory and history together |
| `src/view/` | What the device list (`contacts`: order, latest activity, unread counts, why sending is refused) and a conversation (`timeline`: its items, the unread divider, time left, plain texts for dates, kinds and errors) show; shared by the window and the phone app |
| `src/platform.rs` | Android only: the app's folders and the phone's name, passed in by the phone app |
| `src/config.rs` | Settings file, profiles, the Downloads folder |
| `src/autostart.rs` | Start at sign-in (registry `Run` key) |
| `src/firewall.rs` | Windows Firewall rules: check, and replace them through one UAC prompt |
| `src/window.rs` | The main window at the Win32 level: closing hides it, showing it again, taskbar flashing |
| `src/tray.rs` | The tray icon, its menu, and notifications while the window is hidden |
| `src/instance.rs` | One WireFerry per profile; a second start shows the running one |
| `src/icon.rs` | The app icon, drawn in code at any size |
| `src/logging.rs` | The log file, crash logging, Windows version for the log |
| `src/util.rs` | Socket tuning, connecting, formatting sizes and durations, opening Explorer |
| `src/linux/`, `src/macos/` | The Linux and Mac versions of `autostart`, `firewall`, `instance` and `tray` (and Linux's `window`, which the Mac shares); see [Linux](linux.md), [Mac](mac.md) |

### Android

The phone app ([Android app](android.md)):

| File | Purpose |
|---|---|
| `android/rust/` | `wireferry-android`, the bridge Kotlin calls through uniffi: `lib.rs` (`start`, `Engine`'s views and actions, `Listener`), `views.rs` (the records), `events.rs` (change notifications to `Listener` calls) |
| `android/uniffi-bindgen/` | uniffi's generator, for the Kotlin bindings |

### UI

The window (`ui/`, Slint):

| File | Purpose |
|---|---|
| `ui/app.slint` | The window: sidebar, conversation and side panels, dialogs on top |
| `ui/data.slint` | `Store`: everything the window shows, and `Store.act`, through which it reports what the person did |
| `ui/theme.slint` | `Pal`, the colours (filled from Rust), and the icon fonts |
| `ui/icons.slint` | The Phosphor icons used, by name (generated from egui-phosphor's code points) |
| `ui/widgets.slint` | Reusable pieces: buttons, avatars, switches, banners, the dialog frame, the drop-down list (`Choice`), the number field (`NumberField`), menus (`MenuFrame`, `MenuRow`) |
| `ui/sidebar.slint` | Left panel: this PC, warnings, search, device rows |
| `ui/chat.slint` | The conversation: header, banners, timeline, message box; the start screen |
| `ui/bubbles.slint` | Day labels, the unread divider, message and transfer bubbles |
| `ui/panels.slint` | The search panel and a shared folder's panel |
| `ui/dialogs.slint` | Quit, clear, delete, remove contact, confirm a key, shared folder dialogs; the drop target, toasts |
| `ui/many.slint` | The Send to many dialog |
| `ui/settings.slint` | The Settings window and its pages |
| `ui/fonts/` | The Phosphor icon fonts, built into the program |

The Rust side (`app/src/`):

| File | Purpose |
|---|---|
| `app/src/main.rs` | Startup: the firewall and autostart switches, the single instance, the engine, the tray, then the window |
| `app/src/ui/mod.rs` | Creates the window; runs actions (`act`) and refreshes; drag-and-drop, file pickers, font fallbacks |
| `app/src/ui/app.rs` | The `App`: the window's state, and what each action does (`App::act`) |
| `app/src/ui/refresh.rs` | Fills `Store` from the shared state (`App::refresh`) |
| `app/src/ui/chat.rs` | The conversation on the desktop: how much history is loaded, what a click on a transfer does, file icons |
| `app/src/ui/many.rs` | Send to many: who is ticked, and which devices can be |
| `app/src/ui/cowork.rs` | Shared folders: the open panel, its dialogs, a folder's state in words |
| `app/src/ui/draft.rs` | The values being edited in Settings |
| `app/src/ui/background.rs` | The firewall check and the sound test, which run on their own threads |
| `app/src/ui/palette.rs` | Light and dark colours, avatar colours and initials |
| `app/src/ui/icons.rs` | The same icons for the Rust side (generated) |
| `app/src/ui/clipboard.rs` | Copying a message's text |

### Other

| Path | Purpose |
|---|---|
| `tests/transfer.rs` | End-to-end tests over loopback |
| `tests/cowork.rs` | End-to-end tests of shared folders: two engines in one process |
| `tools/` | Windows 7 build, installer build, import checker |
| `installer/` | The Inno Setup script |
| `ui/build.rs`, `ui/src/lib.rs` | Compiles the window (`ui/*.slint`) into the `wireferry-ui` crate |
| `app/build.rs` | Embeds the icon and the application manifest in the program |
| `vendor/winit/` | winit with the 32-bit drag-and-drop fix |
| `vendor/i-slint-backend-winit/` | Slint's winit backend, fixed for Windows 7: no Windows 10 function at startup, and the whole window presented on every redraw (see [Building](building.md#the-windows-7-build)) |
| `vendor/windows-core/`, `vendor/windows-result/` | Fixed to import nothing Windows 7 lacks |
| `vendor/i-slint-renderer-software/` | Slint's software renderer, fixed so thin borders on rounded shapes (chips, pill buttons) are drawn without beads |

## Shared state

Everything the threads and the UI share lives in one `model::Shared`, behind an `Arc`: the config, the known devices, the transfers and messages, warnings, the history database, this PC's key, the remembered device keys and contacts, open contact requests and key confirmations. Lists are behind mutexes; progress counters are atomics, so transfers never wait for the UI.

A transfer or message is created by the engine and updated in place while it runs. Whenever something visible changes, the engine calls the notifier the UI installed, which refreshes the window; while a transfer runs it is also refreshed ten times a second, to show progress kept in atomics.

## Threads

| Thread | Lives | Does |
|---|---|---|
| UI | the whole run | Refreshes and draws the window; handles everything the user does |
| `announce` / `discover` | the whole run | Broadcast this PC's presence; record other devices |
| `listen` | the whole run | Accepts connections on the transfer port |
| `recv` | one per connection | Reads a transfer stream, a message, a contact request or a key confirmation (which shows its number for up to 5 minutes) |
| `write` | one per incoming transfer | Writes the received chunks to disk, in order |
| `send` | one per outgoing transfer | Connects, then runs one thread reading the files and one per stream sending them (see below) |
| `message` | one per outgoing message | Delivers it and waits for the reply |
| `contact` | one per contact request or answer sent from here | Connects, sends it, and records the answer |
| `pair` | one per key confirmation started here | Connects, asks, and checks the numbers the person types |
| `pair-read` | one per key confirmation, on both PCs | Reads the other PC's messages while the people talk |
| `history` | the whole run | Stores changed transfers and messages about once a second |
| `tray` | the whole run | Owns the tray icon; announces new requests and messages while the window is hidden |
| `cowork-link` | one per device with shared folders | Connects to the device whenever it is online and nothing is connected |
| `cowork-write`, `cowork-serve` | two per co-work connection | Write what is queued to the connection; send the files the other PC asks for |
| `cowork-folder` | one per shared folder | Watches, scans, decides, fetches and applies (everything that touches the folder) |
| `cowork-watch`, `cowork-watch-events` | two per shared folder | Collect folder changes from Windows; hand them to the folder |

Changing a port in Settings stops the listener or discovery and starts it again on the new port.

## The window and the tray

The window is created the first time it is shown (started at sign-in, WireFerry waits in the tray until then; `window::before_window`). Once it exists, `window::attach` subclasses it: a close request hides it instead, and only `window::quit` (from the tray menu or the Quit dialog) lets the next one through, which ends the event loop. When Windows signs out or shuts down, the subclass flushes the history first.

While the window is hidden nobody sees it, so the UI can't alert anyone. The `tray` thread checks every second for new incoming requests and messages, notes them, and shows a notification for them if the window is hidden. A clicked notification puts its device in `Shared::open_conversation`, which the UI opens on its next refresh.

A second start finds the running WireFerry through a named mutex (`instance::claim`), posts its tray window a "show" message (`instance::show_running`) and exits. Mutex and tray window names include the profile, so profiles stay independent.

## Versions and logs

`proto::PROTOCOL` is the protocol number; raise it with every incompatible change to the formats in [Protocol](protocol.md). Devices announce it, so each `Peer` knows whether it can talk to us (`Peer::compat`), and the UI blocks sending to devices that can't (`Contact::cannot_send`). A request from another protocol gets a clear reply instead of a dropped connection, because the start of every request and the reply format never change.

The engine logs through the `log` crate; `logging::init` writes it to a file. Transfers log their start and outcome where their status changes (`Transfer::set_status`), failed messages where their delivery changes, and every user-visible warning through `Shared::warn`, so most events are logged in one place. A panic on any thread is logged with a backtrace.

## How the UI is organised

The `.slint` files only show what the `Store` global holds and report what the person did through one callback, `Store.act(kind, a, b)` (`"select"`, `"send"`, `"save-settings"`, …). `App::act` carries it out, then `App::refresh` fills `Store` again from the shared state, so the result shows at once. The engine's notifier and a timer (every 100 ms while something moves, otherwise every second) refresh it too.

Only widget state lives in the window: the text being typed, the Settings values while they are edited, scroll positions. Everything else goes through `App::act`, so there is one place where the app's state changes in response to the user.

Refreshing is cheap and draws little: setting a property to the value it already has does nothing, and lists change only in the rows that differ (`app::sync`), so Slint redraws only what changed.

A file picker runs its own message loop, during which the window keeps working; actions reported meanwhile wait in a queue (`ui::act`), so the `App` is never used twice at once.

Most logic is kept out of the window so it can be tested without it: the device list and the conversation (`wireferry::view`, also used by the phone app), Send to many (`many.rs`), saving settings (`draft.rs`).

## Conversation history

History is an SQLite database per profile. Each transfer and message carries a version counter that moves on every change worth saving. The `history` thread stores the ones whose version moved since it last looked, so the UI and the network threads never wait on the disk.

At startup only the remembered devices are loaded, with each one's latest item and unread count. Opening a conversation loads its newest 50 items, and **Show earlier messages** loads 50 more. Old items are removed at startup only, according to **Keep history**.

## Why it's fast

- **Parallel streams.** Transfers of 16 MB or more use up to 4 TCP connections (`streams` in the config file, at most 16). Files are cut into 4 MB chunks that the streams pull from a shared queue. A slow connection doesn't hold up the others, and even a single large file is spread across every stream. This mainly helps on Wi-Fi and 10 GbE links.
- **No per-file round trips.** The full list of files is sent once up front. After that, data flows continuously, so thousands of small files go out back to back.
- **Disk and network overlap.** On the sender, one thread reads files sequentially ahead of the network. On the receiver, one thread writes them strictly in order, holding chunks that arrive early. That avoids the zero-filling NTFS does for out-of-order writes.
- **Large buffers.** 4 MB socket buffers and 4 MB chunks, and each chunk's header and data go out in a single write.

To measure it, see [Throughput](testing.md#throughput).
