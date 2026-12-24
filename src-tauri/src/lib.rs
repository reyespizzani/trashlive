mod error;
pub mod ffmpeg;
pub mod files;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::SystemTime,
};

use error::{AppError, Result};
use ffmpeg::{Cancel, Compressed};
use tauri::{AppHandle, Emitter, Manager, RunEvent};

/// Fingerprint of the original, so it is not replaced if it changed meanwhile.
type Fingerprint = (u64, Option<SystemTime>);

struct Job {
    original: PathBuf,
    temp: PathBuf,
    fingerprint: Fingerprint,
    cancel: Arc<Cancel>,
    finished: bool,
}

#[derive(Default)]
struct AppState {
    /// File received as an argument or through the Dock, waiting for the frontend.
    pending: Mutex<Option<PathBuf>>,
    /// Only one job at a time. Replacing and saving hold the lock, so closing the
    /// app waits for them to finish.
    job: Mutex<Option<Job>>,
}

impl AppState {
    fn job(&self) -> MutexGuard<'_, Option<Job>> {
        self.job.lock().unwrap()
    }

    /// Stops ffmpeg and deletes the temporary file, if there is anything pending.
    fn discard_job(&self) {
        if let Some(job) = self.job().take() {
            job.cancel.cancel();
            let _ = fs::remove_file(&job.temp);
        }
    }
}

fn fingerprint(path: &Path) -> Option<Fingerprint> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()))
}

/// Runs blocking work off the UI thread.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| AppError::failed(format!("Internal error: {e}")))?
}

#[tauri::command]
fn take_pending_file(app: AppHandle) -> Option<String> {
    let pending = app.state::<AppState>().pending.lock().unwrap().take();
    pending.map(|path| path.to_string_lossy().into_owned())
}

#[tauri::command]
async fn compress_video(app: AppHandle, input_path: String) -> Result<Compressed> {
    blocking(move || {
        let state = app.state::<AppState>();
        let input = PathBuf::from(input_path);
        let fingerprint =
            fingerprint(&input).ok_or_else(|| AppError::failed("That file can't be found."))?;
        let temp = files::new_temp_path()?;
        let cancel = Arc::new(Cancel::default());
        {
            let mut job = state.job();
            if job.is_some() {
                return Err(AppError::failed("Another video is already being compressed."));
            }
            *job = Some(Job {
                original: input.clone(),
                temp: temp.clone(),
                fingerprint,
                cancel: cancel.clone(),
                finished: false,
            });
        }

        let result = ffmpeg::compress(&input, &temp, &cancel, |progress| {
            let _ = app.emit("compression-progress", progress);
        });

        let mut job = state.job();
        // If it was cancelled, the slot may already belong to another job.
        if cancel.is_cancelled() {
            let _ = fs::remove_file(&temp);
            return Err(AppError::cancelled());
        }
        match &result {
            Ok(_) => job.iter_mut().for_each(|job| job.finished = true),
            Err(_) => *job = None,
        }
        result
    })
    .await
}

/// Applies `action` to the finished job. The paths come from the frontend, so they
/// are only accepted if they match the current job.
fn finish_job(
    app: &AppHandle,
    original_path: &str,
    temp_path: &str,
    action: impl FnOnce(&Job) -> Result<PathBuf>,
) -> Result<String> {
    let state = app.state::<AppState>();
    let mut slot = state.job();
    let job = slot
        .as_ref()
        .filter(|job| {
            job.finished && job.original == Path::new(original_path) && job.temp == Path::new(temp_path)
        })
        .ok_or_else(|| AppError::failed("That video is no longer pending."))?;
    let placed = action(job)?;
    *slot = None;
    Ok(placed.to_string_lossy().into_owned())
}

#[tauri::command]
async fn replace_original(app: AppHandle, original_path: String, temp_path: String) -> Result<String> {
    blocking(move || {
        finish_job(&app, &original_path, &temp_path, |job| {
            if fingerprint(&job.original) != Some(job.fingerprint) {
                return Err(AppError::failed(
                    "The original changed or is gone. You can still save a copy.",
                ));
            }
            files::replace_original(&job.original, &job.temp)
        })
    })
    .await
}

#[tauri::command]
async fn save_copy(app: AppHandle, original_path: String, temp_path: String) -> Result<String> {
    blocking(move || {
        finish_job(&app, &original_path, &temp_path, |job| {
            files::save_copy(&job.original, &job.temp)
        })
    })
    .await
}

#[tauri::command]
async fn cancel_compression(app: AppHandle) -> Result<()> {
    blocking(move || {
        app.state::<AppState>().discard_job();
        Ok(())
    })
    .await
}

/// First argument that is a file: this is how files dropped on the `.exe` arrive
/// on Windows.
fn file_from_args() -> Option<PathBuf> {
    std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .find(|path| path.is_file())
        .and_then(|path| std::path::absolute(path).ok())
}

/// macOS always shows a menu bar; only the essentials are kept.
#[cfg(target_os = "macos")]
fn minimal_menu(app: &AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{MenuBuilder, SubmenuBuilder};
    let submenu = SubmenuBuilder::new(app, "Trashlive")
        .hide_with_text("Hide Trashlive")
        .minimize_with_text("Minimize")
        .close_window_with_text("Close Window")
        .separator()
        .quit_with_text("Quit Trashlive")
        .build()?;
    MenuBuilder::new(app).item(&submenu).build()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        .manage(AppState {
            pending: Mutex::new(file_from_args()),
            ..Default::default()
        })
        .invoke_handler(tauri::generate_handler![
            take_pending_file,
            compress_video,
            replace_original,
            save_copy,
            cancel_compression
        ])
        .setup(|_| {
            files::clean_stale_temps();
            Ok(())
        });
    #[cfg(target_os = "macos")]
    let builder = builder.menu(minimal_menu);

    builder
        .build(tauri::generate_context!())
        .expect("failed to start the application")
        .run(|app, event| match event {
            // File dropped on the Dock icon or opened with "Open With".
            #[cfg(target_os = "macos")]
            RunEvent::Opened { urls } => {
                if let Some(path) = urls.iter().find_map(|url| url.to_file_path().ok()) {
                    *app.state::<AppState>().pending.lock().unwrap() = Some(path);
                    let _ = app.emit("file-opened", ());
                }
            }
            RunEvent::Exit => app.state::<AppState>().discard_job(),
            _ => {}
        });
}
