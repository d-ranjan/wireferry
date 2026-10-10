# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

LANShare: fast file sharing and messaging on your local network, for Windows with a WhatsApp-style egui UI. Windows only (`compile_error!` elsewhere). User docs live in `docs/`; keep the README short and put new documentation on the matching `docs/*.md` page.

## Commands

```powershell
cargo build --release                      # target\release\lanshare.exe
cargo clippy --all-targets                 # must stay warning-free
cargo fmt
cargo test                                 # everything
cargo test --lib proto::                   # engine unit tests, filtered by module path
cargo test --test transfer <name>          # one end-to-end test (tests/transfer.rs)
cargo test --test cowork <name>            # shared folders, two engines in one process (tests/cowork.rs)
cargo test --test fetching <name>          # fetching updates from the update master (tests/fetching.rs)
cargo test --bin lanshare <name>           # UI tests (src/ui/**)
cargo test --bin lanshare screenshots -- --ignored   # renders PNGs to target\screenshots\
powershell -ExecutionPolicy Bypass -File tools\build-win7.ps1   # 32-bit Win7 build -> dist\, runs the import check
powershell -ExecutionPolicy Bypass -File tools\build-installer.ps1   # both builds (dist\lanshare-x64.exe, dist\lanshare-win7-x86.exe) + Inno Setup 7 -> dist\LANShare-Setup-<version>.exe
cargo +nightly test --release --target i686-win7-windows-msvc '-Zbuild-std=std,panic_abort,test'   # 32-bit tests; debug mode hits a nightly link bug
```

`cargo build --release` fails with "Access is denied" when the user has LANShare running from `target\release`. Don't kill their process; report it instead.

## Architecture

**Library vs binary.** `src/lib.rs` is the engine (discovery, send/recv, history, model) and knows nothing about the UI. `src/main.rs` + `src/ui/` is the egui window. `lanshare::apply_ports` (re)starts the listener and discovery on the configured ports; a port that can't be bound becomes a sidebar warning, never a silent fallback to another port.

**Shared state.** Everything goes through one `Arc<model::Shared>`: config, peers, transfers, messages, warnings, the history handle. Lists are behind mutexes (always use `model::lock`, which ignores poisoning); progress counters are atomics. The engine calls `Shared::notify()` after visible changes; the UI installs a notifier that requests an egui repaint.

**Transfers.** Wire format is in `proto.rs`: every connection opens with a `LANS` request (protocol number, kind: transfer or text message), then a transfer streams frames `item, offset, len`. Transfers ≥16 MB use several TCP streams that pull 4 MB chunks from a shared `ChunkCursor`. The sender has one prefetch thread reading files ahead. The receiver writes through one in-order writer thread per transfer, using a reorder buffer, into a hidden `.lanshare-incoming-<id>` staging folder (files are created at their first chunk), then moves the files into place and records what it placed (`Transfer::placed`, what a delete removes). Incoming requests can wait for Accept/Decline (`Transfer::decide` / `wait_decision`). A failed transfer's staging folder is kept for 7 days, with a `<staging>.json` description (`recv::Partial`; `clean_staging` removes older ones at startup), so `send::retry` can resume it (request kind 6, see `docs/protocol.md#resuming`).

**History.** SQLite (`rusqlite`, bundled, with `functions`: search matches through `lanshare_matches`, i.e. `search::Query::matches`) in `history.rs`. Each `Transfer`/`Message` has a `Versions` counter; the `history` writer thread stores whatever changed about once a second. Pages are 50 items; retention runs only at startup.

**UI rule.** UI modules only draw. They read `Shared` and push `Action`s; `App::apply` (in `ui/mod.rs`) performs every state change after the frame and requests a repaint. Only widget state (typed text, the Settings draft, caches) may change while drawing. `App` methods defined in submodules are `pub(super)`, because `Action` is private to `ui`. Logic that should be testable without egui lives outside drawing code, e.g. `ui/contacts.rs` and `ui/settings/draft.rs`.

**Windows 7 constraints.** The 32-bit build must not import anything Windows 7 lacks; `tools/check-win7-imports.ps1` (run by the build script) enforces this.
- `rfd` is pinned to `=0.16.0`, because newer versions import from `combase.dll`.
- `windows-sys` stays at 0.52.
- `vendor/winit` is winit 0.30.13 with an IDropTarget `POINTL` signature fix for 32-bit drag-and-drop, used via `[patch.crates-io]` (see `vendor/winit/PATCHED.md`).
- `vendor/egui_software_backend` is 0.0.3 with two fixes: delayed repaints wait for their time instead of redrawing continuously, and the pixel buffer is shrunk while the window is hidden (see its `PATCHED.md`). Its render cache is off (`main.rs`): it cost 7 MB for ~2 ms per frame. Segoe UI is memory-mapped (`util::map_file`), not read into memory.

Check the Win7 build after adding dependencies or Win32 calls.

**Window and tray.** Closing the window only hides it (`window.rs` subclasses the window, because the egui backend exits on any close request); `tray.rs` owns the tray icon, menu and notifications while hidden; `instance.rs` allows one LANShare per profile and makes a second start show the running one. `--minimized` (used by start-at-sign-in) starts hidden in the tray. Start-at-sign-in is switched on once on the main profile's first run (`Config::autostart_default_applied`), so running a dev build without `--profile` registers that `.exe`.

**Installer.** `installer/lanshare.iss` (Inno Setup 7) relies on things in the app: the tray window class `LANShare.Tray` and its quit message (`WM_APP + 3`, `tray::WM_QUIT_APP`), `lanshare.exe --firewall allow|remove` (run elevated by Setup), the Run-key entry format in `autostart.rs`, and for updates its version information and the `/RELAUNCH=1` LANShare passes with `/SILENT` (`update::install`). Keep them in step. `build.rs` embeds the icon and the application manifest (Common Controls 6, supported OS list) by writing a `.res` the MSVC linker takes directly; it also writes `lanshare.ico` for Setup. Installing changes the system (Program Files, firewall, HKCU Run), so leave running the installer to the user.

**Encryption.** Every connection is a Noise session (`src/secure/`): `send.rs` opens it with `secure::connect_any` and checks `Shared::trust`, `recv.rs` accepts it with `secure::accept`. A device's first key is remembered (`devices.json`); a different key is refused until it is confirmed again: the asked PC shows a number, the person asking types it, and SPAKE2 checks it (`secure::pairing`, request kind 7; `Pairing::submit`/`close` from the UI). Contacts are separate from keys: a `contact` flag next to the key in `devices.json` (`Trust::add_contact`/`remove_contact`), set by a contact request the other PC accepts (request kind 8, `send::ask_contact`/`answer_contact`, open requests in `Shared::contact_requests`, both PCs online). Removing a contact (`Shared::remove_contact`) is silent and stops its shared folders. **Only contacts** (Settings → Privacy, `Config::visible_to`) hides the PC: `Shared::hidden` (false while "Let people find me" runs, `Shared::let_people_find`), discovery unicasts to `Shared::hidden_targets`, and `recv::handle` drops other connections before the handshake (`may_connect_from`) and after it (`may_reach`). Tests use `Shared::new` (fresh in-memory key); the app uses `Shared::open` (key in `key.dat`, DPAPI).

**Co-work (shared folders).** `src/cowork/` is a second engine beside chat (design and reasons in `docs/cowork.md`, messages in `docs/protocol.md`): an `Engine` in `Shared::cowork` (started by `cowork::init`, in-memory in tests via `Engine::start`), one `Link` thread per device that connects and keeps one encrypted session (request kind 4, contacts only, see `Engine::may_connect`), and one worker thread per shared folder (`folder.rs`) that does everything touching the files and `cowork.db`; messages from the other PC only record what they say and wake it. Never block a thread that reads a session on writing to it (the writer thread and queue exist for that). The folder watcher keeps two overlapped `ReadDirectoryChangesW` requests pending, since changes while none is pending are lost; test it under CPU load, not only idle. Tests that cut a connection must stop both sides from reconnecting first (`disconnect` in `tests/cowork.rs`). Every path from the other PC goes through `cowork::paths`; nothing is replaced or deleted without `history::keep` first.

**Updates.** `src/update/` (design in `docs/updates.md`). The update master holds the secret half of an Ed25519 key (`update::Master`, DPAPI in `update-key.dat`, imported with `lanshare.exe --update-master <file>`); the public half is built in from `src/update/master.pub`, made by `cargo run --bin update-key`. Only the master shows Settings → Updates and is never hidden (`Shared::only_contacts`). Publishing signs `version`, size and BLAKE3 hash of a copy of the installer into the master's update folder (`update::dir`). It checks the installer's version information, so `VersionInfoVersion` and `VersionInfoDescription` in `installer/lanshare.iss` must stay. The master announces `update`; other PCs fetch it over a connection that starts `LANS` + `proto::UPDATE_REQUEST` instead of a protocol number (unencrypted, never changes: `update::fetch`/`serve`). `Shared::updater` keeps a fetched update until it is installed; while `updater.ready()` is set the UI shows only the update screen. Tests use `Updater::trust` with `update::generate_key()`; never write a real key in tests. Send to everyone (`send::send_to_everyone`/`text_to_everyone`, master only) gives offline devices a `Status::Waiting` transfer or `Delivery::Waiting` message, stored as `waiting` and always restored at startup; the `outbox` thread (`send::send_waiting`) starts them when the device can receive and fails them after `send::WAIT_FOR`. Waiting items are not running: they don't count for Quit, the update's wait for transfers, or busy repaints.

**Protocol and logs.** Raise `proto::PROTOCOL` with every incompatible wire change; the `LANS` marker + protocol number at the start of every request, the reply format, and the announcement's `app`/`v`/`uuid` must never change (see `docs/protocol.md`). Numbers on the wire are big-endian. Log through the `log` crate (`log::info!`/`warn!`); never log message texts or file contents.

**Profiles.** `--profile <name>` or `LANSHARE_PROFILE` runs a separate instance with its own config, history, port (41819), single-instance lock and tray. Use a throwaway profile with its own `discovery_port` when running the real app for testing, so it doesn't announce itself to the user's network, and delete its files afterwards (`%APPDATA%\lanshare\config\*-<profile>.*`, `Downloads\LANShare-<profile>`).

## Verifying UI changes

The user checks how things look. After a visual change, build it and tell them exactly what to look at (which screen, which state, what should be different) instead of rendering, cropping and comparing screenshots yourself. Use tests for behaviour, not looks.

When a refactor must not change anything visible, renders can still prove it: screenshot renders are pixel-identical between runs apart from clock times, so build the old commit's test binary in a git worktree with its own target dir, run both binaries' `screenshots --ignored` within the same minute and compare the PNGs.

Tests must not press Settings → Save: it writes the real config file under `%APPDATA%`.

Tests listen on 127.0.0.1 only (`recv::start_on`/`restart_on` with `LOOPBACK`), never on all adapters: Windows Firewall prompts the user for every new test program that does.

## Working with this user

- Discuss the design and get approval before implementing features or structural changes.
- Commit only when asked. End commit messages with the `Co-Authored-By` trailer.
- Don't change firewall or other system security settings yourself. The firewall card in Settings → Network does that through UAC, at the user's request.
- UI text stays plain: no technical explanations in the interface.
