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

Other PCs can only reach LANShare when Windows Firewall lets them. Open ⚙ Settings → Network and press **Allow** on the Windows Firewall card (once per PC; Windows asks for permission). This also undoes a dismissed firewall prompt.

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

`vendor\winit` is winit 0.30.13 with one fix that makes drag-and-drop work in the 32-bit build (see `vendor\winit\PATCHED.md`).

### Building on a PC without internet

LANShare builds fully offline once the downloads it needs are copied over from a PC that has internet. The offline PC needs Rust (rustup) and Visual Studio Build Tools with the C++ workload, including **MSVC … x64/x86 build tools**. That component provides the 32-bit libraries, the C compiler that builds the bundled SQLite, and `dumpbin` for the import check. Tell Cargo it is offline in `%USERPROFILE%\.cargo\config.toml`:

```toml
[net]
offline = true
```

On the PC with internet, in the project folder:

1. Download every dependency:

   ```powershell
   cargo fetch
   ```

2. If you also want the Windows 7 build there, run it once here as well:

   ```powershell
   powershell -ExecutionPolicy Bypass -File tools\build-win7.ps1
   ```

   It rebuilds Rust's standard library, which needs crates of its own; `cargo fetch` doesn't download those. Their versions depend on the nightly toolchain, so repeat this step whenever you update nightly.

Then copy to the offline PC:

| From | To | Needed for |
|---|---|---|
| the project folder, including `Cargo.lock` and `vendor\` | anywhere | everything (the patched winit is only in `vendor\winit`, not in the registry) |
| `%USERPROFILE%\.cargo\registry` | the same place | everything |
| `%USERPROFILE%\.rustup\toolchains\nightly-x86_64-pc-windows-msvc` | the same place | the Windows 7 build |

On the offline PC, check that the copied nightly toolchain is there:

```powershell
rustup toolchain list
```

If `nightly-x86_64-pc-windows-msvc` isn't listed, register it:

```powershell
rustup toolchain link nightly "$env:USERPROFILE\.rustup\toolchains\nightly-x86_64-pc-windows-msvc"
```

After that, `cargo build --release` and `tools\build-win7.ps1` work as usual. The first Windows 7 build takes about 7 minutes, mostly for the standard library.

### Ports and firewalls

LANShare uses two ports. You can change both in ⚙ Settings → Network, and changes apply immediately:

| Port | Default | Used for |
|---|---|---|
| Discovery (UDP) | 41816 | Finding devices. **Must be the same on every device.** |
| Transfer (TCP) | 41818 | Receiving files. Can differ per device; each device announces its own. |

PCs with several IP addresses (for example one per IP series on a flat switched network) are handled: each device announces all its addresses, and the others use the ones in a series they share.

LANShare never switches to another port on its own; if a port can't be used, it shows a warning in the sidebar.

**Allow** on the Windows Firewall card runs 
etsh once with administrator rights (one UAC prompt). It removes every firewall rule for the running `.exe` — including the *Block* rules Windows creates when its own "allow access" prompt is dismissed, which would otherwise win over any Allow rule — and adds three inbound rules, limited to the local subnets and valid for every network profile:

| Rule | Allows |
|---|---|
| LANShare | the running `.exe` |
| LANShare discovery (UDP) | the discovery port |
| LANShare transfers (TCP) | the transfer port |

The card checks these rules each time Settings opens, so a copied or moved `.exe` or changed ports show up as "may be blocked" again. Other firewalls need the two ports opened by hand.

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

The library (`src/lib.rs` and everything it declares) is the engine; it knows nothing about the UI and is tested headless. The binary (`src/main.rs`) adds the egui window from `src/ui/`.

| File | Purpose |
|---|---|
| `src/discovery.rs` | UDP presence (broadcast on every interface) |
| `src/send.rs` / `src/recv.rs` | Multi-stream transfer engine |
| `src/proto.rs` | Wire format, path sanitising, chunk scheduling |
| `src/model/` | State shared by the network threads and the UI: `peer`, `transfer`, `message`, and `shared` (the hub that holds them) |
| `src/history.rs` | Conversation history in SQLite: retention, paging, background writer |
| `src/config.rs` | Settings file, profiles, the Downloads folder |
| `src/autostart.rs` | Start at sign-in (registry `Run` key) |
| `src/firewall.rs` | Windows Firewall rules: check, and replace them through one UAC prompt |
| `src/taskbar.rs` | Flashing the taskbar button |
| `src/ui/mod.rs` | The `App`: lays out the window each frame and carries out `Action`s |
| `src/ui/style.rs` | Light and dark palettes, fonts, text styles |
| `src/ui/widgets.rs` | Reusable pieces: buttons, avatars, switches, empty states |
| `src/ui/contacts.rs` | The device list as data: order, latest activity, unread counts |
| `src/ui/sidebar.rs` | Left panel: this PC, warnings, search, device rows |
| `src/ui/chat/` | The conversation: timeline (`mod`), bubble shape (`bubble`), text messages (`message`), transfers (`transfer`) |
| `src/ui/composer.rs` | The message box |
| `src/ui/welcome.rs` | Start screen |
| `src/ui/settings/` | Settings window (`mod`), its pages (`pages`), the values being edited (`draft`), the firewall card (`firewall`) |
| `src/ui/overlays.rs` | Clear confirmation, toasts, drop target |
| `src/ui/window_icon.rs` | The generated app icon |
| `src/ui/tests/` | UI tests, screenshots, and their demo data |
| `vendor/winit/` | winit with the 32-bit drag-and-drop fix |
| `tests/transfer.rs` | End-to-end tests over loopback |
| `tools/` | Windows 7 build script and import checker |

The UI parts only draw: they read the shared state and report what the user did as `Action`s, which `App::apply` carries out after the frame. Only widget state (text being typed, the Settings draft, caches) changes while drawing.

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
