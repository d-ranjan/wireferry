# Security

What WireFerry protects, what it doesn't, and how to report a problem. It has not been audited by an independent party.

## Protected

- **Messages and files on the way.** Everything sent between two devices is encrypted, and only those two can read it. There is no server in between. Connections use the [Noise protocol](https://noiseprotocol.org/) (`Noise_XX_25519_ChaChaPoly_BLAKE2s`).
- **Who you talk to, after the first time.** Each device has its own key, and the others remember it. A device that shows a different key is refused until you confirm it with a six-digit number shown on its screen.
- **This device's key.** Windows encrypts it for your user account (DPAPI). Android encrypts it with a key that stays in the Android Keystore. On Linux and Mac it is a file only your user can read.
- **Your files.** A device can only add files to your download folder. Names that would lead elsewhere are refused, and an unfinished transfer never touches the files you have. Only contacts can share a folder with you, and only after you accept it.

## Not protected

- **The very first contact.** The first time two devices talk, each believes the other's name. Someone on your network could pretend to be a device you have never talked to, also when you add it as a contact. Once the real device's key is remembered, nobody can take its place.
- **That you use WireFerry.** Devices announce their name, a random ID that stays the same, their addresses and WireFerry's version to the local network, unencrypted. With **Only contacts** on, these go only to your contacts' addresses, but someone able to watch the network can still read them, and can see which devices talk and roughly how much.
- **What is stored on your device.** Conversations and received files aren't encrypted by WireFerry. Anyone who can use your account can read them, so lock your screen and turn on your system's disk encryption. In **Settings**, you can choose how long conversations are kept, or not to keep them.
- **What you receive.** WireFerry doesn't check files for viruses.
- **What the other person does** with what you sent.

## For more privacy

By default, any device on the network can see yours and send it files. On a network you share with people you don't know, change this in **Settings**:

- **Only contacts:** nobody else sees your device or can send to it.
- **Ask before receiving**, or **Ask for devices not in contacts:** files are saved only after you accept them.

## Checks

Every week, and when the code involved changes, GitHub [checks](.github/workflows/security.yml) the libraries WireFerry uses against the list of known problems, and feeds made-up data to the code that reads what other devices send ([`fuzz/`](fuzz)).

Each release lists the SHA-256 of its files. The Android app is signed; the Windows programs aren't.

## Reporting a problem

Please don't describe a security problem in a public issue. Use [Report a vulnerability](https://github.com/d-ranjan/wireferry/security/advisories/new), which only the developer can read. Fixes go into the newest version.
