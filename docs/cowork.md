# Co-work

Co-work keeps a folder the same on two computers, so two people can work on the same files without sending them back and forth. Each shared folder is between exactly two devices and syncs on its own; different folders can be shared with different devices. This page is how it works and why. The code is in [`src/cowork/`](../src/cowork/) and [`app/src/ui/cowork.rs`](../app/src/ui/cowork.rs) (files and threads in [Architecture](architecture.md)), the wire messages in [Protocol](protocol.md#co-work-sessions).

Co-work is a second engine beside chat, with its own sessions and database. It shares the rest: the window, tray, profiles, settings, log, port, firewall rule, keys and encryption. It reads the device list and keys from the shared state and receives its sessions from the listener; it touches nothing else of chat, and adds nothing to the chat timeline.

## Using it

In the chat with a device, **Work on a folder together** (the folder icon in the header) asks to share a folder. The other device gets a banner in the same chat with **Accept** and **Decline**, then chooses where the folder goes: by default `Documents\WireFerry\<name>`, or a folder that already holds copies (those aren't sent again). From then on the folders stay the same whenever both are on; changes made while one is off travel when they meet again.

Everything about a shared folder is in that chat: a chip under the header per folder with its state ("Reports · Up to date", "Report.docx · Ana is editing"), banners for requests and warnings, and the folder panel on the right: files needing attention (conflict copies, files waiting to close, deletions waiting for approval), transfers, the file list, old versions with **Restore**, **Open folder** and **Stop sharing**. Stopping ends syncing on both sides; the files stay.

Rules: a folder is shared with one device only, and shared folders can't be inside each other.

## Security

The network isn't trusted: names and addresses can be faked, so co-work trusts only keys.

- **Only contacts.** A session uses chat's Noise handshake and is accepted only from a contact whose key matches. Remembering a key at first contact, enough for chat, isn't enough here: a shared folder keeps exchanging files for as long as it exists, so the people must have chosen each other. Removing a contact stops its folders on both sides (the files stay). A device that removed a contact still lets it in until each stopped folder has been told so.
- **Share requests** are a session's first messages, so they only come from contacts.
- **Every path** from the other device is checked ([Paths](#paths)) and stays inside the shared folder.
- **No firewall changes**: co-work uses the transfer port. Either device can connect, so one accepting connections is enough.

## Sync

### The "last agreed" record

For every file, each device remembers the version both last agreed on (its hash). When they compare (on connecting, and on every change), each file falls into one case:

| This PC | Other PC | Result |
|---|---|---|
| Same as the other PC | | Nothing to do (also covers identical files the first time) |
| Unchanged | Changed | Take the other PC's version |
| Changed | Unchanged | The other PC takes this one |
| Changed | Changed, differently | Conflict copy |
| Deleted | Changed | The change wins; the file comes back |
| Deleted | Unchanged | The other PC deletes it too (into history) |

"Changed" means different from the last agreed version; a file never agreed on counts as changed. Both devices reach the same decision on their own. If the two records disagree (a crash between saving a file and recording it), the result is a conflict copy, so nothing is lost. There are no deletion records, so a device that was off for months can't bring deleted files back.

### Conflicts

The newer save keeps the name; the other version is renamed on its own device to `Report (Ana's PC 2026-10-07 14.32).docx` and syncs like a new file. On equal times, the device with the lower key wins. The device that lost the name shows the copy in its panel and a notification.

### Renames and moves

Not tracked. Before downloading a file, the receiver looks for a file with the same contents in the folder and copies it locally instead, so a rename or move costs a local copy, not a transfer.

### Detecting changes

- A watcher on the folder. Windows' `ReadDirectoryChangesW` only reports to a request that is pending, so two overlapped requests are always pending and nothing falls in a gap when the PC is busy. Linux uses inotify ([Linux](linux.md#working-on-a-folder-together)), macOS FSEvents ([Mac](mac.md#working-on-a-folder-together)).
- A file is handled once its size and time have been still for 2 seconds and it can be opened for reading. Office saves through temporary files and renames, so only the final file counts.
- Files are hashed with BLAKE3; one whose size and time match the database isn't hashed again.
- A full scan runs at startup and every 10 minutes, in case the watcher missed something.

### Receiving a file

1. It is written into `.lanshare\incoming\` inside the shared folder (same drive, so the final move is instant), continuing where an interrupted download stopped if the source hasn't changed.
2. Its hash is checked; on a mismatch it is fetched again.
3. The current file goes into history, and the new one into place.
4. If the file is open here (locked by its program, or its lock file is there), the new version waits ("Waiting for Report.docx to close", checked every 5 seconds). If the open file is saved meanwhile, the conflict rule applies.

### Safety

- Each shared folder holds a hidden `.lanshare` folder with an ID file. If either is missing (drive unplugged, folder moved), syncing stops and the chip says "Folder not found": a missing folder is never read as "everything was deleted".
- Deletions from the other device are gathered for a moment, so a big deletion is seen as one. If it would delete more than half the files (and more than 10), nothing is deleted until the person chooses: delete them, or keep them (they then go back to the other device).
- Nothing is overwritten or deleted without first going into history.

### Ignored files

Never synced: Office owner files `~$*` and LibreOffice lock files `.~lock.*#` (watched for editing, below); Office temporary files (`~WRL*.tmp`, `~WRD*.tmp`, extension-less names of exactly 8 hex characters); `*.tmp`, `Thumbs.db`, `desktop.ini`; the `.lanshare` folder. Empty folders sync.

## Files being edited (Word, Excel, PowerPoint)

Office creates a hidden owner file `~$name` next to an open document (for long names it replaces the first characters, so it is matched by the rest of the name). LibreOffice keeps `.~lock.<name>#`.

- **Detecting editing.** On Windows a document with an Office owner file counts as open while it can't be opened without letting others write to it, which also sees through owner files left by a crash; checked every 5 seconds. LibreOffice doesn't lock documents, so its lock file is taken at its word, and so is Office's on Linux and Mac.
- **Telling the other device.** Each side sends the files it has open when they connect, and every change after that.
- **While the other side edits a file you don't have open,** your copy is marked read-only, so Office opens it read-only, and the chip shows "Report.docx · Ana is editing". The mark is lifted while applying Ana's saves, and removed once she closes the file and her last save has arrived. WireFerry only removes marks it set (recorded in its database).
- **Both open at once:** both see "Ana is also editing Report.docx. Save your changes as a copy, or close it." If both save anyway, the second save becomes a conflict copy.
- **The other device goes offline while editing:** the mark stays, and **Unlock** in the panel lets you edit anyway.

## History

Old versions live in `.lanshare\history\` under the file's path, named `Report 2026-10-07 14.32.docx`. Each device keeps its own; it never syncs. A version is kept whenever sync replaces or deletes a file; your own saves aren't versioned. **Restore** copies a version back as an ordinary change, so it syncs.

Retention, at startup and once a day: replaced versions 7 days, deleted files 30 days, at most 10 versions per file.

## Protocol

A co-work session is one more request kind on the transfer port, so there's no new port and no change to discovery ([messages](protocol.md#co-work-sessions)). Connecting:

- When both devices are online, either connects. It tries the address that worked last first, then the other known addresses, starting one every 300 ms; the first handshake to complete wins.
- If both connect at once, the connection started by the lower key is kept.
- After a failure it retries after 1 s, growing to 60 s, and at once when discovery sees the device again.
- A session is dead after 45 seconds of silence; a ping goes every 15 seconds.

## Paths

Every path from the other device is checked. It is rejected when:

- it is absolute, or starts with a drive, `\\` or `\\?\`;
- a part is empty, `.` or `..`, or ends in a dot or a space;
- it contains `< > : " | ? *` or control characters;
- a part is a reserved name (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`), with or without an extension;
- a part looks like a short 8.3 name (`REPORT~1.DOC`), which could point at another file;
- it is inside `.lanshare`;
- it is longer than 400 characters.

Paths use `/` and are compared case-insensitively, keeping their case. Parts that exist must be plain files or folders: junctions and links inside the shared folder are refused. The same rules decide what a Linux computer shares ([Linux](linux.md#working-on-a-folder-together)).

## Storage

| What | Where |
|---|---|
| Key, remembered devices | Shared with chat: `key[-profile].dat`, `devices[-profile].json` |
| Shared folders, file records, versions, read-only marks | `cowork[-profile].db` (SQLite) beside the config |
| Folder ID, incoming files, history | `.lanshare\` inside each shared folder (hidden) |

Uninstalling with "delete settings" removes the key and database; shared folders and their `.lanshare` folders stay.

## Testing

Unit tests cover the path rules, the ignore rules against real Office names, the decision table and matching owner files. `tests/cowork.rs` runs two engines in one process over loopback: contacts only, both directions, resuming, one conflict copy, delete against change, a file held open, editing lists, unreachable addresses, and bad messages refused. By hand, on two PCs with Office: editing on both, Office killed mid-edit, sleep, a cable pulled during a transfer, edits while disconnected, rename and delete in Explorer, restore.

## Limits

Two devices per folder; read-only marks for Office and LibreOffice files only; no sync icons in Explorer or Finder.
