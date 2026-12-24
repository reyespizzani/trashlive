# Trashlive

Desktop video compressor for macOS and Windows. Drop a heavy video, let the
strawberry squash it, and choose: **Replace** (the original goes to the trash) or
**Save copy**.

## Download and install

The installers are in **[Releases](https://github.com/reyespizzani/trashlive/releases)**.
There is nothing else to install: FFmpeg is included.

| System | File |
| --- | --- |
| Windows 10 and 11 (x64) | `Trashlive_…_x64-setup.exe` |
| macOS 12 or later (Apple Silicon) | `Trashlive_…_aarch64.dmg` |

There is also an `.msi` for Windows, meant for managed installs. There is no version
for Intel Macs yet.

### Your system will warn you the first time

The installers are not signed with a commercial certificate yet, so Windows and macOS
can't verify who published them. Only download them from the link above.

- **Windows:** if SmartScreen appears, click *More info → Run anyway*.
- **macOS 14 or earlier:** drag Trashlive to Applications, right-click it and choose
  *Open*.
- **macOS 15 or later:** right-clicking is no longer enough. Try to open it once, then
  go to *System Settings → Privacy & Security → Open Anyway*.

You only need to do this once per version.

### Windows still shows an old icon

Windows caches icons. The installer asks it to refresh them, but if an old one remains,
unpin Trashlive from the taskbar, pin it again and restart Windows.

---

Built with Tauri v2 (Rust), framework-free TypeScript and FFmpeg. The design and the
reasoning behind it are in [SPECS.md](SPECS.md).

## Development requirements

- [Node.js](https://nodejs.org) 22 or later
- [Rust](https://rustup.rs) stable
- `ffmpeg` and `ffprobe` in the PATH (only for development; the installers include them)
- macOS: Xcode Command Line Tools (`xcode-select --install`)
- Windows: Microsoft C++ Build Tools and WebView2 (included with Windows 11)

To install FFmpeg on macOS:

```bash
brew install ffmpeg
```

And on Windows:

```bash
winget install Gyan.FFmpeg
```

## Development

```bash
npm install
```

```bash
npm run tauri dev
```

To open the app directly with a video, as if you had dropped it on the `.exe`:

```bash
npm run tauri dev -- -- -- /path/to/video.mov
```

Dropping a video **on the Dock icon** only works with the packaged app, because macOS
reads the supported file types from the `Info.plist` inside the `.app`:

```bash
npm run tauri build -- --debug --bundles app
```

The result is in `src-tauri/target/debug/bundle/macos/Trashlive.app`.

## Tests

```bash
cargo test --manifest-path src-tauri/Cargo.toml
```

They generate their own videos with FFmpeg and do not use the real trash.

## Building the installers locally

First, download the FFmpeg that goes inside (version and SHA-256 are pinned in the
script):

```bash
npm run ffmpeg:fetch
```

```bash
npm run release:build
```

Each system builds its own: `.dmg` on macOS, `.exe` and `.msi` on Windows.

## Publishing a version

1. Bump the version number in `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` and
   `package.json`, and commit.
2. Create and push a tag with that same number, for example `v0.1.3`.
3. GitHub Actions runs the tests, builds on macOS and Windows, and leaves the
   installers in a **draft** release.
4. Try them and click *Publish release*.

To build without creating a release: *Actions → Release → Run workflow*. The installers
are kept as artifacts of that run.

## Structure

| Path | Contents |
| --- | --- |
| `index.html`, `src/` | Interface: SVG scene, styles and states |
| `src-tauri/src/lib.rs` | Window, commands, incoming files and cleanup |
| `src-tauri/src/ffmpeg.rs` | Inspection, encoder choice, compression and progress |
| `src-tauri/src/files.rs` | Temporary files, trash, replace and copy |
| `src-tauri/tests/flow.rs` | Integration tests with FFmpeg |
| `src-tauri/tauri.release.conf.json` | What only applies to installers: FFmpeg, licenses and signing |
| `src-tauri/windows/hooks.nsh` | Windows installer step that refreshes the icon |
| `website/` | Landing page: plain HTML, CSS and JavaScript, with no build step |
| `scripts/fetch-ffmpeg.mjs` | Downloads the FFmpeg bundled with the app |
| `scripts/check-exe-icon.mjs` | Checks that the Windows executable has the current icon |
| `.github/workflows/release.yml` | Build and publishing |
| `app-icon.svg`, `app-icon-small.svg` | Source icons, for large and small sizes (`npm run icons` regenerates the rest) |

## Third-party licenses

The installers include `ffmpeg` and `ffprobe`, distributed under the GPL v3. Details and
source code links are in [src-tauri/licenses/FFMPEG.txt](src-tauri/licenses/FFMPEG.txt).

The typeface is [Jost](https://github.com/indestructible-type/Jost), under the
[SIL OFL 1.1](src-tauri/licenses/JOST-OFL.txt) license.
