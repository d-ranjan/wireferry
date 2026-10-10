# Testing

## Tests

```powershell
cargo test
```

The whole suite takes about 20 seconds. Debug builds optimise the dependencies (encryption, hashing, SQLite, the renderer; see `[profile.dev.package."*"]` in `Cargo.toml`), so the first build after `cargo clean` takes several minutes longer; LANShare's own code is still rebuilt quickly.

Tests listen on `127.0.0.1` only (`recv::start_on`), never on every network adapter like the app. Windows Firewall asks about each new program that listens on a network adapter, and test programs get a new name whenever the dependencies change, so it would ask again and again.

| Where | What |
|---|---|
| `tests/transfer.rs` | End-to-end transfers and messages between two LANShare instances over loopback: folders over several streams, overwrite rules, path attacks, cancelling, accept/decline, port changes, address fallback, message retries, contact requests, a PC seen by contacts only and Let people find me, changed keys and confirming them again, sending to everyone with a device offline, giving up after a week |
| `tests/cowork.rs` | End-to-end tests of shared folders between two engines over loopback: sharing and accepting, both directions, conflicts, deletions, a big deletion waiting for a yes, a large file resuming after a dropped connection, files held open, Office editing and read-only marks, versions and Restore, refused paths, a device that isn't a contact, removing a contact |
| `tests/fetching.rs` | Fetching an update from the update master over loopback: intact delivery, another key, not newer, a device that isn't the master, an installer changed after publishing, hearing an announcement |
| `src/**` (`#[cfg(test)]`) | Unit tests: wire format, discovery, history, firewall rule matching, contacts in `devices.json`, confirming a key with a number (wrong numbers, three tries, declining, expiry, someone in the middle), signing and publishing updates |
| `src/ui/contacts.rs`, `src/ui/settings/draft.rs` | Device list order and unread counts; saving settings |
| `src/ui/tests/` | The UI driven by [egui_kittest](https://crates.io/crates/egui_kittest): keyboard behaviour of the message box, dialog buttons, accepting a shared folder, accepting a contact request and confirming a key with a number, each with a real second PC |

The same tests as a 32-bit Windows 7 program (release mode; debug mode hits a nightly toolchain link bug):

```powershell
cargo +nightly test --release --target i686-win7-windows-msvc '-Zbuild-std=std,panic_abort,test'
```

Add `--test transfer over_4gib -- --ignored` to that command to send a file larger than 4 GB, which catches 32-bit overflows. It needs about 9 GB of free space in the temp folder.

## Screenshots

Screenshots of the UI with sample data, rendered by the app's own CPU renderer to `target\screenshots\`:

```powershell
cargo test --bin lanshare screenshots -- --ignored
```

They cover the chat in light and dark, every Settings page, the start screen, message bubbles and the "Clear conversation?" dialog. The sample data is in `src/ui/tests/demo.rs`.

Two renders of the same code are pixel-identical, apart from the clock times in bubbles and the device list, so comparing renders from before and after a change shows exactly what it changed.

## Throughput

Loopback benchmark with a 2 GiB file:

```powershell
cargo test --release --test transfer throughput -- --ignored --nocapture
```

## Two instances on one PC

```powershell
cargo run --release -- --profile b
```

(Setting the `LANSHARE_PROFILE` environment variable works too.)

A profile has its own identity, config, history and download folder, and receives on port 41819 so it doesn't clash with the first instance. Its window title shows the profile name.

Each profile runs once: starting the same profile again opens the window of the one already running (see `src/instance.rs`).
