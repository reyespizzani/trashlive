# Specification

## Product

One single task: make a video smaller without having to know anything about video. There
are no settings, no queue and no library. One video at a time and two possible outcomes.

## User flow

1. **Idle.** A strawberry stands on the press: it breathes, blinks and waves when the
   pointer comes close. While a file is dragged over the window it sways with its arms up.
2. **Working.** The strawberry jumps on the press and squashes the folded film
   underneath, which gets thinner as the work advances. The percentage is shown on the
   base. There are two quiet actions: `Show details` and `Cancel`.
3. **Done.** The strawberry lands in a victory pose and the saving is shown, with two
   buttons: **Replace** and **Save copy**. After choosing, a short message and back to
   idle.

Errors appear as text under the title, either in idle or next to the buttons if saving
fails, so the user can retry.

### How the video arrives

| Path | Mechanism |
| --- | --- |
| Dropped on the window | The webview's `onDragDropEvent` |
| Dropped on the `.exe` (Windows) | Command line argument |
| Dropped on the Dock or "Open With" (macOS) | `RunEvent::Opened` |

The last two can arrive before the interface has loaded. That is why the backend stores
the path and the frontend collects it with `take_pending_file`, on startup and on every
`file-opened` event.

File associations are only declared in `tauri.macos.conf.json`, with rank `Alternate`:
the Dock needs them and they do not change the default player. They are not declared on
Windows because the installer would take over those extensions.

If several files are dropped, the first one is used. While a video is being compressed or
waiting for a decision, no other is accepted.

## Architecture

```
Frontend (index.html + src/)          Backend (src-tauri/src/)
  states idle/working/done/saved        lib.rs     commands, current job, shutdown
        |  invoke                       ffmpeg.rs  ffprobe, encoder, ffmpeg
        +------------------------->     files.rs   temporary files, trash, moves
        <-------------------------+
           compression-progress
```

### Commands

| Command | What it does |
| --- | --- |
| `compress_video(input_path)` | Compresses to a temporary file and returns paths and sizes |
| `replace_original(original_path, temp_path)` | Original to the trash, compressed video in its place |
| `save_copy(original_path, temp_path)` | Saves `name_trashlive.mp4` next to the original |
| `cancel_compression()` | Stops FFmpeg or drops the result, and deletes the temporary file |
| `take_pending_file()` | Hands over the video received as an argument or through the Dock |

`compression-progress` event: `progress` (0 to 1), `original_size`,
`estimated_or_final_size` (null until there is data) and `eta_seconds`. `progress` never
goes back and is measured in frames, because the time FFmpeg reports may be the audio's.
If there is a second attempt, it takes up the remaining stretch.

Errors: `{ code, message }`, where `code` is `failed`, `cancelled`, `already_light`
(already compressed by Trashlive) or `no_gain` (it does not save enough).

## Compression

### Encoder

| System | Order |
| --- | --- |
| macOS | `h264_videotoolbox`, `libx264` |
| Windows | `h264_nvenc`, `h264_qsv`, `libx264` |

FFmpeg listing an encoder does not mean the computer has that hardware, so a few test
frames are encoded the first time.

Hardware is faster, but at the same quality its files are up to twice the size. That is
why it is only used for clearly heavy videos: over 9 Mb/s at 1080p30, growing with
`(pixels × fps)^0.75`. Everything else goes straight to `libx264`, which is also the
second chance if the hardware fails or does not save enough.

On Windows FFmpeg runs at below-normal priority, so the interface stays smooth while
`libx264` uses every core.

### Quality

- Constant quality, with no bitrate target or ceiling: `libx264` with CRF 23 and similar
  values on hardware (`-q:v 65` on VideoToolbox, `-cq 24` on NVENC and
  `-global_quality 24` on QSV).
- Resolution and frame rate do not change. "Replace" must not reduce the resolution
  without warning.
- **Input:** only a video already compressed by Trashlive is rejected without trying. It
  is recognized because its video track is named `Trashlive`, so it does not degrade
  with every pass.
- **Output:** depends on the actual saving.

  | Saving | What happens |
  | --- | --- |
  | 10% or more | Both buttons are offered |
  | Between 2% and 10% | Same, with a note: the video was already well optimized |
  | Less than 2% | The result is dropped, the original stays intact and the reason is shown |

- **Early stop:** it only gives up with at least half of the video processed and a
  projected size of 115% of the original or more. Any earlier, a heavy intro would cause
  false positives.
- Hardware has to reach 10%. If halfway through it is not on track, it switches to
  `libx264`, which can save more on the same video.

### What is kept

Every audio track (light AAC is copied, the rest is converted to 160 kb/s AAC), text
subtitles, metadata and rotation. The MP4 has `+faststart`.

### Verification

The result is inspected before the buttons are offered. If it is shorter than the
original, it is dropped and the user is told.

## File safety

- **Replacing order:** the compressed video is moved to the destination folder first, then
  the original goes to the trash, and finally it is renamed. A full disk or missing
  permissions fail with the original intact.
- **Nothing is overwritten:** destinations are reserved with exclusive creation. If the
  name is taken, `_2`, `_3`… are tried.
- **Modified original:** if it changed since the compression started, it is not replaced.
- **Paths:** the backend only accepts those of the current job.
- **Quitting:** FFmpeg is stopped and the temporary file deleted. If a replacement is in
  progress, quitting waits. Files orphaned by a forced quit are deleted after 24 hours.

### Extension when replacing

The result is always MP4. MP4, M4V and MOV keep the exact name and extension. The rest
(MKV, AVI, WebM…) keep the name and change to `.mp4`, because an MP4 with an `.avi`
extension may not open.

### Trash on macOS

By default the `trash` crate drives the Finder through AppleScript, which requires the
automation permission. Its `NsFileManager` mode is used instead: the same trash without
that permission, although the Finder may not offer "Put Back".

## UX decisions

- No technical settings. The numbers are behind `Show details`, and the encoder is not
  among them: it means nothing to the user.
- No progress bar: progress is the film being flattened and a small percentage on the
  base.
- Exactly two buttons at the end. `Esc` drops the result without touching the original;
  closing the window does the same.
- The animation always runs, even with the system's reduced motion setting on. It is how
  the app shows it is working, and many Windows computers have "Animation effects" turned
  off, which left the strawberry frozen.
- Art Deco ski poster style: flat colors and faceted shapes, no gradients. Depth comes
  from combining light and dark facets. A single palette on every system.
- Everything is SVG and CSS, with no images or filters. Strawberry, platform and film
  share animation curves while they touch, so they never come apart or overlap.
- The typeface (Jost) is bundled so text measures the same on Windows and macOS.
- The icon has two drawings: with a face for large sizes and simplified for 50 px and
  below, where details would be noise.
- macOS always shows a menu bar, so there is a single minimal menu. Windows has none.

## Distribution

- **FFmpeg as a sidecar.** The installers place `ffmpeg` and `ffprobe` next to the
  executable. The app looks there first and then in the PATH, so for development it is
  enough to have FFmpeg installed.
- **Separate configuration.** `externalBin` lives in `tauri.release.conf.json` and not in
  `tauri.conf.json`, because Tauri does not compile if the binaries are missing:
  `tauri dev` and `cargo test` would require downloading them.
- **Pinned binaries.** `scripts/fetch-ffmpeg.mjs` pins version and SHA-256, and fails on
  any mismatch. They are not committed.
- **CI.** A `v*` tag tests and builds on macOS and Windows, and leaves a draft release. It
  is a draft so that a version is not half published if one system fails.
- **Windows icon.** Windows caches icons by file path, so an update would keep showing the
  old one. The installer asks the shell to refresh them, and CI checks that the executable
  contains the current icon.
- **Signing.** On macOS the app has an ad-hoc signature, with no identity. It does not
  avoid the Gatekeeper warning, but without it Apple Silicon would report the downloaded
  app as damaged.
- **License.** That FFmpeg is GPL v3. It runs as a separate process, and the license and
  the source code links are included.

## Current limitations

- There is no version for Intel Macs or Windows on ARM.
- HDR is converted to 8 bits without tone mapping; HDR10 may look washed out.
- Image subtitles (PGS, VobSub) are lost because they do not fit in MP4.

## Next steps

- Signing certificates on Windows, and signing and notarization on macOS.
- `h264_amf` for AMD cards on Windows; they use `libx264` today.
