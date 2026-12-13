# Testing

## Tests

```powershell
cargo test
```

The whole suite takes about 20 seconds. Debug builds optimise the dependencies (encryption, hashing, SQLite, the renderer; see `[profile.dev.package."*"]` in `Cargo.toml`), so the first build after `cargo clean` takes several minutes longer; AntarShare's own code is still rebuilt quickly.

Tests listen on `127.0.0.1` only (`recv::start_on`), never on every network adapter like the app. Windows Firewall asks about each new program that listens on a network adapter, and test programs get a new name whenever the dependencies change, so it would ask again and again.

| Where | What |
|---|---|
| `tests/transfer.rs` | End-to-end transfers and messages between two AntarShare instances over loopback: folders over several streams, overwrite rules, path attacks, cancelling, accept/decline, port changes, address fallback, message retries, contact requests, a PC seen by contacts only and Let people find me, changed keys and confirming them again |
| `tests/cowork.rs` | End-to-end tests of shared folders between two engines over loopback: sharing and accepting, both directions, conflicts, deletions, a big deletion waiting for a yes, a large file resuming after a dropped connection, files held open, Office editing and read-only marks, versions and Restore, refused paths, a device that isn't a contact, removing a contact |
| `src/**` (`#[cfg(test)]`) | Unit tests: wire format, discovery, history, firewall rule matching, contacts in `devices.json`, confirming a key with a number (wrong numbers, three tries, declining, expiry, someone in the middle) |
| `app/src/ui/*.rs` (`cargo test -p antarshare-app`) | The logic behind the window: device list order and unread counts, transfer descriptions and errors, colours, saving settings |

Nothing drives the window itself yet.

The same tests as a 32-bit Windows 7 program (release mode; debug mode hits a nightly toolchain link bug):

```powershell
cargo +nightly test --release --target i686-win7-windows-msvc '-Zbuild-std=std,panic_abort,test'
```

Add `--test transfer over_4gib -- --ignored` to that command to send a file larger than 4 GB, which catches 32-bit overflows. It needs about 9 GB of free space in the temp folder.


## Throughput

Loopback benchmark with a 2 GiB file:

```powershell
cargo test --release --test transfer throughput -- --ignored --nocapture
```

## Two instances on one PC

```powershell
cargo run --release -- --profile b
```

(Setting the `ANTARSHARE_PROFILE` environment variable works too.)

A profile has its own identity, config, history and download folder, and receives on port 41819 so it doesn't clash with the first instance. Its window title shows the profile name.

Each profile runs once: starting the same profile again opens the window of the one already running (see `src/instance.rs`).
