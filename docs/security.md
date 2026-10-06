# Security

LANShare has **no encryption or pairing yet**. Anyone on the network can see transfers and messages pass, and any device running LANShare can send to you. Use it on networks you trust, and turn on **Ask before receiving** in [Settings](settings.md) to approve each transfer.

## What the receiver guards against

The receiver treats every peer as untrusted:

- **Paths are sanitised.** `..`, absolute paths, drive letters, `\`, NTFS alternate data streams and reserved names (`CON`, `NUL`, …) can't escape the download folder.
- **Sizes are checked.** Every chunk is bounds-checked against its file's declared size. Header size, file count, stream count, chunk size and message length are capped (see [Limits](protocol.md#limits)).
- **Nothing half-written is left behind.** Files are received into a hidden staging folder and moved into place only when the transfer completes. Failed, cancelled or declined transfers leave nothing behind and never touch existing files.

These are covered by the end-to-end tests in `tests/transfer.rs` (path traversal, out-of-bounds chunks, garbage headers).

## Firewall rules

The firewall rules LANShare adds (see [Windows Firewall](network.md#windows-firewall)) only allow connections from the local subnets.
