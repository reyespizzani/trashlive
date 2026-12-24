//! Everything related to ffmpeg/ffprobe: finding them, inspecting the video,
//! choosing an encoder and compressing while reporting progress.

use std::{
    env,
    ffi::OsString,
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, OnceLock,
    },
    thread,
    time::Instant,
};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, Result};

const SOFTWARE_ENCODER: &str = "libx264";

/// Name of the video track in the results. It lets the app recognize them and not
/// degrade them by compressing them again. It is the only reason to reject a video
/// without trying.
const TRACK_MARK: &str = "Trashlive";

#[cfg(target_os = "macos")]
const HARDWARE_ENCODERS: &[&str] = &["h264_videotoolbox"];
#[cfg(target_os = "windows")]
const HARDWARE_ENCODERS: &[&str] = &["h264_nvenc", "h264_qsv"];
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const HARDWARE_ENCODERS: &[&str] = &[];

// --------------------------------------------------------------- processes

/// Lets another thread cancel the running ffmpeg process.
#[derive(Default)]
pub struct Cancel {
    cancelled: AtomicBool,
    child: Mutex<Option<Child>>,
}

impl Cancel {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(child) = self.child.lock().unwrap().as_mut() {
            let _ = child.kill();
            // On Windows the temporary file can't be deleted until ffmpeg is dead.
            let _ = child.wait();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(AppError::cancelled())
        } else {
            Ok(())
        }
    }
}

/// The installed app ships ffmpeg and ffprobe next to its executable (sidecar), in
/// the version it was tested with. In development they are missing and the ones in
/// the PATH are used.
fn find_tool(name: &str) -> Result<PathBuf> {
    let sidecar = env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_path_buf()));
    let path = env::var_os("PATH").unwrap_or_default();
    // Apps opened from the Finder do not inherit the shell's PATH, so the places
    // where Homebrew and MacPorts install are checked too.
    let extra: &[&str] = if cfg!(unix) {
        &["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"]
    } else {
        &[]
    };
    let dirs = sidecar
        .into_iter()
        .chain(env::split_paths(&path))
        .chain(extra.iter().map(PathBuf::from));
    find_in(dirs, name).ok_or_else(|| {
        AppError::failed(format!(
            "{name} is missing. Reinstall Trashlive or install FFmpeg."
        ))
    })
}

fn find_in(dirs: impl Iterator<Item = PathBuf>, name: &str) -> Option<PathBuf> {
    let file = format!("{name}{}", env::consts::EXE_SUFFIX);
    dirs.filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(&file))
        .find(|candidate| candidate.is_file())
}

fn command(tool: &str) -> Result<Command> {
    #[allow(unused_mut)]
    let mut cmd = Command::new(find_tool(tool)?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // libx264 uses every core; this keeps the animation smooth meanwhile.
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
    }
    Ok(cmd)
}

/// Runs a cancellable process and hands over its stdout line by line. If `on_line`
/// returns an error, the process is stopped.
fn run(
    mut cmd: Command,
    cancel: &Cancel,
    mut on_line: impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    cancel.check()?;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| AppError::failed(format!("Couldn't start FFmpeg: {e}")))?;
    let stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();

    *cancel.child.lock().unwrap() = Some(child);
    // If it was cancelled between the initial check and this point, `cancel` found no
    // process to kill.
    if cancel.is_cancelled() {
        cancel.cancel();
    }

    // stderr is drained separately so ffmpeg never blocks on a full pipe.
    let errors = thread::spawn(move || {
        let mut raw = Vec::new();
        let _ = stderr.read_to_end(&mut raw);
        String::from_utf8_lossy(&raw).into_owned()
    });
    let read = BufReader::new(stdout)
        .lines()
        .map_while(|line| line.ok())
        .try_for_each(|line| on_line(&line));

    let mut child = cancel.child.lock().unwrap().take().unwrap();
    if read.is_err() {
        let _ = child.kill();
    }
    let status = child.wait();
    let errors = errors.join().unwrap_or_default();
    cancel.check()?;
    read?;
    match status {
        Ok(status) if status.success() => Ok(()),
        _ => {
            let detail = errors.lines().rev().find(|l| !l.trim().is_empty());
            Err(AppError::failed(format!(
                "FFmpeg couldn't process this video. {}",
                detail.unwrap_or_default().trim()
            )))
        }
    }
}

// -------------------------------------------------------------- inspection

#[derive(Deserialize, Default)]
struct Probe {
    #[serde(default)]
    streams: Vec<Stream>,
    #[serde(default)]
    format: Format,
}

#[derive(Deserialize, Default)]
struct Format {
    #[serde(default)]
    format_name: String,
    duration: Option<String>,
}

#[derive(Deserialize)]
struct Stream {
    index: u32,
    #[serde(default)]
    codec_type: String,
    #[serde(default)]
    codec_name: String,
    width: Option<u32>,
    height: Option<u32>,
    avg_frame_rate: Option<String>,
    bit_rate: Option<String>,
    #[serde(default)]
    disposition: Disposition,
    #[serde(default)]
    tags: Tags,
}

#[derive(Deserialize, Default)]
struct Tags {
    handler_name: Option<String>,
}

#[derive(Deserialize, Default)]
struct Disposition {
    #[serde(default)]
    attached_pic: u8,
}

#[derive(Debug, Clone)]
pub struct VideoInfo {
    pub size: u64,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    /// Expected frames, if the file declares a believable frame rate.
    frames: Option<f64>,
    pub codec: String,
    /// Bitrate of the video track (bits/s).
    pub video_bitrate: f64,
    /// It was compressed by this app.
    pub ours: bool,
    video_index: u32,
    /// (index, can be copied without re-encoding, approximate bitrate)
    audio: Vec<(u32, bool, f64)>,
    text_subtitles: Vec<u32>,
}

fn parse_rate(rate: &str) -> Option<f64> {
    let (num, den) = rate.split_once('/')?;
    let fps = num.parse::<f64>().ok()? / den.parse::<f64>().ok()?;
    (fps.is_finite() && fps > 0.0).then_some(fps)
}

fn positive(value: &Option<String>) -> Option<f64> {
    value.as_ref()?.parse().ok().filter(|v: &f64| *v > 0.0)
}

pub fn probe(input: &Path, cancel: &Cancel) -> Result<VideoInfo> {
    let size = fs::metadata(input)
        .ok()
        .filter(|m| m.is_file())
        .ok_or_else(|| AppError::failed("That file can't be found."))?
        .len();

    let mut cmd = command("ffprobe")?;
    cmd.args(["-v", "error", "-show_format", "-show_streams", "-of", "json"])
        .arg(input);
    let mut json = String::new();
    let not_a_video = || AppError::failed("That doesn't look like a video.");
    run(cmd, cancel, |line| {
        json.push_str(line);
        Ok(())
    })
    .map_err(|e| {
        if e.code == "cancelled" { e } else { not_a_video() }
    })?;
    let probe: Probe = serde_json::from_str(&json).map_err(|_| not_a_video())?;

    // ffprobe also sees "video" in images and in audio cover art.
    let format = probe.format.format_name.as_str();
    if format == "gif" || format == "image2" || format.ends_with("_pipe") {
        return Err(not_a_video());
    }
    let video = probe
        .streams
        .iter()
        .find(|s| s.codec_type == "video" && s.disposition.attached_pic == 0)
        .ok_or_else(not_a_video)?;
    let (Some(width), Some(height)) = (video.width, video.height) else {
        return Err(not_a_video());
    };

    let duration = match positive(&probe.format.duration) {
        Some(duration) => duration,
        None => measure_duration(input, video.index, cancel)?,
    };
    let audio: Vec<_> = probe
        .streams
        .iter()
        .filter(|s| s.codec_type == "audio")
        .map(|s| {
            let bitrate = positive(&s.bit_rate);
            let copy = s.codec_name == "aac" && bitrate.is_some_and(|b| b <= 200_000.0);
            (s.index, copy, bitrate.unwrap_or(128_000.0))
        })
        .collect();
    let text_subtitles = probe
        .streams
        .iter()
        .filter(|s| {
            matches!(s.codec_name.as_str(), "subrip" | "ass" | "ssa" | "webvtt" | "mov_text")
        })
        .map(|s| s.index)
        .collect();
    let fps = video.avg_frame_rate.as_deref().and_then(parse_rate);
    let audio_bitrate: f64 = audio.iter().map(|a| a.2).sum();
    let total_bitrate = size as f64 * 8.0 / duration;

    Ok(VideoInfo {
        size,
        duration,
        width,
        height,
        fps: fps.unwrap_or(30.0),
        // Some variable frame rate WebM files declare 1000 fps.
        frames: fps.filter(|fps| *fps <= 240.0).map(|fps| fps * duration),
        codec: video.codec_name.clone(),
        video_bitrate: positive(&video.bit_rate)
            .unwrap_or(total_bitrate - audio_bitrate)
            .clamp(1.0, total_bitrate.max(1.0)),
        ours: video.tags.handler_name.as_deref() == Some(TRACK_MARK),
        video_index: video.index,
        audio,
        text_subtitles,
    })
}

/// Some recordings (e.g. WebM from a browser) do not store their duration. The file
/// is read through without decoding it to find out.
fn measure_duration(input: &Path, video_index: u32, cancel: &Cancel) -> Result<f64> {
    let mut cmd = command("ffmpeg")?;
    cmd.args(["-v", "error", "-nostdin", "-i"])
        .arg(input)
        .args(["-map", &format!("0:{video_index}"), "-c", "copy"])
        .args(["-progress", "pipe:1", "-f", "null", "-"]);
    let mut seconds = 0.0;
    run(cmd, cancel, |line| {
        if let Some(us) = line.strip_prefix("out_time_us=").and_then(|v| v.parse::<f64>().ok()) {
            seconds = us / 1e6;
        }
        Ok(())
    })?;
    if seconds > 0.0 {
        Ok(seconds)
    } else {
        Err(AppError::failed("This video is empty or damaged."))
    }
}

// ---------------------------------------------------------------- strategy

/// From here on the saving is good. Between this value and `MIN_SAVING` the result is
/// still offered, with a note that the video was already well optimized.
const GOOD_SAVING: f64 = 0.10;
/// Below this it is not worth touching the file.
const MIN_SAVING: f64 = 0.02;

/// Projected size, relative to the original, at which it gives up halfway.
const HOPELESS_RATIO: f64 = 1.15;

fn saving(original: u64, compressed: u64) -> f64 {
    // Subtracting before dividing gives exact values at the limits (100/1000 = 0.1).
    (original as f64 - compressed as f64) / original as f64
}

/// Early stop. Nothing is decided before the halfway point: a heavy intro inflates the
/// projection even if the rest of the video compresses well.
fn is_hopeless(progress: f64, written: f64, original: u64, max_ratio: f64) -> bool {
    progress >= 0.5 && written / progress >= original as f64 * max_ratio
}

/// At the same quality, hardware is much faster but its files are up to twice the size
/// of libx264's. It is only used when the original is clearly heavier than it needs to
/// be: twice 4.5 Mb/s at 1080p30, growing less than proportionally with resolution
/// and frame rate.
fn is_heavy(info: &VideoInfo) -> bool {
    let pixel_rate = info.width as f64 * info.height as f64 * info.fps.clamp(1.0, 120.0);
    info.video_bitrate > 9_000_000.0 * (pixel_rate / (1920.0 * 1080.0 * 30.0)).powf(0.75)
}

/// An encoder being listed in `ffmpeg -encoders` does not mean the machine has that
/// hardware: the only reliable test is to encode something.
fn encoder_works(encoder: &str) -> bool {
    let Ok(mut cmd) = command("ffmpeg") else { return false };
    cmd.args(["-v", "error", "-nostdin", "-f", "lavfi", "-i", "color=black:s=640x360:r=30"])
        .args(["-frames:v", "5", "-pix_fmt", "yuv420p", "-c:v", encoder, "-f", "null", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.status().is_ok_and(|s| s.success())
}

fn hardware_encoder() -> Option<&'static str> {
    static FOUND: OnceLock<Option<&'static str>> = OnceLock::new();
    *FOUND.get_or_init(|| HARDWARE_ENCODERS.iter().copied().find(|e| encoder_works(e)))
}

fn encode_args(info: &VideoInfo, encoder: &str) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    let mut add = |items: &[&str]| args.extend(items.iter().map(|s| s.to_string()));

    add(&["-map", &format!("0:{}", info.video_index)]);
    for (index, ..) in &info.audio {
        add(&["-map", &format!("0:{index}")]);
    }
    for index in &info.text_subtitles {
        add(&["-map", &format!("0:{index}")]);
    }

    add(&["-c:v", encoder]);
    // All of them work at constant quality, with no bitrate limit. The hardware values
    // aim for a quality similar to CRF 23.
    add(match encoder {
        "h264_videotoolbox" => &["-q:v", "65"],
        "h264_nvenc" => &["-preset", "p5", "-rc", "vbr", "-cq", "24", "-b:v", "0"],
        "h264_qsv" => &["-preset", "medium", "-global_quality", "24"],
        _ => &["-preset", "medium", "-crf", "23"],
    });
    add(&["-profile:v", "high"]);
    // H.264 4:2:0 requires even dimensions.
    add(&["-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2,format=yuv420p"]);

    for (n, (_, copy, _)) in info.audio.iter().enumerate() {
        if *copy {
            add(&[&format!("-c:a:{n}"), "copy"]);
        } else {
            add(&[&format!("-c:a:{n}"), "aac", &format!("-b:a:{n}"), "160k"]);
        }
    }
    add(&["-metadata:s:v:0", &format!("handler_name={TRACK_MARK}")]);
    add(&["-c:s", "mov_text", "-map_metadata", "0", "-movflags", "+faststart", "-f", "mp4"]);
    args
}

// ------------------------------------------------------------- compression

#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    /// From 0 to 1.
    pub progress: f64,
    pub original_size: u64,
    pub estimated_or_final_size: Option<u64>,
    pub eta_seconds: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Compressed {
    pub original_path: String,
    pub temp_path: String,
    pub original_size: u64,
    pub final_size: u64,
    /// Smaller, but not by much: the video was already well optimized.
    pub modest_saving: bool,
}

/// Compresses `input` into `output`. If anything fails, `output` is not left on disk.
pub fn compress(
    input: &Path,
    output: &Path,
    cancel: &Cancel,
    mut on_progress: impl FnMut(Progress),
) -> Result<Compressed> {
    let info = probe(input, cancel)?;
    if info.ours {
        return Err(AppError::already_light());
    }

    let hardware = if is_heavy(&info) { hardware_encoder() } else { None };
    // More is demanded from the hardware, because if it does not save enough there is
    // still libx264, which compresses better. That is also the way out if it rejects
    // the video (e.g. because of a huge resolution).
    let attempts = hardware
        .map(|encoder| (encoder, GOOD_SAVING, 1.0 - GOOD_SAVING))
        .into_iter()
        .chain([(SOFTWARE_ENCODER, MIN_SAVING, HOPELESS_RATIO)]);
    let mut last_error = AppError::no_gain();
    let mut shown = 0.0_f64;
    for (encoder, min_saving, max_ratio) in attempts {
        // The progress shown never goes back. A second attempt takes up the remaining
        // stretch, so it does not look stuck while it catches up with the first.
        let base = shown;
        let mut on_progress = |mut event: Progress| {
            shown = shown.max(base + (1.0 - base) * event.progress);
            event.progress = shown;
            on_progress(event);
        };
        let result = encode(input, output, &info, encoder, max_ratio, cancel, &mut on_progress)
            .and_then(|()| verify(output, &info, min_saving, cancel));
        match result {
            Ok(final_size) => {
                return Ok(Compressed {
                    original_path: input.to_string_lossy().into_owned(),
                    temp_path: output.to_string_lossy().into_owned(),
                    original_size: info.size,
                    final_size,
                    modest_saving: saving(info.size, final_size) < GOOD_SAVING,
                })
            }
            Err(e) => {
                let _ = fs::remove_file(output);
                last_error = e;
            }
        }
        if cancel.is_cancelled() {
            break;
        }
    }
    Err(last_error)
}

fn encode(
    input: &Path,
    output: &Path,
    info: &VideoInfo,
    encoder: &str,
    max_ratio: f64,
    cancel: &Cancel,
    on_progress: &mut impl FnMut(Progress),
) -> Result<()> {
    let mut cmd = command("ffmpeg")?;
    cmd.args(["-v", "error", "-nostdin", "-y", "-i"])
        .arg(input)
        .args(encode_args(info, encoder))
        .args(["-progress", "pipe:1", "-stats_period", "0.25"])
        .arg(OsString::from(output));

    let started = Instant::now();
    let (mut frames, mut seconds, mut written) = (0.0_f64, 0.0_f64, 0.0_f64);
    let mut report = |frames: f64, seconds: f64, written: f64| -> f64 {
        // `out_time` is useless when there is audio: while libx264 buffers frames it
        // reports the audio time, which is far ahead, and then jumps back to the
        // video's. It is only used when the number of frames is unknown.
        let progress = match info.frames {
            Some(total) => frames / total,
            None => seconds / info.duration,
        }
        .clamp(0.0, 1.0);
        on_progress(Progress {
            progress,
            original_size: info.size,
            // At first, what has been written says little about the total.
            estimated_or_final_size: (progress > 0.05).then(|| (written / progress) as u64),
            eta_seconds: (progress > 0.02)
                .then(|| started.elapsed().as_secs_f64() * (1.0 - progress) / progress),
        });
        progress
    };
    report(0.0, 0.0, 0.0);
    run(cmd, cancel, |line| {
        match line.split_once('=') {
            Some(("frame", v)) => frames = v.trim().parse().unwrap_or(frames),
            Some(("out_time_us", v)) => {
                seconds = v.trim().parse().map_or(seconds, |us: f64| us / 1e6)
            }
            Some(("total_size", v)) => written = v.trim().parse().unwrap_or(written),
            Some(("progress", _)) => {
                let progress = report(frames, seconds, written);
                if is_hopeless(progress, written, info.size, max_ratio) {
                    return Err(AppError::no_gain());
                }
            }
            _ => {}
        }
        Ok(())
    })
}

/// Before offering "Replace" the result must be known to be complete: ffmpeg can
/// finish "successfully" with a truncated original.
fn verify(
    output: &Path,
    original: &VideoInfo,
    min_saving: f64,
    cancel: &Cancel,
) -> Result<u64> {
    let result = probe(output, cancel)?;
    if result.duration < original.duration - f64::max(1.0, original.duration * 0.02) {
        return Err(AppError::failed(
            "The result came out incomplete; the original may be damaged. Nothing was changed.",
        ));
    }
    if saving(original.size, result.size) < min_saving {
        return Err(AppError::no_gain());
    }
    Ok(result.size)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(codec: &str, width: u32, height: u32, mbps: f64) -> VideoInfo {
        VideoInfo {
            size: 0,
            duration: 10.0,
            width,
            height,
            fps: 30.0,
            frames: Some(300.0),
            codec: codec.into(),
            video_bitrate: mbps * 1e6,
            ours: false,
            video_index: 0,
            audio: vec![],
            text_subtitles: vec![],
        }
    }

    #[test]
    fn hardware_is_only_for_clearly_heavy_videos() {
        assert!(is_heavy(&info("h264", 1920, 1080, 20.0)));
        assert!(!is_heavy(&info("h264", 1920, 1080, 4.0)));
        // What is a lot at 1080p is little at 4K.
        assert!(!is_heavy(&info("h264", 3840, 2160, 20.0)));
    }

    #[test]
    fn savings_fall_into_three_ranges() {
        assert!(saving(1000, 900) >= GOOD_SAVING);
        assert!(saving(1000, 901) < GOOD_SAVING);
        assert!(saving(1000, 980) >= MIN_SAVING);
        assert!(saving(1000, 981) < MIN_SAVING);
        assert!(saving(1000, 1200) < MIN_SAVING);
    }

    #[test]
    fn early_stop_is_prudent() {
        let hopeless = |progress, projected: f64| {
            is_hopeless(progress, projected * progress, 1000, HOPELESS_RATIO)
        };
        assert!(!hopeless(0.0, 0.0));
        // A very heavy intro decides nothing on its own.
        assert!(!hopeless(0.49, 5000.0));
        assert!(!hopeless(0.5, 1140.0));
        assert!(hopeless(0.5, 1150.0));
        assert!(hopeless(0.9, 1300.0));
    }

    #[test]
    fn sidecar_wins_and_path_is_the_fallback() {
        let sidecar = tempfile::tempdir().unwrap();
        let path = tempfile::tempdir().unwrap();
        let dirs = || [sidecar.path().to_path_buf(), path.path().to_path_buf()].into_iter();
        let file = format!("ffmpeg{}", env::consts::EXE_SUFFIX);

        assert_eq!(find_in(dirs(), "ffmpeg"), None);
        fs::write(path.path().join(&file), "").unwrap();
        assert_eq!(find_in(dirs(), "ffmpeg"), Some(path.path().join(&file)));
        fs::write(sidecar.path().join(&file), "").unwrap();
        assert_eq!(find_in(dirs(), "ffmpeg"), Some(sidecar.path().join(&file)));
    }

    /// Tests `encode` with libx264 and without the maximum applied by `compress`, which
    /// would hide a wrong calculation.
    #[test]
    fn software_progress_follows_the_video_and_not_the_audio() {
        let dir = tempfile::tempdir().unwrap();
        let (input, output) = (dir.path().join("in.mov"), dir.path().join("out.mp4"));
        let status = command("ffmpeg")
            .unwrap()
            .args(["-v", "error", "-f", "lavfi", "-i"])
            .arg("testsrc2=s=1280x720:r=30:d=4,noise=alls=10:allf=t")
            .args(["-f", "lavfi", "-i", "sine=d=4", "-c:v", "mpeg4", "-b:v", "25M", "-c:a", "aac"])
            .arg(&input)
            .status()
            .unwrap();
        assert!(status.success());

        let cancel = Cancel::default();
        let info = probe(&input, &cancel).unwrap();
        let mut seen = Vec::new();
        encode(&input, &output, &info, SOFTWARE_ENCODER, HOPELESS_RATIO, &cancel, &mut |p| {
            seen.push(p.progress)
        })
        .unwrap();
        assert!(seen.is_sorted(), "{seen:?}");
        assert!(*seen.last().unwrap() > 0.95, "{seen:?}");
    }

    #[test]
    fn parses_frame_rates() {
        assert_eq!(parse_rate("30/1"), Some(30.0));
        assert_eq!(parse_rate("0/0"), None);
    }
}
