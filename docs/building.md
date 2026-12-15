# Building

| Build | Runs on | Command | Output |
|---|---|---|---|
| 64-bit | Windows 10 and 11 | `cargo build --release` | `target\release\wireferry.exe` |
| 64-bit, for sharing | Windows 10 and 11 | `cargo build --profile dist` | `target\dist\wireferry.exe` |
| 32-bit | Windows 7 and later (32- and 64-bit Windows) | `tools\build-win7.ps1` | `dist\wireferry-win7-x86.exe` |
| Installer, both builds | Windows 7 and later | `tools\build-installer.ps1` | `dist\WireFerry-Setup-<version>.exe`, plus both programs: `dist\wireferry-x64.exe` and `dist\wireferry-win7-x86.exe` |

The `dist` profile gives a slightly smaller and faster program, but takes several minutes; everyday release builds are kept quick to rebuild.

Every build is a single `.exe` with the C runtime built in, so the Visual C++ Redistributable isn't needed. The window is drawn on the CPU and shown through GDI, the oldest Windows drawing API: no graphics driver, DirectX or OpenGL is required.

This page builds the Windows app and the Android app on a Windows PC. The Linux packages and the Mac disk image are built by GitHub Actions ([Linux](linux.md#packages), [Mac](mac.md#building)).

## Installer

```powershell
powershell -ExecutionPolicy Bypass -File tools\build-installer.ps1
```

This builds the 64-bit program (`dist` profile) and the Windows 7 program, then packs both into one installer with [Inno Setup 7](https://jrsoftware.org/isinfo.php) (`installer\wireferry.iss`). `ISCC.exe` is found through the `INNO_SETUP` environment variable (its folder), on `PATH`, or in Inno Setup's default folder. The version comes from `Cargo.toml`. Add `-Quick` to build both programs with the regular `release` profile instead of `dist` (several minutes faster); use it for trying an installer out, not for one you share. `tools\build-win7.ps1 -Quick` does the same for the Windows 7 program alone. The 64-bit program then goes to `target\release`, so it fails with "Access is denied" if WireFerry is running from there.

The installer:

- installs the 64-bit build on 64-bit Windows 10 and 11, and the 32-bit build everywhere else, into `Program Files\WireFerry` for all users (one UAC prompt), with the licence next to it (`LICENSE.txt`);
- adds a Start menu shortcut and, unless unticked, a desktop shortcut;
- adds the [Windows Firewall rules](network.md#windows-firewall), using the ports in the config of the user installing;
- turns on start at sign-in for the user installing (on an upgrade, only if it was on);
- quits a running WireFerry before replacing it, and offers to start WireFerry at the end.

Uninstalling quits WireFerry, removes the program, its shortcuts, its firewall rules, its start-at-sign-in entry and its logs, and asks whether to delete settings and conversation history. Received files are always kept.

WireFerry is under the GNU GPL v3 (because Slint is used under it). Whoever you give the installer or a program to may ask for its source code, and may share both under the same licence: hand out the source with it, or keep it ready to give on request.

The installer isn't code-signed, so Windows SmartScreen warns about an unknown publisher the first time it runs on a PC.

### Another name

The Windows app can be built under another name, for a separate edition:

```powershell
powershell -ExecutionPolicy Bypass -File tools\build-installer.ps1 -Name <Name>
```

This makes `dist\<Name>-Setup-<version>.exe` (and `dist\<name>-x64.exe`, `dist\<name>-win7-x86.exe`). The script builds with the `WIREFERRY_NAME` environment variable set, which the engine reads into `wireferry::NAME` when it is compiled, and passes the name to Inno Setup as `AppName`. A plain `cargo build` with `WIREFERRY_NAME` set does the same for the program alone.

What people read uses that name: the window title, the tray icon's tip and its notifications, the window's texts (from `Store.app-name`), messages and errors, the Start menu and desktop shortcuts, the installer and the entry under Installed apps. On a new install, received files go to `Downloads\<Name>` and accepted shared folders to `Documents\<Name>`.

Everything else stays as in the regular build, so the two are one app and replace each other: the program file, the installer's `AppId`, the data folder in `%APPDATA%`, the firewall rules, the start-at-sign-in entry, the single-instance lock and tray class, and everything on the network. Use `wireferry::NAME` (in the window, `Store.app-name`) for any new text that names the app.

### The website

`website\` is the site for wireferry.drhost.in: plain HTML and CSS with no build step: `index.html`, the `guides\` pages (one per feature, sharing the home page's top bar and footer), `style.css`, `menu.js` (the menu button on narrow screens) and `logo.svg`, the icon redrawn from the Android launcher icon. Its download buttons link to the files of the GitHub release for that version, so the site itself is just these files.

The site is hosted on Hostinger and deployed with Git. Hostinger copies a whole branch into the site's folder, so the `site` branch holds only the website's files at its top level: the **Website branch** GitHub Action (`.github/workflows/site.yml`) rebuilds it from `website\` whenever a push to `master` changes `website\` (or when run by hand from the Actions tab). Hostinger has browsers cache `style.css`, `menu.js` and `logo.svg` for a week, so the Action also adds the version to their links in every page (`style.css?v=<commit>`, `../style.css?v=<commit>` in `guides\`); keep those links in `website\` plain (`href="style.css"`, `src="../logo.svg"`) for it to find them. Never commit to `site` directly; the Action overwrites it. In hPanel, the wireferry.drhost.in website's **Advanced → Git** deploys `https://github.com/d-ranjan/wireferry.git`, branch `site`, into `public_html`, and its **Auto deployment** webhook (added under the repository's **Settings → Webhooks** on GitHub) makes every push deploy it. So changing the website is: edit `website\`, commit, push.

A shared link shows the page's picture from `website\share\` (1200×630 PNGs: one for the home page, the Guides page and each guide; WhatsApp, X, Facebook and Slack don't show SVG). `website\icon-180.png` is the icon a phone puts on its home screen. Both are drawn with Chrome by `python -I tools\share-cards.py`; run it again after changing a card's text (in the script), the logo or `docs\images\window-dark.png`, and add a card there for a new guide. Each page names its picture in its `og:image` tag. For search engines, `robots.txt` points to `sitemap.xml`, which lists every page: add a new page there too. Each page also has a canonical link (its own address) and a small block of structured data: what the app is on the home page, the trail Guides › page on the guides.


### Releasing

1. Raise the version in `Cargo.toml` (`[workspace.package]`); the Android version number follows from it (see [Signing](#signing)).
2. Build `dist\WireFerry-Setup-<version>.exe` with `tools\build-installer.ps1` and `dist\WireFerry-<version>.apk` with `.\gradlew releaseApk`, from the commit you push.
3. Create the GitHub release `v<version>` on that commit with both files attached (`gh release create v<version> dist\WireFerry-Setup-<version>.exe dist\WireFerry-<version>.apk`), with notes and the files' SHA-256 checksums. Publishing it starts the Linux and Mac workflows, which attach the `.deb`, `.rpm`, `PKGBUILD` and `.dmg` themselves.
4. In `website\index.html`, change the version in every download link (search for the old version), in the version line under the buttons and in the structured data at the top (`softwareVersion`, `downloadUrl`), then commit and push: the site updates itself.

The program's icon and application manifest are embedded at build time by `app/build.rs`. The icon comes from the same drawing as the window icon (`src/icon.rs`); the manifest gives Windows' own dialogs (message boxes, file pickers) their current look and declares Windows 7 to 11 as supported. It writes the compiled resource directly, so no resource compiler is needed.

## Android

The engine, the bridge and the phone app ([Android app](android.md)). One-time setup:

1. Install [Android Studio](https://developer.android.com/studio) and let its first-start wizard (Standard) install the SDK into `%LOCALAPPDATA%\Android\Sdk`. It brings its own Java.
2. In **SDK Manager → SDK Tools**, tick **NDK (Side by side)** and **Android SDK Command-line Tools (latest)**, and apply.
3. Tell the tools where the SDK is (open a new PowerShell window afterwards):

   ```powershell
   setx ANDROID_HOME "$env:LOCALAPPDATA\Android\Sdk"
   ```

4. Add Rust's Android target and `cargo-ndk`:

   ```powershell
   rustup target add aarch64-linux-android x86_64-linux-android
   cargo install cargo-ndk
   ```

Then check the engine:

```powershell
cargo ndk -t arm64-v8a check -p wireferry
```

Build the bridge for phones and generate its Kotlin bindings:

```powershell
$env:CARGO_PROFILE_RELEASE_STRIP = "debuginfo"
cargo ndk -t arm64-v8a build --release -p wireferry-android
cargo build -p uniffi-bindgen
target\debug\uniffi-bindgen.exe generate --library target\aarch64-linux-android\release\libwireferry_android.so --language kotlin --out-dir <folder>
```

The generator reads the bindings' description from the library's symbols, which the release profile strips (`strip = true`): `CARGO_PROFILE_RELEASE_STRIP=debuginfo` keeps them for this build, and the APK's packaging strips the library afterwards. Run the generator's `.exe` rather than `cargo run -p uniffi-bindgen`: it runs `cargo metadata`, which waits for the lock `cargo run` holds. It writes `uniffi/wireferry_android/wireferry_android.kt`; it tries to format it with `ktlint` and only warns when that isn't installed.

`cargo-ndk` takes the newest NDK under `ANDROID_HOME\ndk`, or the one `ANDROID_NDK_HOME` names. Run the check after changing the engine's platform code or its dependencies: Windows-only code belongs behind `#[cfg(windows)]`, Android-only code behind `#[cfg(target_os = "android")]`.

### The app

Open the `android` folder in Android Studio and press **Run** with a phone plugged in (USB debugging on) or an emulator started. Gradle builds the Rust library and its Kotlin bindings itself (the commands above), so `cargo` must be on the `PATH` Android Studio was started with. Builds contain the library for phones (`arm64-v8a`) only. For the emulator, add `emulator=true` to `gradle.properties` in your Gradle folder (`%USERPROFILE%` then `.gradle`), which Android Studio's Run also reads, or pass `-Pemulator` (`.\gradlew assembleDebug -Pemulator`): debug builds then also contain the `x86_64` library, which doubles the Rust build time.

From a terminal, Gradle needs Java, which comes with Android Studio:

```powershell
$env:JAVA_HOME = "$env:ProgramFiles\Android\Android Studio\jbr"
cd android
.\gradlew assembleDebug
```

The APK is `android\app\build\outputs\apk\debug\app-debug.apk`. The first build downloads Gradle and the app's libraries into `%USERPROFILE%\.gradle`.

### Signing

A release is signed with WireFerry's release key. Android installs an update only over an app signed with the same key, so every release must use this one key: keep copies of it (and its password) on a USB drive and on the offline PC. A lost key means each phone has to uninstall WireFerry and install it again, and gets a new device key.

The key was made once with `keytool` (it comes with Android Studio, in `jbr\bin`):

```powershell
keytool -genkeypair -v -keystore "$env:USERPROFILE\keys\wireferry-release.jks" -alias wireferry -keyalg RSA -keysize 4096 -validity 36500 -dname "CN=WireFerry, O=drhost.in, C=IN"
```

The build finds it through four lines in `gradle.properties` in your Gradle folder (`%USERPROFILE%` then `.gradle`), never in the repository. Write the path with forward slashes; for a key made by `keytool` as above, both passwords are the one you chose:

```properties
wireferry.keystore=<your user folder>/keys/wireferry-release.jks
wireferry.keystorePassword=<password>
wireferry.keyAlias=wireferry
wireferry.keyPassword=<password>
```

Without them, a release build stops and says which are missing; it never builds an unsigned release.

```powershell
cd android
.\gradlew releaseApk
```

builds the signed, optimised release and copies it as `WireFerry-<version>.apk` into `dist\`, ready to attach to the GitHub release ([Releasing](#releasing)). It has the library for 64-bit phones only.

Android's version number (`versionCode`), which must grow with each release, comes from the version in `Cargo.toml`: major × 100 + minor × 10 + patch, so 0.1.7 is 17 and 1.0.0 is 100. Minor and patch therefore stay at 9 or below; the build refuses a version that breaks this.

A release can't be installed over a debug build (they have different keys): uninstall the debug app first.

## The Windows 7 build

The Windows 7 build uses Rust's `i686-win7-windows-msvc` target, because Rust's regular Windows targets require Windows 10. This target needs the nightly toolchain and builds the standard library from source. One-time setup:

```powershell
rustup toolchain install nightly --profile minimal --component rust-src
```

You also need the **MSVC x86** libraries from Visual Studio Build Tools. Then:

```powershell
powershell -ExecutionPolicy Bypass -File tools\build-win7.ps1
```

The script also runs `tools\check-win7-imports.ps1`. It lists every Windows function the `.exe` uses and fails if any of them doesn't exist on Windows 7, since such a program would refuse to start there.

Dependencies are chosen with this in mind:

- `rfd` stays at 0.16, because newer versions import from `combase.dll`, which Windows 7 lacks.
- `vendor\winit` is winit 0.30.13 with one fix that makes drag-and-drop work in the 32-bit build. See [`vendor/winit/PATCHED.md`](../vendor/winit/PATCHED.md).
- `vendor\i-slint-backend-winit` is Slint's winit backend (1.18.1) without `SystemParametersInfoForDpi` (Windows 10 1607), and with the whole window presented on every redraw: without desktop composition (Windows 7's Basic theme, Remote Desktop), areas uncovered by other windows would otherwise keep stale pixels. Drawing stays partial.
- `vendor\windows-core` and `vendor\windows-result` import from `ole32.dll` instead of `combase.dll`, and leave out `RoOriginateErrorW`. Slint's font lookup uses them. The `windows` crate, used by Slint's screen reader support, still names `combase.dll` for two of those functions; `.cargo/config.toml` puts `ole32.lib` first on the linker command line for the Windows 7 target, so they come from `ole32.dll`.

Each folder's `PATCHED.md` says exactly what changed.

Windows 7's text rendering has no font fallback, so WireFerry names the fonts Windows ships for each script itself (`add_font_fallbacks` in `app/src/ui/mod.rs`); otherwise Bengali, Hindi and other scripts would show as boxes.

## The window

The window is made with [Slint](https://slint.dev) (`ui/*.slint`, compiled into Rust by `ui/build.rs` as its own package, `wireferry-ui`) and drawn by its software renderer, which redraws only what changed. `vendor\i-slint-renderer-software` is that renderer with one fix: thin borders on rounded shapes (chips, pill buttons) are drawn without beads along the curve (see its `PATCHED.md`). The generated code is most of the program's own code, so that package is optimised for size (`opt-level = "z"`, about 5 MB less), while the engine stays optimised for speed. Being a separate package, it is compiled again only when a `.slint` file changes, which takes about 4 minutes in a release build. Slint is used under the GNU GPL version 3, so WireFerry is licensed under it too (see `LICENSE`; Slint's other, royalty-free licence would require showing Slint's logo in the app).

## Building on a PC without internet

WireFerry builds fully offline once the downloads it needs are copied over from a PC that has internet.

The offline PC needs Rust (with rustup, or from the standalone installer) and Visual Studio Build Tools with the C++ workload, including **MSVC … x64/x86 build tools**. That component provides the 32-bit libraries, the C compiler that builds the bundled SQLite, and `dumpbin` for the import check. Tell Cargo it is offline in `%USERPROFILE%\.cargo\config.toml`:

```toml
[net]
offline = true
```

On the PC with internet, in the project folder:

1. Download every dependency:

   ```powershell
   cargo fetch
   ```

2. If you also want the Windows 7 build there, run it once here as well:

   ```powershell
   powershell -ExecutionPolicy Bypass -File tools\build-win7.ps1
   ```

   It rebuilds Rust's standard library, which needs crates of its own; `cargo fetch` doesn't download those. Their versions depend on the nightly toolchain, so repeat this step whenever you update nightly.

Then copy to the offline PC:

| From | To | Needed for |
|---|---|---|
| the project folder, including `Cargo.lock` and `vendor\` | anywhere | everything (the patched crates are only in `vendor\`, not in the registry) |
| `%USERPROFILE%\.cargo\registry` | the same place | everything |
| `%USERPROFILE%\.rustup\toolchains\nightly-x86_64-pc-windows-msvc` | the same place | the Windows 7 build |
| Inno Setup 7's installer | install it there | the installer |

The copied nightly toolchain works without rustup. `tools\build-win7.ps1` uses it straight from `%USERPROFILE%\.rustup\toolchains\nightly-x86_64-pc-windows-msvc`; when it is somewhere else, pass its folder:

```powershell
powershell -ExecutionPolicy Bypass -File tools\build-win7.ps1 -Nightly D:\rust\nightly-x86_64-pc-windows-msvc
```

`tools\build-installer.ps1` takes the same `-Nightly`, or set the `WIREFERRY_NIGHTLY` environment variable to the folder once. If the offline PC does have rustup, register the copied toolchain instead:

```powershell
rustup toolchain link nightly "$env:USERPROFILE\.rustup\toolchains\nightly-x86_64-pc-windows-msvc"
```

After that, `cargo build --release`, `tools\build-win7.ps1` and `tools\build-installer.ps1` work as usual. The first Windows 7 build takes about 7 minutes, mostly for the standard library.

### Android without internet

Set up [Android](#android) on the PC with internet first, and check that `cargo ndk -t arm64-v8a check -p wireferry` works there. `cargo fetch` (above) also downloads the crates only Android uses. Then copy, in addition to the table above:

| From | To | Needed for |
|---|---|---|
| Android Studio's installer | install it there | the IDE and its Java (the app's Gradle build) |
| `%LOCALAPPDATA%\Android\Sdk` | the same place | the NDK, SDK and accepted licences |
| `%USERPROFILE%\.rustup\toolchains\stable-x86_64-pc-windows-msvc` | the same place | Rust with its Android target |
| `%USERPROFILE%\.cargo\bin\cargo-ndk*.exe` (four files) | the same place | `cargo ndk` |
| `%USERPROFILE%\.gradle` | the same place | Gradle itself and the app's libraries |

Rust's Android target only works with the exact Rust version it was downloaded for, which is why the whole stable toolchain is copied. If the offline PC already has that same version (`rustc --version`), copying its `lib\rustlib\aarch64-linux-android` folder into the offline toolchain is enough. Without rustup on the offline PC, register the copied toolchain with `rustup toolchain link`, as for nightly above.

On the offline PC:

1. Install Android Studio. On first start, choose **Do not import settings**, and cancel the wizard when it can't reach the internet to download the SDK.
2. Open **More Actions → SDK Manager** and set **Android SDK Location** to the copied `%LOCALAPPDATA%\Android\Sdk`. The NDK appears there as installed; nothing is downloaded.
3. Run `setx ANDROID_HOME "$env:LOCALAPPDATA\Android\Sdk"`, open a new PowerShell window, and run the check.

Copy `%USERPROFILE%\.gradle` after the app has been built at least once on the PC with internet (both a debug and a release build, if you want both offline), so everything it downloads is in it. On the offline PC, switch Gradle to offline mode (in Android Studio: the **Gradle** tool window → **Toggle Offline Mode**; from a terminal: `.\gradlew --offline assembleDebug`).
