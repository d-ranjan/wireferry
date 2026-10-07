# Protocol

The code is in [`src/proto.rs`](../src/proto.rs) (formats) and [`src/discovery.rs`](../src/discovery.rs) (announcements). This page describes protocol **1**.

All integers are big-endian (network byte order). Everything after the start of a connection is encrypted (see [Security](security.md)).

## Versions

Every announcement and every request carries the protocol number (`PROTOCOL` in `src/proto.rs`). Two LANShares exchange files and messages only when their protocol numbers match. The number goes up with every incompatible change to anything on this page.

A device with a different protocol stays in the device list, marked "Has an older LANShare" or "Has a newer LANShare". Sending to it is switched off. If a request from another protocol arrives anyway, the receiver answers with an error starting with `LANShare version mismatch`, naming its own version, and closes the connection.

So that this keeps working across versions, three things never change:

- the start of every request: the `LANS` marker followed by the protocol number;
- the reply format;
- the announcement fields `app`, `v` (the protocol) and `uuid`.

Pre-release builds (before version checks) used a different format but also announced `v: 1`. They are recognised by announcing no `version`, and shown as "Has an older LANShare".

## Discovery

Every device broadcasts a JSON announcement over UDP (default port 41816) every 2 seconds, to `255.255.255.255` and to the broadcast address of each network interface:

```json
{"app": "lanshare", "v": 1, "version": "0.1.0", "uuid": "…", "name": "Office PC", "os": "windows", "port": 41818, "ips": ["192.168.1.20", "10.10.0.5"]}
```

| Field | Meaning |
|---|---|
| `v` | The protocol number |
| `version` | The LANShare version, for people to read |
| `uuid` | Stable identity of this device (per profile) |
| `name`, `os` | Shown in the device list |
| `port` | The TCP port this device receives on |
| `ips` | All of its IPv4 addresses; receivers try those in a subnet they share first |

A device that hasn't announced itself for **Show offline after** seconds is shown as offline.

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
| 1 | kind: `1` transfer, `2` message, `3` code check |
| 4 | JSON length (`u32`) |
| … | JSON |

A reply is `0` for ok, or `1`, then a `u16` length, then the reason as UTF-8 (for example `declined`).

The `sender_uuid` of a request must be the id from the client's hello. A device whose key differs from the one remembered for it gets the reply `LANShare couldn't confirm this PC`; this check doesn't apply to code checks.

## Transfers

A transfer uses one or more TCP connections. Each one goes through these steps:

| Step | Direction | Content |
|---|---|---|
| Request | sender → receiver | kind `1`; JSON header: `transfer_id`, the sender (`sender_uuid`, `sender_name`, `sender_os`, `sender_port`, `app_version`), `stream` and `streams` (this connection's index and the total), and `items` (the full file list) |
| Accept | receiver → sender | a reply |
| Data | sender → receiver | frames `u32 item, u64 offset, u32 len` + bytes; end marker `item = u32::MAX` |
| Done | receiver → sender | a reply |

The streams of one transfer share its `transfer_id`. Each stream sends whichever 4 MB chunks it takes from the shared queue, so a frame says which file (`item`) and where in it (`offset`) its bytes go.

## Messages

A text message is a single request:

| Step | Direction | Content |
|---|---|---|
| Request | sender → receiver | kind `2`; JSON `{id, sender_uuid, sender_name, sender_os, sender_port, app_version, text}` (text up to 64 KB) |
| Reply | receiver → sender | a reply |

The id makes retries idempotent: a message that arrives twice is shown once.

## Checking the code

| Step | Direction | Content |
|---|---|---|
| Request | A → B | kind `3`; JSON `{sender_uuid, sender_name, sender_os, sender_port, app_version, commitment}` |
| Value | B → A | a reply, then B's random value (32 bytes) |
| Reveal | A → B | A's random value (32 bytes) |
| Check | B → A | a reply: an error if A's value doesn't match its commitment |

`commitment` is the BLAKE3 hash (in derive-key mode, context `LANShare 2026 pairing commitment`) of A's random value, as hex. The code is the BLAKE3 hash (context `LANShare 2026 pairing code`) of A's public key, B's public key, A's value and B's value; its first 8 bytes as a big-endian number, modulo 1,000,000.

## Limits

The receiver rejects anything beyond these (see [Security](security.md)):

| | Limit |
|---|---|
| Header | 64 MB |
| Files per transfer | 2,000,000 |
| Streams per transfer | 16 |
| Chunk | 16 MB |
| Message text | 64 KB |
| Code check request | 4 KB |
