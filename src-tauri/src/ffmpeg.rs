//! Todo lo relacionado con ffmpeg/ffprobe: localizarlos, inspeccionar el video,
//! elegir encoder y comprimir informando del progreso.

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

/// Nombre de la pista de video en los resultados. Permite reconocerlos y no
/// degradarlos comprimiéndolos otra vez.
const TRACK_MARK: &str = "Trashlive";

#[cfg(target_os = "macos")]
const HARDWARE_ENCODERS: &[&str] = &["h264_videotoolbox"];
#[cfg(target_os = "windows")]
const HARDWARE_ENCODERS: &[&str] = &["h264_nvenc", "h264_qsv"];
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const HARDWARE_ENCODERS: &[&str] = &[];

// ---------------------------------------------------------------- procesos

/// Permite cancelar desde otro hilo el proceso de ffmpeg en curso.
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
            // En Windows no se puede borrar el temporal hasta que ffmpeg muere.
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

/// La app instalada trae ffmpeg y ffprobe junto a su ejecutable (sidecar), con
/// la versión que se ha probado. En desarrollo no están y se usan los del PATH.
fn find_tool(name: &str) -> Result<PathBuf> {
    let sidecar = env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_path_buf()));
    let path = env::var_os("PATH").unwrap_or_default();
    // Las apps abiertas desde el Finder no heredan el PATH del shell, así que
    // hay que mirar también donde instalan Homebrew y MacPorts.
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
            "Falta {name}. Reinstala Trashlive o instala FFmpeg."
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
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    Ok(cmd)
}

/// Ejecuta un proceso cancelable y entrega su stdout línea a línea.
fn run(mut cmd: Command, cancel: &Cancel, mut on_line: impl FnMut(&str)) -> Result<()> {
    cancel.check()?;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| AppError::failed(format!("No se pudo iniciar FFmpeg: {e}")))?;
    let stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();

    *cancel.child.lock().unwrap() = Some(child);
    // Si cancelaron entre la comprobación inicial y este punto, `cancel` no
    // encontró proceso que matar.
    if cancel.is_cancelled() {
        cancel.cancel();
    }

    // stderr se vacía aparte para que ffmpeg nunca se bloquee por un pipe lleno.
    let errors = thread::spawn(move || {
        let mut raw = Vec::new();
        let _ = stderr.read_to_end(&mut raw);
        String::from_utf8_lossy(&raw).into_owned()
    });
    for line in BufReader::new(stdout).lines().map_while(|l| l.ok()) {
        on_line(&line);
    }

    let child = cancel.child.lock().unwrap().take();
    let status = child.unwrap().wait();
    let errors = errors.join().unwrap_or_default();
    cancel.check()?;
    match status {
        Ok(status) if status.success() => Ok(()),
        _ => {
            let detail = errors.lines().rev().find(|l| !l.trim().is_empty());
            Err(AppError::failed(format!(
                "FFmpeg no pudo con este video. {}",
                detail.unwrap_or_default().trim()
            )))
        }
    }
}

// --------------------------------------------------------------- inspección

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
    /// Fotogramas previstos, si el archivo declara unos fps creíbles.
    frames: Option<f64>,
    pub codec: String,
    /// Bitrate de la pista de video (bits/s).
    pub video_bitrate: f64,
    /// Lo comprimió esta app.
    pub ours: bool,
    video_index: u32,
    /// (índice, se puede copiar sin recodificar, bitrate aproximado)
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
        .ok_or_else(|| AppError::failed("No encuentro ese archivo."))?
        .len();

    let mut cmd = command("ffprobe")?;
    cmd.args(["-v", "error", "-show_format", "-show_streams", "-of", "json"])
        .arg(input);
    let mut json = String::new();
    let not_a_video = || AppError::failed("Eso no parece un video.");
    run(cmd, cancel, |line| json.push_str(line)).map_err(|e| {
        if e.code == "cancelled" { e } else { not_a_video() }
    })?;
    let probe: Probe = serde_json::from_str(&json).map_err(|_| not_a_video())?;

    // ffprobe también ve "video" en las imágenes y en las portadas de audio.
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
        // Algunos WebM de fps variable declaran 1000 fps.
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

/// Algunas grabaciones (p. ej. WebM del navegador) no guardan su duración. Se
/// recorre el archivo sin decodificarlo para averiguarla.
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
    })?;
    if seconds > 0.0 {
        Ok(seconds)
    } else {
        Err(AppError::failed("Este video está vacío o dañado."))
    }
}

// --------------------------------------------------------------- estrategia

/// Bitrate con el que H.264 se ve bien: 4,5 Mb/s a 1080p30, creciendo menos que
/// proporcionalmente con la resolución y los fps.
fn ideal_bitrate(info: &VideoInfo) -> f64 {
    let pixel_rate = info.width as f64 * info.height as f64 * info.fps.clamp(1.0, 120.0);
    4_500_000.0 * (pixel_rate / (1920.0 * 1080.0 * 30.0)).powf(0.75)
}

/// Margen sobre el ideal a partir del cual compensa comprimir.
const WORTH_IT: f64 = 1.25;

/// Bitrate objetivo, o `None` si el video ya está cerca del ideal: volver a
/// comprimirlo ahorraría poco y le quitaría calidad en cada pasada.
pub fn target_bitrate(info: &VideoInfo) -> Option<f64> {
    // Un bit de HEVC/VP9/AV1 rinde más que uno de H.264.
    let efficiency = match info.codec.as_str() {
        "hevc" | "vp9" | "av1" => 1.5,
        _ => 1.0,
    };
    let ideal = ideal_bitrate(info);
    if info.ours || info.video_bitrate * efficiency < ideal * WORTH_IT {
        return None;
    }
    Some(ideal.min(info.video_bitrate * 0.7))
}

/// Que un encoder aparezca en `ffmpeg -encoders` no implica que la máquina
/// tenga ese hardware: la única prueba fiable es codificar algo.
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

fn encode_args(info: &VideoInfo, encoder: &str, target: f64) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    let mut add = |items: &[&str]| args.extend(items.iter().map(|s| s.to_string()));
    let kbps = |bits: f64| format!("{}k", (bits / 1000.0).round().max(1.0));

    add(&["-map", &format!("0:{}", info.video_index)]);
    for (index, ..) in &info.audio {
        add(&["-map", &format!("0:{index}")]);
    }
    for index in &info.text_subtitles {
        add(&["-map", &format!("0:{index}")]);
    }

    add(&["-c:v", encoder]);
    match encoder {
        // CRF decide la calidad; `maxrate` garantiza que el archivo adelgace.
        "libx264" => add(&["-preset", "medium", "-crf", "23", "-maxrate", &kbps(target * 1.2)]),
        _ => {
            if encoder == "h264_nvenc" {
                add(&["-preset", "p5", "-rc", "vbr"]);
            }
            add(&["-b:v", &kbps(target), "-maxrate", &kbps(target * 1.5)]);
        }
    }
    add(&["-bufsize", &kbps(target * 2.0), "-profile:v", "high"]);
    // H.264 4:2:0 exige dimensiones pares.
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

// --------------------------------------------------------------- compresión

#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    /// De 0 a 1.
    pub progress: f64,
    pub original_size: u64,
    pub estimated_or_final_size: u64,
    pub encoder: String,
    pub eta_seconds: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Compressed {
    pub original_path: String,
    pub temp_path: String,
    pub original_size: u64,
    pub final_size: u64,
    pub encoder: String,
}

/// Comprime `input` en `output`. Si algo falla, `output` no queda en disco.
pub fn compress(
    input: &Path,
    output: &Path,
    cancel: &Cancel,
    mut on_progress: impl FnMut(Progress),
) -> Result<Compressed> {
    let info = probe(input, cancel)?;
    let target = target_bitrate(&info).ok_or_else(AppError::already_light)?;

    // Pase lo que pase por debajo (incluido repetir con otro encoder), la barra
    // nunca retrocede.
    let mut max_progress = 0.0_f64;
    let mut on_progress = |mut event: Progress| {
        max_progress = max_progress.max(event.progress);
        event.progress = max_progress;
        on_progress(event);
    };

    let mut encoder = hardware_encoder().unwrap_or(SOFTWARE_ENCODER);
    let mut result = encode(input, output, &info, encoder, target, cancel, &mut on_progress);
    // El hardware puede rechazar un video concreto (p. ej. resolución enorme).
    if result.is_err() && encoder != SOFTWARE_ENCODER && !cancel.is_cancelled() {
        encoder = SOFTWARE_ENCODER;
        result = encode(input, output, &info, encoder, target, cancel, &mut on_progress);
    }
    let checked = result.and_then(|()| verify(output, &info, cancel));
    match checked {
        Ok(final_size) => Ok(Compressed {
            original_path: input.to_string_lossy().into_owned(),
            temp_path: output.to_string_lossy().into_owned(),
            original_size: info.size,
            final_size,
            encoder: encoder.into(),
        }),
        Err(e) => {
            let _ = fs::remove_file(output);
            Err(e)
        }
    }
}

fn encode(
    input: &Path,
    output: &Path,
    info: &VideoInfo,
    encoder: &str,
    target: f64,
    cancel: &Cancel,
    on_progress: &mut impl FnMut(Progress),
) -> Result<()> {
    let mut cmd = command("ffmpeg")?;
    cmd.args(["-v", "error", "-nostdin", "-y", "-i"])
        .arg(input)
        .args(encode_args(info, encoder, target))
        .args(["-progress", "pipe:1", "-stats_period", "0.25"])
        .arg(OsString::from(output));

    let audio: f64 = info.audio.iter().map(|a| a.2.min(160_000.0)).sum();
    let guess = (target + audio) * info.duration / 8.0;
    let started = Instant::now();
    let (mut frames, mut seconds, mut written) = (0.0_f64, 0.0_f64, 0.0_f64);
    let mut report = |frames: f64, seconds: f64, written: f64| {
        // `out_time` no sirve si hay audio: mientras libx264 acumula fotogramas
        // informa del tiempo del audio, que va muy por delante, y luego salta
        // atrás al del video. Solo se usa si no se sabe cuántos fotogramas hay.
        let progress = match info.frames {
            Some(total) => frames / total,
            None => seconds / info.duration,
        }
        .clamp(0.0, 1.0);
        // Al principio lo escrito dice poco del total: se usa el cálculo previo.
        let estimate = if progress > 0.1 { written / progress } else { guess };
        on_progress(Progress {
            progress,
            original_size: info.size,
            estimated_or_final_size: estimate as u64,
            encoder: encoder.into(),
            eta_seconds: (progress > 0.02)
                .then(|| started.elapsed().as_secs_f64() * (1.0 - progress) / progress),
        });
    };
    report(0.0, 0.0, 0.0);
    run(cmd, cancel, |line| match line.split_once('=') {
        Some(("frame", v)) => frames = v.trim().parse().unwrap_or(frames),
        Some(("out_time_us", v)) => seconds = v.trim().parse().map_or(seconds, |us: f64| us / 1e6),
        Some(("total_size", v)) => written = v.trim().parse().unwrap_or(written),
        Some(("progress", _)) => report(frames, seconds, written),
        _ => {}
    })
}

/// Antes de ofrecer "Reemplazar" hay que estar seguros de que el resultado está
/// entero: ffmpeg puede terminar "bien" con un original truncado.
fn verify(output: &Path, original: &VideoInfo, cancel: &Cancel) -> Result<u64> {
    let result = probe(output, cancel)?;
    if result.duration < original.duration - f64::max(1.0, original.duration * 0.02) {
        return Err(AppError::failed(
            "El resultado salió incompleto; puede que el original esté dañado. No se ha tocado nada.",
        ));
    }
    if result.size >= original.size {
        return Err(AppError::already_light());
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
    fn heavy_video_gets_the_ideal_bitrate() {
        let target = target_bitrate(&info("h264", 1920, 1080, 50.0)).unwrap();
        assert_eq!(target.round(), 4_500_000.0);
    }

    #[test]
    fn target_is_always_below_the_source() {
        let target = target_bitrate(&info("h264", 1920, 1080, 6.0)).unwrap();
        assert!(target < 4.5e6);
    }

    #[test]
    fn light_video_is_left_alone() {
        assert!(target_bitrate(&info("h264", 1920, 1080, 1.0)).is_none());
        // El mismo bitrate en HEVC equivale a más calidad.
        assert!(target_bitrate(&info("h264", 1920, 1080, 4.5)).is_none());
        assert!(target_bitrate(&info("hevc", 1920, 1080, 4.5)).is_some());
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

    /// Se prueba `encode` con libx264 y sin el máximo que aplica `compress`, que
    /// taparía un cálculo erróneo.
    #[test]
    fn software_progress_follows_the_video_and_not_the_audio() {
        let dir = tempfile::tempdir().unwrap();
        let (input, output) = (dir.path().join("in.mov"), dir.path().join("out.mp4"));
        let status = command("ffmpeg")
            .unwrap()
            .args(["-v", "error", "-f", "lavfi", "-i"])
            .arg("testsrc2=s=1280x720:r=30:d=4,noise=alls=40:allf=t")
            .args(["-f", "lavfi", "-i", "sine=d=4", "-c:v", "mpeg4", "-b:v", "25M", "-c:a", "aac"])
            .arg(&input)
            .status()
            .unwrap();
        assert!(status.success());

        let cancel = Cancel::default();
        let info = probe(&input, &cancel).unwrap();
        let mut seen = Vec::new();
        encode(&input, &output, &info, SOFTWARE_ENCODER, 2.4e6, &cancel, &mut |p| {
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
