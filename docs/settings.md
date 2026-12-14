# Settings

Open ⚙ in the top-left corner. Changes apply when you press **Save**, and take effect immediately unless noted; **Cancel** or ✕ closes Settings without them. Settings are stored in `%APPDATA%\AntarShare\config\`.

## General

| Setting | What it does |
|---|---|
| Device name | How other devices see you. At first, the name of your account (as shown when you sign in), or your user name. |
| Save files to | Download folder (default `Downloads\AntarShare`). Files from each device go in a subfolder named after it. |
| Keep history | How long conversations are kept: No, 1 day, 7 days, 30 days, 90 days, 1 year or Forever (default). Old items are only removed when AntarShare starts, so a change applies from the next start. **No** stores nothing and deletes saved history at the next start. |
| Start when I sign in | On by default. Starts AntarShare at sign-in, hidden in the [tray](using.md#the-tray), through a per-user startup entry (visible in Task Manager → Startup apps; no admin rights needed). It points at the `.exe` that set it: the copy AntarShare first ran from, or the one you turned it on from, so turn it off and on again from the copy you want to keep. |

## Receiving

| Setting | What it does |
|---|---|
| Ask before receiving | Incoming files show as a request with **Accept / Decline**. See [Receiving](using.md#receiving). |
| Ask for PCs not in contacts | Files from a PC that isn't one of your [contacts](using.md#contacts) always show as a request, even with **Ask before receiving** off. Messages are not affected. |
| Play a sound | Plays a short chime when a message or a file arrives, including a file waiting for **Accept / Decline**. On by default. The chime is AntarShare's own, so it sounds the same on every PC whatever the Windows sound scheme. **Test** plays it right away, and says so if this PC can't play sounds. |
| Replace files with the same name | On: existing files are replaced and folders are merged. Off: new files are saved as `name (1)`. |

## Privacy

| Setting | What it does |
|---|---|
| Who can see this PC | **Everyone** (default): every PC on the network sees this one. **Only contacts**: only your [contacts](using.md#contacts) see it and can send it anything; to everyone else it isn't there. See [Who can see this PC](using.md#who-can-see-this-pc), and **Let people find me** above the device list for adding new contacts. |

## Network

| Setting | What it does |
|---|---|
| Discovery port / Transfer port | See [Network and firewall](network.md#ports). |
| Announce every | How often this device announces itself (default 2 s). |
| Show offline after | How long a silent device stays listed as online (default 8 s). It is never less than twice the announce interval. |
| Windows Firewall | Shows whether other PCs can reach AntarShare, with an **Allow** button when they may not. See [Windows Firewall](network.md#windows-firewall). |

## Appearance

System, Light or Dark. **System** follows the Windows light/dark setting.

**Accent colour** colours buttons, highlights, unread counts and the bubbles you sent: Cyan (default), Blue, Indigo, Purple, Pink, Orange, Green or Slate.

Both choices are previewed while Settings is open.

## About

The version, the [protocol](protocol.md) number, whether this is the 32-bit or 64-bit build, this PC's name and device ID, and buttons that open the settings folder and the logs folder.

## In the config file only

`streams` in the config file sets how many connections a large transfer may use (default 4, at most 16). See [Why it's fast](architecture.md#why-its-fast).
