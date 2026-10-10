# Updates

The code is in [`src/update/`](../src/update/), and Send to everyone in [`src/send.rs`](../src/send.rs).

LANShare updates itself on a network without internet access. One PC is the **update master**. Only the master can publish an update and send to everyone. Every other LANShare learns the master's version from its announcements. When the master has a newer one, the other LANShare downloads it, checks it, and can't be used until it has been updated.

## The update master

The master is the PC that holds the **update key**, an Ed25519 key pair made once:

- The public half is built into LANShare (`src/update/master.pub`). Every copy of LANShare therefore knows which updates are genuine, with nothing to set up. A build without one (the file holds only comments) has no update master.
- The secret half lives on the master only, encrypted for the Windows user like `key.dat` (DPAPI), in `%APPDATA%\lanshare\config\update-key.dat`. Keep a copy off the network, for example on a USB stick.

### Making the key and the master

1. Make the key pair once, on the PC you build on:

   ```powershell
   cargo run --bin update-key -- E:\update-key.txt
   ```

   This writes the public half into `src/update/master.pub` (commit it) and the secret half, 64 hex digits, to the file you name. It refuses to replace a key that is already there unless you add `--replace`, and never overwrites the secret file.
2. Build LANShare and install it on the master.
3. On the master, once: `lanshare.exe --update-master E:\update-key.txt`. It checks that the file holds the secret half of the built-in key, stores it, and says so in a message box. Quit a running LANShare from the tray and start it again. From then on that PC shows **Settings → Updates** and **Send to everyone**. No other PC shows either.

With `--profile <name>` the key is stored for that profile (`update-key-<name>.dat`), like the rest of its settings.

If the secret is lost, a new key pair has to be made (`--replace`), and the build with the new public key installed by hand on every PC (with **Send to everyone**, see below). If it leaks, anyone on the network can publish an update, so make a new one the same way. A stored key that doesn't match the built-in one is ignored.

The master is always visible to everyone. **Only contacts** (Settings → Privacy) is not offered on the master, because every PC must be able to find it; if it was chosen before the PC became the master, it is ignored.

## Publishing an update

1. Build the installer as usual (`tools\build-installer.ps1`).
2. On the master: **Settings → Updates → Publish update → Choose…**, and choose `LANShare-Setup-x.y.z.exe`.
3. LANShare checks that it is LANShare's installer (its description is `LANShare Setup`) and reads the version from its version information (`VersionInfoVersion` in `installer\lanshare.iss`). Installers built before that line was added have no version and are refused. So is one that isn't newer than the update published last.
4. It copies the installer to `%APPDATA%\lanshare\update\` (`update-<profile>` for a profile) as `LANShare-Setup-<version>.exe`, signs the copy, and writes its description next to it: `update.json`, with the version, size, hash and signature. The previous update there is deleted.
5. From then on, the master's announcements say which version it has, and it hands the installer to every LANShare that asks.

The master itself then updates like every other PC (see below), unless it already runs that version.

The signature covers this text, as UTF-8, four lines separated by a line feed (none after the last):

```text
LANShare update
<version>
<size in bytes>
<BLAKE3 hash of the installer, hex>
```

## How the other PCs update

1. The master's announcement carries `"update": "0.1.5"`. Older versions ignore the extra field.
2. A LANShare that hears a version newer than its own (and than an update it already has) fetches the installer from that device in the background, into `%APPDATA%\lanshare\update-download\` (`update-download-<profile>` for a profile), kept like the master's. LANShare stays usable while it downloads.
3. It checks the size, the hash and the signature against the built-in public key. Anything that doesn't match is deleted and logged; after a failure it waits a minute before trying again.
4. Once the installer has been checked, the window shows only the update screen (below). If the window is hidden, a tray notification says "LANShare needs to update"; opening LANShare shows the screen.
5. **Update now** waits for running transfers to finish, checks the installer once more, then runs it silently (`/SILENT /SUPPRESSMSGBOXES /NORESTART /RELAUNCH=1`). Windows asks for administrator approval once, then Setup closes LANShare, installs the new version and starts it again. An installer that changed on the PC since it was fetched is deleted and fetched again.

The master updates the same way, from the update it published: right after publishing, and at every start until it runs that version.

At startup, an update fetched earlier that is still newer than this LANShare, and still intact, brings the update screen back straight away; older ones are deleted. So the update survives quitting LANShare or restarting the PC.

A PC that was off when the update was published updates the next time LANShare starts while the master is on. Nothing is downloaded while the master is off, so nothing changes on those PCs until they meet it. A build without an update key built in never fetches anything.

LANShare never installs a version older than or equal to its own, even if it is signed. An old signed installer therefore can't be used to go back.

### The update screen

The whole window, nothing else:

> **LANShare needs to update**
> Version 0.1.5 is ready. LANShare can be used again once it has been updated.
> **[Update now]**

- While transfers are running, the button reads **Waiting for transfers to finish…** and starts the update once they're done.
- If administrator approval is declined or Setup fails, the screen stays with **Update now**, plus a line saying it didn't work.
- Behind the screen, LANShare keeps running: messages and files keep arriving and are there after the update. Accept/Decline questions wait until after the update; they don't hold the update up.

## Send to everyone

On the master only. **Send to everyone** (under the search field, above the device list) opens a dialog with a message box and **Files…** and **Folder…**; it says how many devices it goes to and how many of them are offline. Sending creates one ordinary transfer or message for each device in the list, in that device's conversation: online and offline devices, and remembered conversations. A toast then says how many get it now and how many later. Receivers need nothing new, so it also works for PCs still on an older LANShare (as long as they speak the same protocol). That is how the first version with updates gets installed everywhere: send them its installer and have it run by hand.

**Offline devices.** A transfer to a device that is offline (or speaks another protocol) waits: its bubble says **Sends when Office PC is online**, with an empty ring to cancel it; a message shows 🕓. Every 2 seconds the master looks for devices that are back (`send::send_waiting`), and starts what waits for them. Waiting items are saved in history (status `waiting`) and loaded at startup, however old, so they survive restarts on either side. After 7 days they are marked **Not delivered** and can be retried as usual. Quitting doesn't count them as running. **Delete for me** on one stops it, and clearing the conversation cancels them all.

The receiving PC treats these like anything else it's sent: **Ask before receiving** applies as usual.

## Wire format

See [Protocol](protocol.md#fetching-an-update) for the format.

### Announcement

The master adds one field (see [Protocol](protocol.md#discovery)):

| Field | Meaning |
|---|---|
| `update` | The version of the update this device hands out (absent on every other device) |

### Fetching an update

Fetching must work between any two versions, so that an old LANShare can always update from a newer master. The connection therefore doesn't use the protocol number or the encryption. Its start uses a reserved number that is never a protocol, and its format never changes:

| Step | Direction | Content |
|---|---|---|
| Start | client → master | `LANS`, then `u32` `0xFFFFFFFF` (update) |
| Answer | master → client | a reply (`0`, or `1` and a reason, e.g. `no update`) |
| Description | master → client | `u32` length, then the JSON of `update.json`: `{"version", "size", "hash", "signature"}` (`hash` hex BLAKE3, `signature` hex Ed25519) |
| Installer | master → client | `size` bytes |

Encryption isn't needed: the installer isn't secret, and the signature shows whether it came from the master unchanged. Any device other than the master answers `no update`. The client accepts at most 200 MB.

The listener recognises the reserved number at the start of a connection (`secure::accept_any`), before any encryption. A hidden PC (never the master) has already closed connections from strangers by then.

## The installer

- `VersionInfoVersion` and `VersionInfoDescription` in `installer\lanshare.iss` give the installer the version and description that **Publish update** checks.
- A `[Run]` entry starts LANShare again after an update (`/RELAUNCH=1`); the usual one is skipped in silent mode.
- Nothing else changes: Setup already closes the running LANShare and keeps the settings and start-at-sign-in choice.

## Rolling it out

1. Release the first version with updates (no protocol change needed).
2. Make the update key, and make one PC the master.
3. Use **Send to everyone** from the master to send its installer. Each PC runs it once by hand, and PCs that are off get it when they come back.
4. From the next release on, publish on the master. Every PC updates itself.
