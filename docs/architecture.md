# Architecture

LANShare is one Cargo package with two halves:

- **The library** (`src/lib.rs` and everything it declares) is the engine: discovery, transfers, messages, history and the state they share. It knows nothing about the UI, so it is tested headless.
- **The binary** (`src/main.rs`) opens the window and draws it with [egui](https://github.com/emilk/egui), using the code in `src/ui/`.

## Code layout

### Engine

| File | Purpose |
|---|---|
| `src/discovery.rs` | Announcing this PC and listening for others (UDP broadcast on every interface, or only to contacts when hidden) |
| `src/send.rs` | Sending transfers and messages; sending to everyone, and the outbox that sends what waits for offline devices |
| `src/recv.rs` | The listener: receiving transfers and messages, approval, writing to disk |
| `src/proto.rs` | Wire format, path sanitising, chunk scheduling |
| `src/secure/` | Encryption: this PC's key (`identity`), the encrypted connection (`channel`), remembered device keys and contacts (`trust`), confirming a changed key with a number (`pairing`) |
| `src/model/` | State shared by the threads and the UI: `peer`, `transfer`, `message`, and `shared` (the hub that holds them) |
| `src/cowork/` | Shared folders (see [Co-work](cowork.md)): the engine (`mod`), connections (`session`), messages (`wire`), one shared folder's worker (`folder`), decisions, path checks, file helpers and the folder watcher, old versions, database |
| `src/history.rs` | Conversation history in SQLite: retention, paging, search, background writer |
| `src/search.rs` | Search matching (every word, any case) and highlighting; searches memory and history together |
| `src/config.rs` | Settings file, profiles, the Downloads folder |
| `src/autostart.rs` | Start at sign-in (registry `Run` key) |
| `src/update/` | Updates (see [Updates](updates.md)): versions, signing and checking installers (`mod`), the update master's key, publishing and the update it hands out (`master`), fetching and serving it (`fetch`), an update kept in a folder (`store`), when to fetch and starting Setup (`updater`), reading an installer's version (`version_info`) |
| `src/firewall.rs` | Windows Firewall rules: check, and replace them through one UAC prompt |
| `src/window.rs` | The main window at the Win32 level: closing hides it, showing it again, taskbar flashing |
| `src/tray.rs` | The tray icon, its menu, and notifications while the window is hidden |
| `src/instance.rs` | One LANShare per profile; a second start shows the running one |
| `src/icon.rs` | The app icon, drawn in code at any size |
| `src/logging.rs` | The log file, crash logging, Windows version for the log |
| `src/util.rs` | Socket tuning, connecting, formatting sizes and durations, opening Explorer |

### UI

| File | Purpose |
|---|---|
| `src/ui/mod.rs` | The `App`: lays out the window each frame and carries out `Action`s |
| `src/ui/style.rs` | Light and dark palettes, fonts, text styles |
| `src/ui/widgets.rs` | Reusable pieces: buttons, avatars, switches, empty states |
| `src/ui/contacts.rs` | The device list as data: order, latest activity, unread counts |
| `src/ui/sidebar.rs` | Left panel: this PC, warnings, search, device rows |
| `src/ui/chat/` | The conversation: timeline (`mod`), bubble shape (`bubble`), text messages (`message`), transfers (`transfer`), the search panel (`search`) |
| `src/ui/cowork/` | Shared folders in the conversation: header button and chips, banners, the folder panel, the accept and stop dialogs |
| `src/ui/composer.rs` | The message box |
| `src/ui/welcome.rs` | Start screen |
| `src/ui/settings/` | Settings window (`mod`), its pages (`pages`), the values being edited (`draft`), the firewall card (`firewall`), the Updates page on the update master (`publish`) |
| `src/ui/everyone.rs` | Send to everyone (update master only): the button and its dialog |
| `src/ui/update.rs` | The update screen, shown instead of everything else while an update waits |
| `src/ui/overlays.rs` | Clear confirmation, toasts, drop target |
| `src/ui/pairing.rs` | Contacts and keys in a conversation: the contact request banner, the Remove dialog, the changed-key warning and the "Confirm again" dialog (number shown on one PC, typed on the other) |
| `src/ui/tests/` | UI tests, screenshots, and their demo data |

### Other

| Path | Purpose |
|---|---|
| `tests/transfer.rs` | End-to-end tests over loopback |
| `tests/fetching.rs` | Fetching updates from the update master over loopback |
| `tests/cowork.rs` | End-to-end tests of shared folders: two engines in one process |
| `src/bin/update-key.rs` | Makes the update key (see [Updates](updates.md#making-the-key-and-the-master)) |
| `tools/` | Windows 7 build, installer build, import checker |
| `installer/` | The Inno Setup script |
| `build.rs` | Embeds the icon in the program |
| `vendor/winit/` | winit with the 32-bit drag-and-drop fix |
| `vendor/egui_software_backend/` | The CPU renderer, fixed to redraw only when due and to free its pixels while the window is hidden |

## Shared state

Everything the threads and the UI share lives in one `model::Shared`, behind an `Arc`: the config, the known devices, the transfers and messages, warnings, the history database, this PC's key, the remembered device keys and contacts, open contact requests and key confirmations. Lists are behind mutexes; progress counters are atomics, so transfers never wait for the UI.

A transfer or message is created by the engine and updated in place while it runs. The UI reads them each frame; whenever something visible changes, the engine calls the notifier the UI installed, which asks egui to redraw.

## Threads

| Thread | Lives | Does |
|---|---|---|
| UI | the whole run | Draws frames; handles everything the user does |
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

The UI toolkit quits as soon as Windows asks the window to close, and offers no way to refuse. So `window::attach` subclasses the main window: a close request hides it instead, and only `window::quit` (from the tray menu) lets the next one through. When Windows signs out or shuts down, the subclass flushes the history first.

While the window is hidden it draws nothing, so the UI can't alert anyone. The `tray` thread checks every second for new incoming requests and messages, notes them, and shows a notification for them if the window is hidden. A clicked notification puts its device in `Shared::open_conversation`, which the UI opens on its next frame.

A second start finds the running LANShare through a named mutex (`instance::claim`), posts its tray window a "show" message (`instance::show_running`) and exits. Mutex and tray window names include the profile, so profiles stay independent.

## Versions and logs

`proto::PROTOCOL` is the protocol number; raise it with every incompatible change to the formats in [Protocol](protocol.md). Devices announce it, so each `Peer` knows whether it can talk to us (`Peer::compat`), and the UI blocks sending to devices that can't (`Contact::cannot_send`). A request from another protocol gets a clear reply instead of a dropped connection, because the start of every request and the reply format never change.

The engine logs through the `log` crate; `logging::init` writes it to a file. Transfers log their start and outcome where their status changes (`Transfer::set_status`), failed messages where their delivery changes, and every user-visible warning through `Shared::warn`, so most events are logged in one place. A panic on any thread is logged with a backtrace.

## How the UI is organised

Each part of the window lives in its own module and only draws. It reads the shared state and reports what the user did as an `Action` (`Select`, `SendText`, `SaveSettings`, `ClearConversation`, …). After the frame is drawn, `App::apply` carries the actions out and asks for another frame, so the result shows at once.

Only widget state changes while drawing: the text being typed, the Settings draft, scroll positions and caches. Everything else goes through `apply`, so there is one place where the app's state changes in response to the user.

Some logic is kept free of egui so it can be tested without drawing: the device list (`contacts.rs`) and saving settings (`settings/draft.rs`).

## Conversation history

History is an SQLite database per profile. Each transfer and message carries a version counter that moves on every change worth saving. The `history` thread stores the ones whose version moved since it last looked, so the UI and the network threads never wait on the disk.

At startup only the remembered devices are loaded, with each one's latest item and unread count. Opening a conversation loads its newest 50 items, and **Show earlier messages** loads 50 more. Old items are removed at startup only, according to **Keep history**.

## Why it's fast

- **Parallel streams.** Transfers of 16 MB or more use up to 4 TCP connections (`streams` in the config file, at most 16). Files are cut into 4 MB chunks that the streams pull from a shared queue. A slow connection doesn't hold up the others, and even a single large file is spread across every stream. This mainly helps on Wi-Fi and 10 GbE links.
- **No per-file round trips.** The full list of files is sent once up front. After that, data flows continuously, so thousands of small files go out back to back.
- **Disk and network overlap.** On the sender, one thread reads files sequentially ahead of the network. On the receiver, one thread writes them strictly in order, holding chunks that arrive early. That avoids the zero-filling NTFS does for out-of-order writes.
- **Large buffers.** 4 MB socket buffers and 4 MB chunks, and each chunk's header and data go out in a single write.

To measure it, see [Throughput](testing.md#throughput).
