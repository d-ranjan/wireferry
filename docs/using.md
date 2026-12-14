# Using AntarShare

## Finding devices

Start AntarShare on two or more PCs on the same network. Each one appears in the others' lists within a couple of seconds, with a green dot while it's online and a red one once it goes quiet. A device that goes offline stays in the list until AntarShare restarts. Devices you have a conversation with are remembered across restarts, and show as offline until they announce themselves again.

If a device doesn't appear, see [Network and firewall](network.md).

## Sending

Select a device on the left, then:

- type a message and press **Enter** to send it (**Alt+Enter** or **Shift+Enter** starts a new line), or
- drop files or folders anywhere in the window, or use the 📎 (files) and 📁 (folder) buttons next to the message box, or
- copy files or folders in Explorer and press **Ctrl+V** in the chat: they are sent at once. Copied text still pastes into the message box.

Sent messages show 🕓 while sending and ✓✓ once the other PC has them. A message that can't be delivered, for example because the device is offline, is marked **Not delivered** and can be retried.

A transfer shows its progress and the time left while it runs. When it's done, it shows how long it took; point at it to see its average speed. The ✕ in the middle of the progress ring cancels it. A transfer you sent that failed or was cancelled can be sent again from its bubble while the device is online.

### Sending to many

**Send to many** (under the search field, above the device list) sends the same message, files or folders to several devices at once.

1. Tick the devices. Type part of a name in **Search devices** to find one in a long list; **Select all** ticks every device shown that can be sent to now. Devices that are offline, need confirming again, or have another AntarShare version are folded into one line at the end of the list (click it to see them); a search shows them too, greyed out, with the reason.
2. Type a message, add files with **Files…** or **Folder…**, or drop them onto the window while the dialog is open. The ✕ next to a file takes it out again.
3. Press **Send**.

Each device gets its own copy, in its own conversation, as if you had sent it there yourself: it shows its own progress, can be retried or deleted on its own, and a device with **Ask before receiving** on asks as usual. All copies are sent at the same time. Nothing waits for devices that are offline.

## Receiving

Received files go to a folder of their own for each device, inside the download folder (`Downloads\AntarShare\<device name>` unless changed in [Settings](settings.md)). If the device is renamed, new files go to a folder with the new name; files already received stay where they are. The bubble of a finished transfer has **Open** (for a single file) and **Show in folder**, on the sending side too (if the original is still there); the folder button in the chat header opens that device's folder.

With **Ask before receiving** on, an incoming transfer shows as a request with **Accept** and **Decline**, and the taskbar button flashes (or a notification appears, when AntarShare is [in the tray](#the-tray)). Nothing is written until you accept. A request nobody answers is declined after about 2 minutes.

Files are received into a hidden `.antarshare-incoming-…` folder inside the download folder and moved into place only when the transfer completes. A cancelled or declined transfer leaves nothing behind, and no unfinished transfer touches existing files. What a failed transfer received stays in that hidden folder for 7 days, also when AntarShare is closed and started again: **Retry** on the sending PC then sends only the rest, unless the files changed in the meantime; the new attempt takes the failed one's place in the chat on both devices. A transfer interrupted by closing AntarShare on the receiving PC starts over.

## Editing and deleting

Right-click a message or a file in a conversation. Each choice asks first, except removing what is left of something you deleted.

- **Delete for me** deletes it on this PC only: it becomes "This message was deleted", and its text or file name is removed from the conversation's history. The other PC keeps its copy. It works with the other PC offline, and on anything that isn't on its way right now: sent or received, delivered, failed or cancelled. For a file or folder you received, the file stays in the download folder unless you tick **Also delete the file from this PC**.
- **Delete for me** on "This message was deleted" removes it from this PC altogether, for something you sent. What is left of something you received stays; **Clear conversation** removes it.
- **Edit** and **Delete for everyone** are there for a message you sent (once it shows the double tick); **Delete for everyone** also for a file or folder you sent (once it is done). Both PCs must be online. The change happens on both PCs, and the original text is removed from both histories. An edited message shows "edited". A message deleted for everyone becomes "This message was deleted". A file or folder the other PC already received is deleted from its disk for good (not into the Recycle Bin), so something sent by mistake can't be reached. If the file is open there and can't be deleted, nothing changes and you are told. Your own original is not touched.

Both PCs must be online: nothing is kept to deliver the change later, so if the other PC can't be reached, you're told and nothing changes. Only the person who sent something can change it.

## Searching a conversation

Press 🔍 in the chat header (or **Ctrl+F**) to search the open conversation. A panel opens beside it; type a few words and it lists the messages and files that contain all of them, newest first, with the words highlighted. Case doesn't matter, and the words can be in any order or parts of longer words.

- Files are found by the name of the file or folder that was sent. Names of files inside a folder aren't searched.
- Everything kept in the conversation's history is searched, not only what is shown.
- Click a result to scroll the conversation to it; it is highlighted for a moment.
- **Esc** or ✕ closes the search.

## Contacts

The device list has two groups: **Contacts**, the PCs you chose to work with, and everyone else **on the network**. Only contacts can share folders with you, and **Ask for PCs not in contacts** (in [Settings](settings.md)) asks before taking files from anyone else.

To add a PC, open its conversation and press **Add to contacts** (the person icon in the chat header). Both PCs must be online. The other PC shows "… wants to add you to contacts" in the same conversation, with **Accept** and **Decline**; until it answers, yours says "Waiting for … to accept", with **Cancel**. Once it is accepted, each PC is in the other's contacts.

To remove one, press **Remove from contacts** in its conversation. Only your PC changes: the other PC isn't told, and you can add each other again later. Folders you share with it stop syncing (the files stay where they are on both PCs). If the other PC still has you as a contact, adding it again needs no answer.

## Who can see this PC

By default every PC on the network sees yours. In [Settings](settings.md#privacy) → **Privacy**, choose **Only contacts** to be seen by your contacts alone: to everyone else your PC isn't there, and they can't send it messages, files or requests. The device list then says "Only your contacts can see this PC".

- You still see everyone, and can add any of them yourself with **Add to contacts**.
- When someone else needs to add you, press **Let people find me** above the device list. For 10 minutes everyone can see your PC and send you a contact request (you still decide with **Accept** or **Decline**). It ends early with **Stop**, or as soon as a contact is added.
- PCs that aren't contacts can't send to you, even after you sent them something.
- If both PCs only show themselves to contacts and one of them gets a new address, they may not find each other until one of them uses **Let people find me**.

## When a PC's key changes

Everything AntarShare sends is encrypted. The first time two PCs talk, each remembers the other's key; after that, nothing else can pass as that PC. When a device shows up with a different key than before, its conversation says that AntarShare couldn't confirm it is that PC, and nothing can be sent or received until it is confirmed again. This happens when the other PC was reset (for example, Windows reinstalled). If nothing like that happened, someone may be pretending to be that PC. See [Security](security.md).

To confirm it again:

1. Both PCs must be online. Press **Confirm again** in the warning.
2. The other PC shows a 6-digit number. Its person tells it to you, for example over the phone.
3. Type the number on your PC. Both PCs then trust each other's new keys. A contact stays a contact.

The other person can click **Decline** instead. A wrong number can be typed again, three times in all; after that, or after 5 minutes, ask again for a new number.

## Working on a folder together

To keep a folder in sync between two PCs, open the conversation with the other PC and click the folder icon in the chat header. Choose a folder; the other PC gets a request in the same chat and decides where the folder goes. From then on both folders stay the same whenever both PCs are on, and each shared folder shows as a chip under the header. Folders are only shared with [contacts](#contacts); if the PC isn't one yet, the folder icon sends it a contact request first. See [Co-work](cowork.md) for what happens when both of you change a file, when someone has a Word file open, and how to get old versions back.

## The tray

AntarShare keeps running in the notification area (the tray) when you close its window, so it can still receive files and messages. Transfers that are running carry on. Each time you close it, a notification says so.

- Click the AntarShare icon in the tray to open the window again. Its right-click menu has **Open** and **Quit**.
- Only quitting ends the program: **Quit** in the tray menu, or the power button next to ⚙ in the window. The power button always asks first (until AntarShare is started again, the PC can't receive anything), and says so if transfers are still running: quitting stops them. The tray's Quit asks only while transfers run.
- While the window is closed, a new request (files, a contact, a shared folder, confirming a key) or message shows as a notification. Clicking it opens that conversation.
- Only one AntarShare runs at a time. Starting it again opens the one already running.

Windows may put a new tray icon in the overflow area behind the ^ arrow; drag it onto the taskbar to keep it in view.

## Other AntarShare versions

Devices exchange files and messages only when their AntarShare versions speak the same protocol. A device that doesn't is still listed, marked **Has an older AntarShare** or **Has a newer AntarShare**, and you can't send to it until AntarShare is updated on one side. Install the same version everywhere to avoid this.

## When something goes wrong

AntarShare keeps a log of what it does: starting, devices coming online, each transfer's start and end (or why it failed), messages that couldn't be delivered, and firewall changes. It never logs message texts or file contents. Open it from ⚙ Settings → **Open logs** (bottom left, under the version number), or find it in `%APPDATA%\AntarShare\logs\`. It keeps at most about 2 MB, and uninstalling AntarShare deletes it.

If AntarShare itself crashes, the details go into the log and a message says where to find it.

## Conversation history

Conversations are kept between runs, for as long as **Keep history** in [Settings](settings.md) says.

- Opening a conversation shows its latest 50 items; **Show earlier messages** at the top loads 50 more at a time.
- A transfer that was still running when AntarShare closed shows as *Interrupted*; an unsent message as *Not delivered*.
- 🗑 in the chat header clears a conversation, after asking. Transfers still running and messages still being sent are kept.

Received files are never touched by clearing a conversation or by **Keep history**.

History is stored in `%APPDATA%\AntarShare\config\history.db`, one per [profile](testing.md#two-instances-on-one-pc).

## Coming from LANShare

AntarShare was called LANShare until version 0.1.7. Installing AntarShare over it updates it in place: the first start moves your settings, contacts, keys and history from `%APPDATA%\lanshare` to `%APPDATA%\AntarShare`, start at sign-in and the firewall rules move to the new name, and devices still on LANShare keep finding and reaching this one. Files you already received stay in the folder they were saved to (`Downloads\LANShare` unless you changed it); only new installs default to `Downloads\AntarShare`.

On a phone, AntarShare is a new app next to the old one: uninstall LANShare there once AntarShare runs, as both can't receive at the same time.
