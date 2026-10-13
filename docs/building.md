# Building

| Build | Runs on | Command | Output |
|---|---|---|---|
| 64-bit | Windows 10 and 11 | `cargo build --release` | `target\release\lanshare.exe` |
| 64-bit, for sharing | Windows 10 and 11 | `cargo build --profile dist` | `target\dist\lanshare.exe` |
| 32-bit | Windows 7 SP1 and later (32- and 64-bit Windows) | `tools\build-win7.ps1` | `dist\lanshare-win7-x86.exe` |
| Installer, both builds | Windows 7 SP1 and later | `tools\build-installer.ps1` | `dist\LANShare-Setup-<version>.exe`, plus both programs: `dist\lanshare-x64.exe` and `dist\lanshare-win7-x86.exe` |

The `dist` profile gives a slightly smaller and faster program, but takes several minutes; everyday release builds are kept quick to rebuild.

Every build is a single `.exe` with the C runtime built in, so the Visual C++ Redistributable isn't needed. The window is drawn on the CPU and shown through GDI, the oldest Windows drawing API: no graphics driver, DirectX or OpenGL is required.

LANShare builds on Windows only.

## Installer

```powershell
powershell -ExecutionPolicy Bypass -File tools\build-installer.ps1
```

This builds the 64-bit program (`dist` profile) and the Windows 7 program, then packs both into one installer with [Inno Setup 7](https://jrsoftware.org/isinfo.php) (`installer\lanshare.iss`). `ISCC.exe` is found through the `INNO_SETUP` environment variable (its folder), on `PATH`, or in Inno Setup's default folder. The version comes from `Cargo.toml`. Add `-Quick` to build both programs with the regular `release` profile instead of `dist` (several minutes faster); use it for trying an installer out, not for one you share. `tools\build-win7.ps1 -Quick` does the same for the Windows 7 program alone. The 64-bit program then goes to `target\release`, so it fails with "Access is denied" if LANShare is running from there.

The installer:

- installs the 64-bit build on 64-bit Windows 10 and 11, and the 32-bit build everywhere else, into `Program Files\LANShare` for all users (one UAC prompt), with the licence next to it (`LICENSE.txt`);
- adds a Start menu shortcut and, unless unticked, a desktop shortcut;
- adds the [Windows Firewall rules](network.md#windows-firewall), using the ports in the config of the user installing;
- turns on start at sign-in for the user installing (on an upgrade, only if it was on);
- quits a running LANShare before replacing it, and offers to start LANShare at the end.

Uninstalling quits LANShare, removes the program, its shortcuts, its firewall rules, its start-at-sign-in entry and its logs, and asks whether to delete settings and conversation history. Received files are always kept.

LANShare is under the GNU GPL v3 (because Slint is used under it). Whoever you give the installer or a program to may ask for its source code, and may share both under the same licence: hand out the source with it, or keep it ready to give on request.

The installer isn't code-signed, so Windows SmartScreen warns about an unknown publisher the first time it runs on a PC.

The program's icon and application manifest are embedded at build time by `app/build.rs`. The icon comes from the same drawing as the window icon (`src/icon.rs`); the manifest gives Windows' own dialogs (message boxes, file pickers) their current look and declares Windows 7 to 11 as supported. It writes the compiled resource directly, so no resource compiler is needed.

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

Windows 7's text rendering has no font fallback, so LANShare names the fonts Windows ships for each script itself (`add_font_fallbacks` in `app/src/ui/mod.rs`); otherwise Bengali, Hindi and other scripts would show as boxes.

## The window

The window is made with [Slint](https://slint.dev) (`ui/*.slint`, compiled into Rust by `ui/build.rs` as its own package, `lanshare-ui`) and drawn by its software renderer, which redraws only what changed. `vendor\i-slint-renderer-software` is that renderer with one fix: thin borders on rounded shapes (chips, pill buttons) are drawn without beads along the curve (see its `PATCHED.md`). The generated code is most of the program's own code, so that package is optimised for size (`opt-level = "z"`, about 5 MB less), while the engine stays optimised for speed. Being a separate package, it is compiled again only when a `.slint` file changes, which takes about 4 minutes in a release build. Slint is used under the GNU GPL version 3, so LANShare is licensed under it too (see `LICENSE`; Slint's other, royalty-free licence would require showing Slint's logo in the app).

## Building on a PC without internet

LANShare builds fully offline once the downloads it needs are copied over from a PC that has internet.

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

`tools\build-installer.ps1` takes the same `-Nightly`, or set the `LANSHARE_NIGHTLY` environment variable to the folder once. If the offline PC does have rustup, register the copied toolchain instead:

```powershell
rustup toolchain link nightly "$env:USERPROFILE\.rustup\toolchains\nightly-x86_64-pc-windows-msvc"
```

After that, `cargo build --release`, `tools\build-win7.ps1` and `tools\build-installer.ps1` work as usual. The first Windows 7 build takes about 7 minutes, mostly for the standard library.
