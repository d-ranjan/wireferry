# Protocol

All integers are little-endian. The code is in [`src/proto.rs`](../src/proto.rs) (formats) and [`src/discovery.rs`](../src/discovery.rs) (announcements).

## Discovery

Every device broadcasts a JSON announcement over UDP (default port 41816) every 2 seconds, to `255.255.255.255` and to the broadcast address of each network interface:

```json
{"app": "lanshare", "v": 1, "uuid": "…", "name": "Office PC", "os": "windows", "port": 41818, "ips": ["192.168.1.20", "10.10.0.5"]}
```

| Field | Meaning |
|---|---|
| `uuid` | Stable identity of this device (per profile) |
| `name`, `os` | Shown in the device list |
| `port` | The TCP port this device receives on |
| `ips` | All of its IPv4 addresses; receivers try those in a subnet they share first |

A device that hasn't announced itself for **Show offline after** seconds is shown as offline.

## Transfers

A transfer uses one or more TCP connections to the receiver's transfer port (default 41818). Each connection goes through these steps:

| Step | Direction | Content |
|---|---|---|
| Header | sender → receiver | `"LSH1"`, `u32` length, JSON header: `transfer_id`, the sender (`sender_uuid`, `sender_name`, `sender_os`, `sender_port`), `stream` and `streams` (this connection's index and the total), and `items` (the full file list) |
| Accept | receiver → sender | `0`, or `1` + `u16` length + reason (e.g. `declined`) |
| Data | sender → receiver | frames `u32 item, u64 offset, u32 len` + bytes; end marker `item = u32::MAX` |
| Done | receiver → sender | `0`, or `1` + reason |

The streams of one transfer share its `transfer_id`. Each stream sends whichever 4 MB chunks it takes from the shared queue, so a frame says which file (`item`) and where in it (`offset`) its bytes go.

## Messages

A text message is a single request on the transfer port:

| Step | Direction | Content |
|---|---|---|
| Message | sender → receiver | `"LSM1"`, `u32` length, JSON `{id, sender_uuid, sender_name, sender_os, sender_port, text}` (text up to 64 KB) |
| Reply | receiver → sender | as Accept above |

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
