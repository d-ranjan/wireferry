# Protocol

The code is in [`src/proto.rs`](../src/proto.rs) (formats) and [`src/discovery.rs`](../src/discovery.rs) (announcements). This page describes protocol **1**.

All integers are big-endian (network byte order). Everything after the start of a connection is encrypted (see [Security](security.md)).

## Versions

Every announcement and every request carries the protocol number (`PROTOCOL` in `src/proto.rs`). Two LANShares exchange files and messages only when their protocol numbers match. The number goes up with every incompatible change to anything on this page.

A device with a different protocol stays in the device list, marked "Has an older LANShare" or "Has a newer LANShare". Sending to it is switched off. If a request from another protocol arrives anyway, the receiver answers with an error starting with `LANShare version mismatch`, naming its own version, and closes the connection.

So that this keeps working across versions, these things never change:

- the start of every request: the `LANS` marker followed by the protocol number;
- the reply format;
- the announcement fields `app`, `v` (the protocol), `uuid` and `update`;
- [fetching an update](#fetching-an-update), all of it.

Pre-release builds (before version checks) used a different format but also announced `v: 1`. They are recognised by announcing no `version`, and shown as "Has an older LANShare".

## Discovery

Every device broadcasts a JSON announcement over UDP (default port 41816) every 2 seconds, to `255.255.255.255` and to the broadcast address of each network interface:

```json
{"app": "lanshare", "v": 1, "version": "0.1.4", "uuid": "…", "name": "Office PC", "os": "windows", "port": 41818, "ips": ["192.168.1.20", "10.10.0.5"]}
```

| Field | Meaning |
|---|---|
| `v` | The protocol number |
| `version` | The LANShare version, for people to read |
| `uuid` | Stable identity of this device (per profile) |
| `name`, `os` | Shown in the device list |
| `port` | The TCP port this device receives on |
| `ips` | All of its IPv4 addresses; receivers try those in a subnet they share first |
| `update` | Only from the [update master](updates.md#the-update-master), once it has published an update: that update's version |

A device that hasn't announced itself for **Show offline after** seconds is shown as offline.

A device set to be seen by its contacts only (Settings → Privacy) doesn't broadcast. It sends the same announcement, on the same port, directly to each contact's addresses: those in the device list, plus the ones it saved the last time each contact announced itself (`devices.json`, so two such devices find each other after a restart). It also sends it to devices it has an open contact request to, so that they can answer. It still listens to everyone's broadcasts, but answers a newcomer only if that is a contact. While **Let people find me** runs, it broadcasts as usual.

Such a device also closes every connection that doesn't come from an address of one of those devices, before the handshake (which would tell the other side who it is), and every connection whose hello names another device, before reading the request. Nothing is replied: to anyone else it looks offline.

## Connections

Every TCP connection to the transfer port (default 41818) opens with:

| Step | Direction | Content |
|---|---|---|
| Start | client → server | `LANS`, the protocol number (`u32`), then Noise handshake message 1 |
| Answer | server → client | a reply (`0`, or a version mismatch), then handshake message 2 with the server's hello |
| Finish | client → server | handshake message 3 with the client's hello |

The handshake is `Noise_XX_25519_ChaChaPoly_BLAKE2s`, with `LANS` and the protocol number as its prologue. Handshake messages are a `u16` length plus the message. A hello is JSON `{"uuid": "…"}`: the LANShare id of the side that holds the key the handshake proved.

After that, both directions are a sequence of encrypted records, each a `u16` length plus at most 65,535 bytes of ciphertext. Everything below travels inside them.

## Requests and replies

The first thing inside an encrypted connection is a request:

| Bytes | Content |
|---|---|
| 1 | kind: `1` transfer, `2` message, `4` co-work session, `5` change, `6` resume question, `7` key confirmation, `8` contact request (`3` was the old code check; it is refused) |
| 4 | JSON length (`u32`) |
| … | JSON |

A reply is `0` for ok, or `1`, then a `u16` length, then the reason as UTF-8 (for example `declined`).

The `sender_uuid` of a request must be the id from the client's hello. A device whose key differs from the one remembered for it gets the reply `LANShare couldn't confirm this PC`; this check doesn't apply to key confirmations.

## Transfers

A transfer uses one or more TCP connections. Each one goes through these steps:

| Step | Direction | Content |
|---|---|---|
| Request | sender → receiver | kind `1`; JSON header: `transfer_id`, the sender (`sender_uuid`, `sender_name`, `sender_os`, `sender_port`, `app_version`), `stream` and `streams` (this connection's index and the total), and `items` (the full file list: `path`, `size`, `dir`, and `modified` in milliseconds since 1970); for a resumed transfer also `resume_of` (the failed transfer's id) and `resume` (`{item, offset}`) |
| Accept | receiver → sender | a reply |
| Data | sender → receiver | frames `u32 item, u64 offset, u32 len` + bytes; end marker `item = u32::MAX` |
| Done | receiver → sender | a reply |

The streams of one transfer share its `transfer_id` (a UUID; the receiver refuses ids that aren't letters, digits and `-`, or that it already has). Each stream sends whichever 4 MB chunks it takes from the shared queue, so a frame says which file (`item`) and where in it (`offset`) its bytes go.

### Resuming

The receiver writes every file in order, so what a failed transfer received is everything before one position: the next `item` and `offset` it needed. It keeps that in the hidden staging folder for 7 days, described in `.lanshare-incoming-<id>.json` next to it (`{id, sender, manifest, at, kept}`) so it survives a restart; at most 8 failed transfers are kept, and one the person there cancelled or declined is removed at once. **Retry** on the sender first asks where to continue:

| Step | Direction | Content |
|---|---|---|
| Request | sender → receiver | kind `6`; JSON `{sender_uuid, sender_name, sender_os, sender_port, app_version, transfer_id, manifest}`: the failed transfer's id and the BLAKE3 hash (hex) of the JSON file list as it is now |
| Reply | receiver → sender | a reply; when ok, `u32 item` and `u64 offset` follow |

The answer is ok only when the receiver still has that transfer from this sender with the same file list, sizes and change times. The sender then starts a new transfer (a new `transfer_id`) with `resume_of` and `resume` in its header and sends only the frames from that position on; the receiver checks the header against what it kept again and replies `can't resume` if anything differs, and the sender then starts over. A LANShare that doesn't know kind `6` closes the connection without a reply, which the sender takes as "start over".

## Messages

A text message is a single request:

| Step | Direction | Content |
|---|---|---|
| Request | sender → receiver | kind `2`; JSON `{id, sender_uuid, sender_name, sender_os, sender_port, app_version, text}` (text up to 64 KB) |
| Reply | receiver → sender | a reply |

The id makes retries idempotent: a message that arrives twice is shown once.

## Editing and deleting

A change to something sent earlier is a single request:

| Step | Direction | Content |
|---|---|---|
| Request | sender → receiver | kind `5`; JSON `{sender_uuid, sender_name, sender_os, sender_port, app_version, op, …}` with `op` one of `edit_message` (`id`, `text`), `delete_message` (`id`), `delete_transfer` (`id`) |
| Reply | receiver → sender | a reply: ok, or an error such as `it could not be changed` |

The receiver applies it only to an item it received from that sender (a message by `id`, a transfer by `transfer_id`), and a transfer only once it has finished. Deleting removes the text, name and location from memory and history, and the receiver deletes what the transfer put in its download folder for good (never folders that were already there) (not into the Recycle Bin); if that fails, the reply is an error and nothing changes. The reply to anything that can't be done is `it could not be changed`. Nothing is retried: the sender applies the change on its side only after the reply is ok.

## Contact requests

Kind `8`, JSON `{sender_uuid, sender_name, sender_os, sender_port, app_version, op}`, answered with a reply. Both PCs keep open requests in memory only, so a request and its answer each need the other PC online.

| `op` | From | Meaning |
|---|---|---|
| `ask` | A → B | Please add me. After an ok reply, one more byte: `0` the request waits for B's person, `1` the two are contacts now (B already had A as a contact, or had asked A too) |
| `accept` | B → A | B's person accepted. A adds B if it still has a request open to B; otherwise the reply is the error `the request has ended` |
| `decline` | B → A | B's person declined; A drops its request |
| `withdraw` | A → B | A takes its request back |

Each side adds the other only for the key the request came with.

## Confirming a changed key

A asks B to confirm their keys. B shows a random number from 000000 to 999999; A's person types it. The code is in [`src/secure/pairing.rs`](../src/secure/pairing.rs).

| Step | Direction | Content |
|---|---|---|
| Request | A → B | kind `7`; JSON `{sender_uuid, sender_name, sender_os, sender_port, app_version}` |
| Shown | B → A | a reply: ok once B shows its number |
| Try | A → B | `1`, A's SPAKE2 message (33 bytes), made from the typed number |
| Answer | B → A | `2`, B's SPAKE2 message (33 bytes), B's proof (32 bytes) |
| Proof | A → B | `3`, A's proof (32 bytes), if B's proof was right |
| Wrong | A → B | `4`, if it wasn't: the person types again, and A sends a new Try |
| Confirmed | B → A | `5`, once A's proof was right; both now trust each other's key |
| End | either | `6`, then why (1 byte): `1` declined, `2` stopped, `3` too many tries, `4` the number expired |

SPAKE2 runs over Ed25519 (the `spake2` crate), with A as side A and B as side B. The password is the number as six ASCII digits; the identities are A's and B's public keys. From the secret it yields, `k` is the BLAKE3 key derived with context `LANShare 2026 trust proof`; A's proof is BLAKE3 keyed with `k` over `requester`, B's over `responder`.

B answers at most three Tries per number and ends the request after the third wrong one, or after 5 minutes. A also gives up after three wrong numbers on its own, so that a fake B can't keep it guessing. Reading waits as long as the people need (no 60-second timeout here).

## Co-work sessions

A co-work session (see [Co-work](cowork.md)) is one long connection between two devices that share folders. Only a device whose code was checked may open one; otherwise the reply is an error.

| Step | Direction | Content |
|---|---|---|
| Request | A → B | kind `4`; JSON `{sender_uuid, sender_name, sender_os, sender_port, app_version}` |
| Reply | B → A | a reply |
| Frames | both ways | until the connection ends |

If both devices open a session at once, the one opened by the device with the lower key is kept and the other is closed. A session is dropped after 45 seconds of silence; each side sends `ping` every 15 seconds.

Each frame is `u8 type | u32 length | payload`:

| Type | Payload | Limit |
|---|---|---|
| `1` control | a JSON message with a `"t"` field naming it | 8 MB |
| `2` data | `u32` transfer id, `u64` offset, then bytes | 64 KB of bytes |

Control messages:

| `t` | Fields | Meaning |
|---|---|---|
| `hello` | `name`, `version` | First message each way |
| `share_request` | `folder` (an id), `name` | Asks to share a folder |
| `share_answer` | `folder`, `accepted` | The answer; repeated if the request is |
| `share_stop` | `folder` | Sharing ends; answered with the same message |
| `state` | `folder`, `page`, `last`, `entries` | A page of the sender's files; page `0` starts a new list. Entries are `{path, id, size, mtime}`; `id` is the BLAKE3 of the contents as lowercase hex, or `<dir>`; an entry with any other `id` is ignored |
| `resync` | `folder` | Send your list again |
| `change` | `folder`, `path`, `entry` | One file changed, or is gone (`entry` is null) |
| `get` | `folder`, `id`, `path`, `hash`, `offset` | Send this file from `offset`; the answer is data frames with this `id`, then `file_done` |
| `get_failed` | `id`, `reason` | The file can't be sent (it changed, or isn't shared) |
| `file_done` | `id` | All data of a transfer was sent |
| `applied` | `folder`, `path`, `hash` | The sender now has this version (`hash` null: gone) |
| `editing` | `folder`, `files` | The files the sender has open for editing |
| `ping` | | Keeps the connection alive |

Paths are relative to the shared folder, use `/`, and must pass the checks in [Co-work](cowork.md#paths). Times are milliseconds since 1970.

## Fetching an update

A LANShare that hears an `update` newer than its own version fetches it (see [Updates](updates.md#how-the-other-pcs-update)). This works between any two versions, so it uses neither the protocol number nor encryption: the installer isn't secret, and the master's signature shows whether it arrived unchanged.

| Step | Direction | Content |
|---|---|---|
| Start | client → master | `LANS`, then the `u32` `0xFFFFFFFF` in place of a protocol number (never a protocol) |
| Answer | master → client | a reply: `0`, or `1` and a reason (`no update` from any other device) |
| Description | master → client | `u32` length (at most 64 KB), then JSON `{"version", "size", "hash", "signature"}`: `hash` is the installer's BLAKE3 hash, `signature` the Ed25519 signature of the [signed text](updates.md#publishing-an-update), both hex |
| Installer | master → client | `size` bytes (at most 200 MB) |

The client then closes the connection. It keeps the installer only if the signature is the master's, the version is newer than its own, and the size and hash match.

## Limits

The receiver rejects anything beyond these (see [Security](security.md)):

| | Limit |
|---|---|
| Header | 64 MB |
| Files per transfer | 2,000,000 |
| Streams per transfer | 16 |
| Chunk | 16 MB |
| Message text | 64 KB |
| Key confirmation, contact, co-work or resume request | 4 KB |
| Connections at once | 256, and 48 from one address |
| Time to finish the handshake and send the request | 10 s |
| Co-work control message | 8 MB |
| Co-work data frame | 64 KB |
| Co-work path | 400 characters |
