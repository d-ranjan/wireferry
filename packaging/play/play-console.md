# Google Play: what to enter

Drafts for Play Console. Read each answer before you submit it: you declare these to Google, not the app.

## Before the first upload

1. The privacy policy must be online (`website/privacy.html`) **and** reachable inside the app. The app has the link (Settings, About) since 0.2.5.
2. The bundle is `gradlew bundleRelease` (`android\app\build\outputs\bundle\release\app-release.aab`), signed with the release key. Each upload needs a higher `version-code`.
3. In **App signing**, choose your own key instead of a Google-generated one, before the app reaches open testing or production; after that it can't be changed. Google's PEPK tool encrypts the key for the upload. The certificate's SHA-256 must then be `ce50f670…4da1c8`, the same as the APK on GitHub.

## Store listing

| Field | Text or file |
|---|---|
| App name | WireFerry |
| Short description (80) | Send files and messages between phones and computers on your own network |
| App icon | `fastlane/metadata/android/en-US/images/icon.png` |
| Feature graphic | `packaging/play/feature-graphic.png` |
| Phone screenshots | `packaging/play/phone-1.png` to `phone-4.png` |
| Category | Tools |
| Email | Yours. Play shows it to everyone, so you may want a separate address |
| Website | https://wireferry.drhost.in/ |
| Privacy policy | https://wireferry.drhost.in/privacy.html |

Full description:

```text
WireFerry sends files, folders and messages between the phones and computers on your own Wi-Fi or local network. It works like a chat app: every device has its own conversation. There is no account and no server, and it needs no internet.

SENDING
• Files and whole folders of any size, and messages
• From any app: tap Share and choose WireFerry
• A transfer that was cut off continues where it stopped
• Transfers go on while the screen is off

RECEIVING
• Accept or decline each file, also from the notification, or let files arrive on their own
• Files go to Download/WireFerry, in a folder for each device

PRIVATE
• Messages and files are encrypted between the two devices
• With Only contacts on, other devices on the network don't see this phone
• If a device's key changes, you confirm it again before anything is sent
• WireFerry sees only the files you pick or share

WireFerry is also available for Windows, Mac and Linux. The phone and the computer need to be on the same network; the phone's own hotspot works too.
```

Alt text for the screenshots:

1. List of nearby phones and computers with their latest messages
2. Chat with a computer: messages, a PDF, and a video being received
3. Choosing which device to send a shared link to
4. Privacy setting: everyone or only contacts can see the phone

## App content

| Form | Answer |
|---|---|
| Ads | No |
| App access | Everything works without signing in. Note for the reviewer: "WireFerry needs a second device on the same Wi-Fi network. Install it on two phones, or get the Windows, Mac or Linux version from https://wireferry.drhost.in/." |
| Target audience | 13 and over (not made for children) |
| Content rating | Category: communication. Users can exchange messages and files with each other: yes. No shared location, no purchases, no violence, sex, drugs or gambling |
| News, health, finance, government | No |
| Advertising ID | No |

### Data safety

- **Does the app collect or share user data?** Draft answer: **No**.
- Why: Google doesn't count data that only the sender and the receiver can read. Messages and files are encrypted between the two devices, and nothing goes to the developer or a server.
- **One point to decide yourself.** For discovery, the phone announces its name, a random ID and its network addresses to the local network, unencrypted. Google defines "collect" as sending data off the device, and its page doesn't mention local networks. Read strictly, that could mean declaring **Device or other IDs** (collected, needed for the app to work, purpose: app functionality). If you want to be sure, ask Play Console support and keep the answer.
- The form asks for the privacy policy even when the answer is No.

### Foreground service: connected device

- **Use case:** Continuous data transfer to an external device (over the network).
- **What it does:** "WireFerry transfers files directly between this phone and the user's other devices on the same local network. The service starts when the user opens the app, and a notification with a Quit button is shown while it runs. It keeps the phone reachable for the user's devices, and keeps a transfer running when the user switches to another app, turns the screen off or closes the app. After the app is closed it stops as soon as no transfer is running."
- **If it is delayed:** "The user picks a file and a device and expects sending to start at once. Until the service runs, the other device can't see or reach the phone."
- **If it is interrupted:** "A running transfer stops partway, and the other device loses its connection. The user has to come back and send again."
- **Video:** `packaging/play/foreground-service.mp4` (35 seconds). It shows adding a device, sending it a message and a large video, switching to another app, and coming back to the transfer still running. Google asks for a link: upload it to YouTube as unlisted.

## Closed test

A personal account needs at least 12 testers who stay opted in for 14 days in a row before you can apply for production. Invite 15 to 18. Each needs a Google account, a phone with Android 12 or newer, and a second device to send to. Ask them to use it and to tell you what they think: the application asks about their feedback.
