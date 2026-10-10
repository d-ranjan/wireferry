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

This stops anyone from passing as a device later. It doesn't stop someone who already pretended to be that device at the very first contact (see [Not protected](#not-protected)).

A device gets a new key when:

- Windows was reinstalled;
- LANShare was uninstalled with its settings deleted (it then also comes back as a new device, without the old conversation);
- the key file couldn't be read, for example after an administrator reset the Windows password.

## Contacts

Being a [contact](using.md#contacts) is a choice the people make, not a check of the key: one PC sends a request, the other accepts it. Both PCs store it with the remembered key (`devices.json`), so a request or an acceptance only counts for the key that made it. Removing a contact only changes that flag; the key stays remembered.

Contacts can share folders (see [Shared folders](#shared-folders)), and **Ask for PCs not in contacts** asks before taking files from anyone else.

## Confirming a changed key

**Confirm again** (in the warning about a changed key) makes the other PC show a random 6-digit number. Its person tells it to the person asking, for example over the phone, who types it on their own PC. Both PCs then trust each other's current keys; a contact stays a contact.

Typing the number, rather than comparing two codes and clicking OK, means the check can't be skipped by clicking through: nobody gets confirmed without the number from the other screen.

The number goes into a password-authenticated key exchange ([SPAKE2](protocol.md#confirming-a-changed-key)) together with both PCs' keys. Both sides prove to each other that they ended up with the same secret, which happens only if they used the same number and see the same two keys. Someone sitting in the middle holds a different key towards each side, so they would have to guess the number: each try tests a single number and gives nothing away about it, and there are three tries per number. Their chance is about three in a million. Each PC checks the other's proof itself, so neither has to take the other's word for it.

The number only helps if it travels outside LANShare: by phone, or in person.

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

- **Only contacts.** A co-work connection is accepted only from a contact whose key matches. A PC that removed a contact still accepts it until it has told it that each shared folder stopped, and declines any new share request.
- **Every path is checked.** Paths from the other PC must stay inside the shared folder: no `..`, drive letters, reserved names, 8.3 short names or the `.lanshare` folder, and no junctions or links inside it. A file is only sent if it is one the other PC may have.
- **Nothing is lost silently.** A file replaced or deleted by the other PC is moved into a history folder first, a missing folder is never read as "everything was deleted", and a big deletion needs a yes.

These are covered by `tests/cowork.rs`.

## Not protected

- Discovery announcements (device name, addresses, LANShare version) are sent in the clear, so others on the network can see that a PC runs LANShare and what it is called. A PC set to be seen by [contacts only](using.md#who-can-see-this-pc) sends them only to its contacts, so on a switched network only they receive them; someone who can watch the network can still read them.
- A PC seen by contacts only closes connections from other addresses before the handshake. On a network where addresses are shared or can be faked, someone at a contact's address still learns, from the handshake, which PC answers; they can't send it anything.
- Who talks to whom, when, and roughly how much is visible on the network.
- The very first contact. A contact request isn't checked with a number, so someone who pretends to be a PC on the network *before that PC ever talked to yours*, and whom you then accept, would be remembered with their own key. Once the real PC's key is remembered, nobody else can take its place. On a home or office network this is unlikely; the conversation then shows a changed key as soon as the real PC turns up.

## Updates

Updates are signed with an Ed25519 key whose public half is built into LANShare; only the [update master](updates.md#the-update-master) holds the secret half, encrypted with DPAPI like `key.dat`. Once PCs fetch updates (not built yet), an installer counts as an update only if its size, BLAKE3 hash and version match a description the master signed, and only if it is newer than the LANShare it would replace, so nobody else on the network can offer one and an old signed installer can't take a PC back. Whoever gets hold of the secret half can publish updates; see [Updates](updates.md#the-update-master) for replacing the key.

## Firewall rules

The firewall rules LANShare adds (see [Windows Firewall](network.md#windows-firewall)) only allow connections from the local subnets.
