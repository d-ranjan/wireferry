# Co-work

Co-work keeps a folder in sync between two PCs. It is implemented in [`src/cowork/`](../src/cowork/) and [`app/src/ui/cowork.rs`](../app/src/ui/cowork.rs) (the window's side, with `ui/panels.slint` and `ui/dialogs.slint`); this page describes how it works and why. The wire messages are in [Protocol](protocol.md#co-work-sessions).

Co-work keeps a folder in sync between your PC and one other device, so two people can work on the same files without sending them back and forth. You can share different folders with different devices; each shared folder is between exactly two PCs and syncs on its own.

Chat and file sending stay as they are. Co-work is a separate engine with its own sessions and database. It reuses the program around it: the window, tray, single instance, profiles, settings, logging, the port and firewall rule, and the encryption.

## Using it

1. In the chat with a device, click **Work on a folder together** (the folder icon in the chat header) and choose a folder.
2. The other PC shows a banner in the same chat: "Ana wants to work on Reports together", with **Accept** and **Decline**. If its window is hidden, a tray notification says so.
3. On **Accept**, the other person is asked where the folder goes: by default `Documents\WireFerry\Reports`, or another folder, for example one that already holds copies of the files (those are then not sent again).
4. The two folders sync, and then stay in sync whenever both PCs are on.

Folders are only shared with [contacts](using.md#contacts). If the PC isn't one yet, step 1 sends it a contact request first; once it is accepted, click the folder icon again. Removing a contact stops every folder shared with it, on both PCs (the files stay).

Everything about a shared folder lives in the chat with that device:

- **Header:** below it, a chip for each shared folder with its state: "Reports · Up to date", "Reports · Syncing 3 files", "Report.docx · Ana is editing". Clicking one opens its panel. Requests, and warnings both people should see, are banners under the chips.
- **Folder panel** (on the right, like search):
  - files needing attention: conflict copies, files waiting to close, deletions waiting for approval;
  - transfers in progress;
  - the file list with each file's state; clicking a file opens it (a folder opens in Explorer);
  - old versions of a file, with **Restore** and **Open**;
  - **Open folder** and **Stop sharing**.
- **Tray notifications** for things that need you: a share request, a conflict copy.

Nothing is added to the chat timeline, and chat history is untouched.

**Stop sharing** ends syncing on both PCs. The files stay where they are on both PCs.

### Rules

- A folder can be shared with one device only, and shared folders can't be inside each other.
- Both PCs must be on and running WireFerry for changes to travel. Changes made while one PC is off are synced when they meet again.
- Only changes that arrive from the other PC are kept as old versions (see History). Your own saves aren't versioned.

## Security

The LAN is not trusted: device names and IP addresses can be faked. Co-work therefore never trusts an address or a name, only a key. It uses WireFerry's existing encryption (`src/secure/`, see [Security](security.md)):

- **The same keys.** This PC's key (`key.dat`) and the remembered device keys (`devices.json`) are shared with chat.
- **Only contacts.** Co-work sessions use the same Noise handshake. A session is accepted only from a contact whose key matches; everything else is closed straight away. Remembering a key on first contact, which is enough for chat, is not enough here: a shared folder keeps exchanging files for as long as it exists, so the people have to have chosen each other. A PC that removed a contact still lets it in until each stopped folder has been told so, and declines its new share requests; a PC refused as "not a contact" counts what it offered as declined.
- **Share requests** are the first messages of a co-work session, so they only come from a contact, and they appear in that device's chat.
- **Every path** from the other PC is checked (see Paths) and must stay inside the shared folder.
- **No firewall changes.** WireFerry's existing firewall rule already allows `wireferry.exe` on any port from the local subnet. Either PC can start the connection, so it works as long as one of them accepts incoming connections.

## Sync

### The "last agreed" record

For every file, each PC remembers the version both PCs last agreed on (its hash). When they compare (on connecting, and on every change), each file falls into one case:

| This PC | Other PC | Result |
|---|---|---|
| Same as the other PC | | Nothing to do (also covers identical files the first time) |
| Unchanged | Changed | Take the other PC's version |
| Changed | Unchanged | The other PC takes this one |
| Changed | Changed, differently | Conflict copy |
| Deleted | Changed | The change wins; the file comes back |
| Deleted | Unchanged | The other PC deletes it too (into history) |

"Changed" means different from the last agreed version; a file the other PC has never agreed on counts as changed. Both PCs reach the same decision on their own, without asking each other. If the two records ever disagree (a crash between saving a file and recording it), the result is a conflict copy, so nothing is lost. There are no deletion records to clean up, so a PC that was off for months can't bring deleted files back.

### Conflicts

When both PCs changed a file differently, the newer save keeps the name. The other version is renamed on its own PC to `Report (Ana's PC 2026-10-07 14.32).docx` (the name of the PC it came from) and then syncs like any new file. On equal times, the PC with the lower key wins. Both versions end up on both PCs. The PC that lost the name shows the copy in its folder panel and in a tray notification.

### Renames and moves

Co-work doesn't track renames. Before downloading a file, the receiving PC checks whether it already has a file with the same contents in the folder and copies it locally instead. So a rename or move costs a local copy, not a transfer. (This also saves the transfer when a folder is accepted into one that already holds copies.)

### Detecting changes

- A watcher thread on the shared folder (`ReadDirectoryChangesW`). Windows only reports changes to a request that is pending, so two overlapped requests are always pending and nothing falls in a gap, even when the PC is busy. Linux uses inotify, a watch per folder ([Linux](linux.md#working-on-a-folder-together)); macOS uses FSEvents, one stream for the whole folder ([Mac](mac.md#working-on-a-folder-together)).
- A file is handled once its size and time haven't changed for 2 seconds and it can be opened for reading. Office saves through temporary files and renames, so only the final file counts.
- Files are hashed with BLAKE3. A file whose size and modified time match the database isn't hashed again.
- A full scan runs at startup and every 10 minutes, in case the watcher missed something.

### Receiving a file

1. The file is written into `.lanshare\incoming\` inside the shared folder (same drive, so the final move is instant).
2. Its hash is checked. On a mismatch it is fetched again.
3. The current file is moved into history, and the new file is moved into place.
4. If the file is open on this PC (Windows: locked by the program; Linux, and LibreOffice anywhere: its lock file is there), the new version waits ("Waiting for Report.docx to close") and is applied once it closes (checked every 5 seconds). If the open file is saved in the meantime, the conflict rule applies.

An interrupted download continues where it stopped, as long as the other PC's file hasn't changed.

### Safety

- Each shared folder holds a hidden `.lanshare` folder with an ID file. If the folder or the ID file is missing (drive unplugged, folder moved or renamed), syncing stops and the header says "Folder not found". A missing folder is never read as "everything was deleted".
- Deletions asked for by the other PC wait until they stop coming in (a moment), so that a big deletion is seen as one. If it would delete more than half the files (and more than 10), nothing is deleted: the chat and the folder panel ask whether to delete them, or to keep them (they then go back to the other PC).
- Nothing is overwritten or deleted without first moving it into history.

### Ignored files

These never sync:

- Office owner files `~$*` and LibreOffice lock files `.~lock.*#` (they are watched for editing, see below);
- Office temporary files: `~WRL*.tmp`, `~WRD*.tmp`, extension-less names of exactly 8 hex characters;
- `*.tmp`, `Thumbs.db`, `desktop.ini`;
- the `.lanshare` folder.

Empty folders sync.

## Files being edited (Word, Excel, PowerPoint)

When someone opens an Office file, Office creates a hidden owner file `~$name` next to it. For long names, Office replaces the first characters, so the owner file is matched to its document by the rest of the name.

- **Detecting editing.** An owner file appearing starts the check. A document counts as open while it can't be opened without letting others write to it; this also catches owner files left behind after Office crashed. The check repeats every 5 seconds while the owner file exists.
- **LibreOffice** keeps `.~lock.<name>#` next to an open document, with the whole name. It doesn't lock the document, so its lock file is taken at its word, on Windows and Linux; so is Office's owner file on Linux, which can't tell either.
- **Telling the other PC.** Each PC sends the list of files it has open when they connect, and every change to it after that.
- **While the other PC edits a file you don't have open:** WireFerry marks your copy read-only, so Office opens it read-only, and the header shows "Report.docx · Ana is editing". WireFerry clears the mark while applying Ana's saves and puts it back afterwards. The mark is removed once Ana closes the file and her last save has arrived.
- **Both open at once:** both people see "Ana is also editing Report.docx. Save your changes as a copy, or close it." If both save anyway, the second save becomes a conflict copy.
- **The other PC goes offline while editing:** the mark stays and the header says "Ana's PC is offline". **Unlock** in the folder panel lets you edit anyway.
- WireFerry only removes read-only marks it set itself (recorded in its database).

Other programs (PDF editors, etc.) may get the same handling later.

## History

Old versions live in `.lanshare\history\` inside the shared folder, under the file's path, named `Report 2026-10-07 14.32.docx`. Each PC keeps its own history; it never syncs.

A version is kept whenever sync replaces or deletes a file (a conflict copy stays in the folder itself). **Restore** copies a version back as the current file; that is an ordinary change, so it syncs to the other PC.

Retention, checked at startup and once a day:

- an old version is kept for 7 days after it was replaced, a deleted file for 30 days;
- at most 10 versions per file (the oldest go first).

## Protocol

Co-work uses WireFerry's existing port and encrypted connections: a co-work session is one more request kind on the transfer port. So there is no new port, no change to discovery, and no firewall change.

**Connecting.**

- When both PCs are online, either one connects.
- It tries the address that worked last time (remembered while WireFerry runs) first, then the other known addresses, starting a new one every 300 ms. The first to complete the handshake is kept.
- If both connect at once, the connection started by the PC with the lower key is kept.
- After a failure it retries with growing waits, from 1 s up to 60 s, and immediately when discovery sees the device again.
- A session is considered dead after 45 seconds of silence; a ping is sent every 15 seconds.

**Wire format.** A co-work session is a request of its own kind on an encrypted connection (see [Protocol](protocol.md)), accepted only from a contact. All numbers are big-endian. After the reply, each message starts with a type byte:

- **JSON control messages:**
  - hello (name, WireFerry version);
  - share request, answer, stop;
  - folder state (sent in pages);
  - a file change;
  - get a file from an offset;
  - file done;
  - applied (both PCs record the last agreed version);
  - editing list and changes;
  - ping.
- **Data:** transfer id, offset and raw bytes (up to about 64 KB per message).

The messages are listed in [Protocol](protocol.md#co-work-sessions).

## Paths

Every path from the other PC is checked. A path is rejected when:

- it is absolute, or starts with a drive, `\\` or `\\?\`;
- a part is empty, `.` or `..`, or ends in a dot or a space;
- it contains `< > : " | ? *` or control characters;
- a part is a reserved name (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`), with or without an extension;
- a part looks like a short 8.3 name (`REPORT~1.DOC`), which could point at a different file;
- it is inside `.lanshare`;
- it is longer than 400 characters.

Paths use `/` and are compared case-insensitively (by their lower-case form), keeping their original case. Parts that already exist must be plain files or folders: junctions and links inside the shared folder are refused.

The same rules decide what a Linux PC shares: a file whose name breaks them stays there, and so does a name that differs only in capitals from one before it; the folder panel lists them as "Not shared" ([Linux](linux.md#working-on-a-folder-together)).

## Storage

| What | Where |
|---|---|
| Key, remembered devices | Shared with chat: `key[-profile].dat`, `devices[-profile].json` |
| Shared folders, file records, versions, read-only marks | `%APPDATA%\WireFerry\config\cowork[-profile].db` (SQLite) |
| Folder ID, incoming files (`incoming\`), history (`history\`) | `.lanshare\` inside each shared folder (hidden) |
| Log | The existing WireFerry log; never file contents or keys |

Uninstalling with "delete settings" removes the key and database. Shared folders and their `.lanshare` folders stay.

## Code

| Where | What |
|---|---|
| `src/cowork/mod.rs` | The `Engine`: shared folders (asking, answering, stopping), links to devices, handling messages |
| `src/cowork/session.rs` | Connections: connecting and reconnecting, the one connection kept, writer and server threads |
| `src/cowork/wire.rs` | Messages and their framing |
| `src/cowork/folder.rs` | One shared folder: its worker thread, scanning, deciding, fetching, applying, conflicts, editing detection, the data for the panel |
| `src/cowork/decide.rs`, `paths.rs`, `ignore.rs` | The decision table, path checks, files that never sync |
| `src/cowork/fsx.rs` | Hashing, times, locks held by other programs, read-only marks, the folder watcher |
| `src/cowork/history.rs`, `db.rs` | Old versions and their retention; the SQLite database |
| `app/src/ui/cowork.rs`; `ui/chat.slint`, `ui/panels.slint`, `ui/dialogs.slint` | The header button and chips, banners, the folder panel, the accept and stop dialogs |

The co-work engine reads the device list (names, addresses) and the device keys from the shared state, and receives its sessions from the listener; it touches nothing else of chat. It runs on threads like the rest of the engine. The window reports what the person did through `Store.act`, as everywhere else.

No new dependencies beyond those encryption added (`snow`, `blake3`). The folder watcher uses `windows-sys` 0.52 (`ReadDirectoryChangesW`, overlapped I/O). Everything must pass the Windows 7 import check.

## Stages

Built in four stages, each ending with its tests passing and clippy clean. All four are done.

1. **Sessions:** share requests, the co-work listener, connecting and reconnecting, between contacts. (Keys, encryption, contacts and confirming keys are built for chat.)
2. **Sync:** watching and scanning, both directions, conflicts, deletions, the safety rules, resuming, waiting for open files, and the header and folder panel. Usable day to day from here.
3. **Files being edited:** detection, read-only marks, offline and Unlock.
4. **History:** versions in the panel, Restore, retention.

## Testing

- **Unit tests:**
  - every path rule;
  - ignore rules against real Office temporary names;
  - the decision table;
  - confirming a key with a number (the right number confirms both sides, a wrong one neither, three tries, someone in the middle without the number);
  - matching owner files to documents, including long names.
- **End-to-end tests** (`tests/cowork.rs`): two co-work engines in one test process on loopback, with temporary folders:
  - sharing between contacts, a third engine that isn't a contact being refused, and removing a contact stopping its folders;
  - both directions;
  - a large file resuming after a dropped connection;
  - exactly one conflict copy;
  - delete against change;
  - a file held open while an update arrives;
  - editing lists, including both at once;
  - unreachable addresses;
  - bad messages from a paired PC (paths outside the folder, oversized messages) being refused.
- **By hand, on two PCs** (including the Windows 7 VM), with Word, Excel and PowerPoint:
  - edit and save;
  - open on both;
  - Office killed mid-edit;
  - sleep;
  - cable unplugged during a transfer;
  - both edit while disconnected;
  - rename and delete in Explorer;
  - restore.

## Not in the first version

- Folders shared by more than two PCs.
- Read-only handling for programs other than Office.
- Explorer icons showing sync state.
- Versions of your own saves.
