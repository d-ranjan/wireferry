# LANShare

Send files, folders and text messages to other Windows PCs on your local network, fast. The UI works like a chat app. Nearby devices are listed on the left, and each message and transfer shows up as a bubble in that device's conversation. Conversations are kept between runs.

LANShare started as a Rust reimagining of [NitroShare](https://nitroshare.net). It shares no code or protocol with it.

## Supported systems

| Build | Runs on | How to build |
|---|---|---|
| 64-bit | Windows 10 and 11 | `cargo build --release` → `target\release\lanshare.exe` |
| 32-bit | Windows 7 SP1 and later (32- and 64-bit Windows) | `tools\build-win7.ps1` → `dist\lanshare-win7-x86.exe` |

Both builds work together on the same network.

**No GPU needed.** The window is drawn on the CPU and shown through GDI, the oldest Windows drawing API. No graphics driver, DirectX or OpenGL is required, so it also works in virtual machines, over Remote Desktop and on machines without a graphics card.

**Nothing to install.** Each build is a single `.exe` with the C runtime built in, so the "Visual C++ Redistributable" isn't needed.

## Run

```powershell
cargo run --release
```

Start it on two PCs on the same LAN/Wi-Fi. Each one appears in the other's list within a couple of seconds. Then select the device and:

- type a message and press **Enter** to send it (**Alt+Enter** or **Shift+Enter** starts a new line), or
- drop files anywhere in the window, or use the 📎 (files) and 📁 (folder) buttons.

Sent messages show 🕓 while sending and ✓✓ once the other PC has them. A message that can't be delivered (for example because the device is offline) is marked "Not delivered" and can be retried.

Allow the app through Windows Firewall the first time it asks. Otherwise other devices can't see it or send to it.

To build a binary to share with others, use `cargo build --profile dist`. It's a little smaller and faster, but takes several minutes; the result goes in `target\dist\`.

### The Windows 7 build

The Windows 7 build uses Rust's `i686-win7-windows-msvc` target. Rust's regular Windows targets require Windows 10. This target needs the nightly toolchain and builds the standard library from source. One-time setup:

```powershell
rustup toolchain install nightly --profile minimal --component rust-src
```

You also need the **MSVC x86** libraries from Visual Studio Build Tools. Then:

```powershell
powershell -ExecutionPolicy Bypass -File tools\build-win7.ps1
```

The script also runs `tools\check-win7-imports.ps1`. It lists every Windows function the `.exe` uses and fails if any of them doesn't exist on Windows 7, since such a program would refuse to start there. Dependencies are pinned with this in mind: `rfd` stays at 0.16, because newer versions import from `combase.dll`, which Windows 7 lacks.

### Ports and firewalls

LANShare uses two ports. You can change both in ⚙ Settings → Network, and changes apply immediately:

| Port | Default | Used for |
|---|---|---|
| Discovery (UDP) | 41816 | Finding devices. **Must be the same on every device.** |
| Transfer (TCP) | 41818 | Receiving files. Can differ per device; each device announces its own. |

PCs with several IP addresses (for example one per IP series on a flat switched network) are handled: each device announces all its addresses, and the others use the ones in a series they share.

If your firewall only allows specific ports, open these two (or the ones you choose). LANShare never switches to another port on its own; if a port can't be used, it shows a warning in the sidebar.

### Two instances on one PC

```powershell
cargo run --release -- --profile b
```

(Setting the `LANSHARE_PROFILE` environment variable works too.)

A profile has its own identity, config and download folder, and receives on port 41819 so it doesn't clash with the first instance.

## Settings

Open ⚙ in the top-left corner. Settings are stored in `%APPDATA%\lanshare\config\`.

| Setting | What it does |
|---|---|
| Device name | How other devices see you. |
| Save files to | Download folder (default `Downloads\LANShare`). |
| Keep history | How long conversations are kept: No, 1 day, 7 days, 30 days, 90 days, 1 year or Forever (default). Applies from the next start: old items are only removed when LANShare starts. **No** stores nothing and deletes saved history at the next start. |
| Start LANShare when I sign in | Starts minimized at sign-in, through a per-user startup entry (visible in Task Manager → Startup apps; no admin rights needed). It points at the current `.exe`, so turn it on from the copy you want to keep. |
| Ask before receiving files | Incoming files show as a request with **Accept / Decline**, and the taskbar button flashes. Nothing is written until you accept; unanswered requests are declined after about 2 minutes. |
| Replace files that have the same name | On: existing files are replaced and folders are merged. Off: new files are saved as `name (1)`. |
| Discovery / Transfer port | See *Ports and firewalls*. |
| Announce every / Show offline after | How often this device announces itself (default 2 s), and how long a silent device stays listed as online (default 8 s, at least twice the interval). |
| Appearance | System, Light or Dark. |

## Conversation history

History is stored in SQLite, in `%APPDATA%\lanshare\config\history.db` (one per profile).

- At startup only the remembered devices are loaded (they show as offline until they announce themselves), together with each one's latest item and unread count.
- Opening a conversation loads its latest 50 items; **Show earlier messages** at the top loads 50 more at a time.
- Changes are written by a background thread about once a second, so the window never waits on the disk. A transfer that was still running when LANShare closed shows as *Interrupted*; an unsent message as *Not delivered*.
- 🗑 in the chat header clears a conversation (after confirmation). Received files are never touched by clearing or by **Keep history**.

Files are received into a hidden `.lanshare-incoming-…` folder inside the download folder and moved into place only when the transfer completes. A failed or cancelled transfer leaves nothing behind and never touches existing files.

## Why it's fast

- **Parallel streams.** Transfers of 16 MB or more use up to 4 TCP connections (`streams` in the config file). Files are cut into 4 MB chunks that the streams pull from a shared queue. A slow connection doesn't hold up the others, and even a single large file is spread across every stream. This mainly helps on Wi-Fi and 10 GbE links.
- **No per-file round trips.** The full list of files is sent once up front. After that, data flows continuously, so thousands of small files go out back to back.
- **Disk and network overlap.** One thread reads files sequentially ahead of the network, and on the receiver one thread writes them strictly in order. That avoids the zero-filling NTFS does for out-of-order writes.
- **Large buffers.** 4 MB socket buffers and 4 MB chunks, and each chunk's header and data go out in a single write.

Loopback benchmark (2 GiB file, release build): `cargo test --release --test transfer throughput -- --ignored --nocapture`.

## Safety

The receiver treats every peer as untrusted:

- Paths are sanitised. `..`, absolute paths, drive letters, `\`, NTFS alternate data streams and reserved names (`CON`, `NUL`, …) can't escape the download folder.
- Every chunk is bounds-checked against its file's declared size. Header size, item count and chunk size are capped.
- Failed, cancelled or declined transfers leave nothing behind.

There is no encryption or pairing yet. Use it on networks you trust.

## Protocol

| Step | Direction | Content |
|---|---|---|
| Discovery | UDP broadcast (default port 41816), every 2 s | JSON `{app, v, uuid, name, os, port, ips}`; `ips` lists all of the sender's IPv4 addresses, and receivers try those in a subnet they share first |
| Header | sender → receiver, TCP (default 41818) | `"LSH1"`, `u32` length, JSON header (full file list, stream index/count) |
| Message | sender → receiver, same TCP port | `"LSM1"`, `u32` length, JSON `{id, sender, text}` (text up to 64 KB); answered like Accept. The id makes retries idempotent. |
| Accept | receiver → sender | `0`, or `1` + `u16` length + reason (e.g. `declined`) |
| Data | sender → receiver | frames `u32 item, u64 offset, u32 len` + bytes; end marker `item = u32::MAX` |
| Done | receiver → sender | `0`, or `1` + reason |

All integers are little-endian. See [`src/proto.rs`](src/proto.rs).

## Layout

| File | Purpose |
|---|---|
| `src/discovery.rs` | UDP presence (broadcast on every interface) |
| `src/send.rs` / `src/recv.rs` | Multi-stream transfer engine |
| `src/proto.rs` | Wire format, path sanitising, chunk scheduling |
| `src/autostart.rs` | Start at sign-in (registry `Run` key) |
| `src/history.rs` | Conversation history in SQLite: retention, paging, background writer |
| `src/model.rs` | State shared by the network threads and the UI |
| `src/ui.rs` | egui interface |
| `src/theme.rs` | Light and dark palettes, generated app icon |
| `tests/transfer.rs` | End-to-end tests over loopback |
| `tools/` | Windows 7 build script and import checker |

## Tests

```powershell
cargo test
```

The same tests as a 32-bit Windows 7 program (release mode; debug mode hits a nightly toolchain link bug):

```powershell
cargo +nightly test --release --target i686-win7-windows-msvc '-Zbuild-std=std,panic_abort,test'
```

Add `--test transfer over_4gib -- --ignored` to that command to send a file larger than 4 GB, which catches 32-bit overflows. It needs about 9 GB of free space in the temp folder.

Screenshots of the UI with sample data, rendered by the app's own CPU renderer to `target\screenshots\`:

```powershell
cargo test --bin lanshare screenshots -- --ignored
```
