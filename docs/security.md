# Security

Everything LANShare sends between PCs (files, messages, file names) is encrypted, and every connection proves which device is at the other end. The code is in [`src/secure/`](../src/secure/).

## Keys

Each PC has its own key pair, created the first time LANShare runs. The private key is stored in `%APPDATA%\lanshare\config\key.dat`, encrypted with Windows DPAPI, so only the same Windows user on the same PC can read it.

Connections use the [Noise protocol](https://noiseprotocol.org/) (`Noise_XX_25519_ChaChaPoly_BLAKE2s`). The handshake:

- encrypts everything that follows;
- detects any change to the data on the way;
- tells each side the other's public key, and which LANShare it is talking to.

## Remembering devices

The first time two PCs talk, each remembers the other's key (in `%APPDATA%\lanshare\config\devices.json`). After that, a device that shows a different key is refused, in both directions: nothing is sent to it and nothing is accepted from it. Its conversation then says that LANShare couldn't confirm it is that PC.

This stops anyone from passing as a device later. It doesn't stop someone who already pretended to be that device at the very first contact. Checking the code closes that gap.

A device gets a new key when:

- Windows was reinstalled;
- LANShare was uninstalled with its settings deleted (it then also comes back as a new device, without the old conversation);
- the key file couldn't be read, for example after an administrator reset the Windows password.

## Checking the code

**Check code** (the shield in a conversation's header) shows the same 6-digit code on both PCs. The two people compare the codes, for example over the phone, and each clicks **Codes match** on their own PC. That PC then trusts the other's key, and the conversation shows **verified**. It is also how a device with a changed key is accepted again.

If someone sat in the middle, each PC would be talking to them with a different key, so the two screens would show different codes. Their chance of making the codes match is one in a million. They can't do better by trying many keys, because each PC commits to its random value before seeing the other's (see [Protocol](protocol.md#checking-the-code)).

## What the receiver guards against

Even a known device's requests are checked:

- **Paths are sanitised.** `..`, absolute paths, drive letters, `\`, NTFS alternate data streams and reserved names (`CON`, `NUL`, …) can't escape the download folder.
- **Sizes are checked.** Every chunk is bounds-checked against its file's declared size. Header size, file count, stream count, chunk size and message length are capped (see [Limits](protocol.md#limits)).
- **Nothing half-written is left behind.** Files are received into a hidden staging folder and moved into place only when the transfer completes. Cancelled or declined transfers leave nothing behind; what a failed one received stays hidden there for 7 days, for resuming. No unfinished transfer touches existing files.
- **Requests speak for the device the handshake proved.** A request naming another device is refused.
- **Connections are limited.** At most 256 at once (48 from one address), and a connection must finish its handshake and say what it wants within 10 seconds.

These are covered by the end-to-end tests in `tests/transfer.rs`: path traversal, out-of-bounds chunks, garbage, changed keys, and another device answering at an address.

Turn on **Ask before receiving** in [Settings](settings.md) to approve each transfer.

## Shared folders

A shared folder (see [Co-work](cowork.md)) keeps exchanging files for as long as it exists, so it asks for more than chat does:

- **Only verified devices.** A co-work connection is accepted only from a device whose code was checked. Remembering its key on first contact isn't enough.
- **Every path is checked.** Paths from the other PC must stay inside the shared folder: no `..`, drive letters, reserved names, 8.3 short names or the `.lanshare` folder, and no junctions or links inside it. A file is only sent if it is one the other PC may have.
- **Nothing is lost silently.** A file replaced or deleted by the other PC is moved into a history folder first, a missing folder is never read as "everything was deleted", and a big deletion needs a yes.

These are covered by `tests/cowork.rs`.

## Not protected

- Discovery announcements (device name, addresses, LANShare version) are sent in the clear, so others on the network can see that a PC runs LANShare and what it is called.
- Who talks to whom, when, and roughly how much is visible on the network.

## Firewall rules

The firewall rules LANShare adds (see [Windows Firewall](network.md#windows-firewall)) only allow connections from the local subnets.
