//! Full flow against the real FFmpeg, with videos generated on the fly.
//! Requires `ffmpeg` and `ffprobe` to be installed.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use trashlive_lib::{
    ffmpeg::{compress, probe, Cancel},
    files,
};

fn ffmpeg(args: &[&str], output: &Path) {
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y"])
        .args(args)
        .arg(output)
        .status()
        .expect("ffmpeg must be in the PATH");
    assert!(status.success());
}

/// Noisy, high-bitrate video: genuinely heavy for its length.
fn heavy(dir: &Path, name: &str, seconds: u32, extra: &[&str]) -> PathBuf {
    let output = dir.join(name);
    let video = format!("testsrc2=s=1281x721:r=30:d={seconds},noise=alls=10:allf=t");
    let audio = format!("sine=d={seconds}");
    let mut args = vec!["-f", "lavfi", "-i", &video, "-f", "lavfi", "-i", &audio];
    args.extend(["-c:v", "mpeg4", "-b:v", "25M", "-c:a", "aac"]);
    args.extend(extra);
    ffmpeg(&args, &output);
    output
}

#[test]
fn compresses_and_saves_a_copy() {
    let dir = tempfile::tempdir().unwrap();
    let input = heavy(dir.path(), "-my 'wéird' vidéo %d.mov", 4, &[]);
    let output = dir.path().join("out.mp4");
    let original = fs::read(&input).unwrap();

    let mut events = Vec::new();
    let done = compress(&input, &output, &Cancel::default(), |p| events.push(p)).unwrap();

    assert!(done.final_size as f64 <= done.original_size as f64 * 0.9, "{done:?}");
    assert_eq!(done.final_size, fs::metadata(&output).unwrap().len());
    let progress: Vec<_> = events.iter().map(|e| e.progress).collect();
    assert!(progress.is_sorted(), "{progress:?}");
    assert!(events.last().unwrap().progress > 0.95);

    let info = probe(&output, &Cancel::default()).unwrap();
    assert_eq!((info.codec.as_str(), info.width, info.height), ("h264", 1280, 720));
    assert!((info.duration - 4.0).abs() < 0.2);

    // Compressing our own result would only lose quality.
    let again = compress(&output, &dir.path().join("2.mp4"), &Cancel::default(), |_| {});
    assert_eq!(again.unwrap_err().code, "already_light");

    let saved = files::save_copy(&input, &output).unwrap();
    assert_eq!(saved, dir.path().join("-my 'wéird' vidéo %d_trashlive.mp4"));
    assert_eq!(fs::read(&input).unwrap(), original, "the original is left alone");
    assert!(!output.exists());
}

#[test]
fn keeps_text_subtitles_and_every_audio_track() {
    let dir = tempfile::tempdir().unwrap();
    let srt = dir.path().join("s.srt");
    fs::write(&srt, "1\n00:00:00,000 --> 00:00:01,000\nhello\n").unwrap();
    let input = dir.path().join("in.mkv");
    ffmpeg(
        &[
            "-f", "lavfi", "-i", "testsrc2=s=1280x720:d=2,noise=alls=10:allf=t",
            "-f", "lavfi", "-i", "sine=d=2", "-i", srt.to_str().unwrap(),
            "-map", "0", "-map", "1", "-map", "1", "-map", "2",
            "-c:v", "mpeg4", "-b:v", "25M", "-c:a", "flac", "-c:s", "srt",
        ],
        &input,
    );
    let output = dir.path().join("out.mp4");
    compress(&input, &output, &Cancel::default(), |_| {}).unwrap();

    let streams = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "stream=codec_name", "-of", "csv=p=0"])
        .arg(&output)
        .output()
        .unwrap();
    let streams = String::from_utf8(streams.stdout).unwrap();
    let streams: Vec<_> = streams.lines().collect();
    assert_eq!(streams, ["h264", "aac", "aac", "mov_text"]);
}

#[test]
fn measures_recordings_without_duration() {
    let dir = tempfile::tempdir().unwrap();
    // `-live 1` writes the container without a duration, like a browser does.
    let input = heavy(dir.path(), "recording.mkv", 3, &["-live", "1"]);
    let info = probe(&input, &Cancel::default()).unwrap();
    assert!((info.duration - 3.0).abs() < 0.2, "{info:?}");
}

#[test]
fn cancelling_stops_quickly_and_leaves_no_temp() {
    let dir = tempfile::tempdir().unwrap();
    let input = heavy(dir.path(), "long.mov", 40, &["-preset", "ultrafast"]);
    let output = dir.path().join("out.mp4");
    let cancel = Arc::new(Cancel::default());
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = {
        let (input, output, cancel) = (input.clone(), output.clone(), cancel.clone());
        thread::spawn(move || compress(&input, &output, &cancel, |p| {
            let _ = tx.send(p.progress);
        }))
    };
    while rx.recv_timeout(Duration::from_secs(20)).expect("there should be progress") == 0.0 {}

    let started = Instant::now();
    cancel.cancel();
    let error = worker.join().unwrap().unwrap_err();
    assert_eq!(error.code, "cancelled");
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(!output.exists());
    assert!(input.exists());
}

#[test]
fn rejects_what_is_not_a_video() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out.mp4");
    let code = |input: &Path| {
        let error = compress(input, &output, &Cancel::default(), |_| {}).unwrap_err();
        assert!(!output.exists());
        error.code
    };

    let image = dir.path().join("photo.png");
    ffmpeg(&["-f", "lavfi", "-i", "color=red:s=64x64", "-frames:v", "1"], &image);
    assert_eq!(code(&image), "failed");

    let text = dir.path().join("notes.mp4");
    fs::write(&text, "this is not a video").unwrap();
    assert_eq!(code(&text), "failed");
    assert_eq!(code(&dir.path().join("missing.mp4")), "failed");
}

#[test]
fn truncated_originals_are_never_offered_for_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let whole = heavy(dir.path(), "whole.mov", 6, &["-movflags", "+faststart"]);
    let bytes = fs::read(&whole).unwrap();
    let cut = dir.path().join("cut.mov");
    fs::write(&cut, &bytes[..bytes.len() / 3]).unwrap();
    let output = dir.path().join("out.mp4");
    let error = compress(&cut, &output, &Cancel::default(), |_| {}).unwrap_err();
    assert_eq!(error.code, "failed");
    assert!(!output.exists());
}

/// Low bitrate but with room to spare: it used to be rejected without trying.
#[test]
fn low_bitrate_videos_are_attempted() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("clip.mp4");
    let source = ["-f", "lavfi", "-i", "testsrc=s=1280x720:r=30:d=6"];
    ffmpeg(&[&source[..], &["-c:v", "libx264", "-preset", "ultrafast", "-crf", "20"]].concat(), &input);
    let info = probe(&input, &Cancel::default()).unwrap();
    assert!(info.video_bitrate < 1e6, "{info:?}");

    let output = dir.path().join("out.mp4");
    let done = compress(&input, &output, &Cancel::default(), |_| {}).unwrap();
    assert!(done.final_size as f64 <= done.original_size as f64 * 0.9, "{done:?}");
    let result = probe(&output, &Cancel::default()).unwrap();
    assert_eq!((result.width, result.height, result.fps), (1280, 720, 30.0));
}

/// Noise at a very low bitrate: keeping the quality takes a larger file.
#[test]
fn optimized_videos_are_left_intact() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("squeezed.mp4");
    let source = ["-f", "lavfi", "-i", "testsrc2=s=1280x720:r=30:d=10,noise=alls=40:allf=t"];
    ffmpeg(&[&source[..], &["-c:v", "libx264", "-preset", "veryfast", "-b:v", "600k"]].concat(), &input);
    let original = fs::read(&input).unwrap();

    let output = dir.path().join("out.mp4");
    let mut reached = 0.0;
    let error =
        compress(&input, &output, &Cancel::default(), |p| reached = p.progress).unwrap_err();
    assert_eq!(error.code, "no_gain");
    assert!((0.5..1.0).contains(&reached), "it should stop halfway: {reached}");
    assert!(!output.exists());
    assert_eq!(fs::read(&input).unwrap(), original);
}

/// Savings between 2% and 10%: offered, with a note.
#[test]
fn modest_savings_are_offered_with_a_note() {
    let dir = tempfile::tempdir().unwrap();
    let source = ["-f", "lavfi", "-i", "testsrc2=s=1280x720:r=30:d=2,noise=alls=10:allf=t"];
    let output = dir.path().join("out.mp4");
    // How much a second pass saves depends on the x264 version, so several starting
    // qualities are tried instead of a fixed one.
    let savings: Vec<_> = ["23.5", "24.25", "25", "25.75"]
        .iter()
        .filter_map(|crf| {
            let input = dir.path().join(format!("{crf}.mp4"));
            ffmpeg(&[&source[..], &["-c:v", "libx264", "-crf", crf]].concat(), &input);
            let done = compress(&input, &output, &Cancel::default(), |_| {}).ok()?;
            let original = done.original_size as f64;
            let saving = (original - done.final_size as f64) / original;
            assert!(saving >= 0.02, "{done:?}");
            assert_eq!(done.modest_saving, saving < 0.10, "{done:?}");
            Some(saving)
        })
        .collect();
    assert!(savings.iter().any(|s| *s < 0.10), "{savings:?}");
}
