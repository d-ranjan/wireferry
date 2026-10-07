# Protocol

The code is in [`src/proto.rs`](../src/proto.rs) (formats) and [`src/discovery.rs`](../src/discovery.rs) (announcements). This page describes protocol **1**.

All integers are big-endian (network byte order).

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

## Requests and replies

Every TCP connection to the transfer port (default 41818) opens with a request:

| Bytes | Content |
|---|---|
| 4 | `LANS` |
| 4 | protocol number (`u32`) |
| 1 | kind: `1` transfer, `2` message |
| 4 | JSON length (`u32`) |
| … | JSON |

A reply is `0` for ok, or `1`, then a `u16` length, then the reason as UTF-8 (for example `declined`).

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

## Limits

The receiver rejects anything beyond these (see [Security](security.md)):

| | Limit |
|---|---|
| Header | 64 MB |
| Files per transfer | 2,000,000 |
| Streams per transfer | 16 |
| Chunk | 16 MB |
| Message text | 64 KB |
