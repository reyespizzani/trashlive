//! Operaciones sobre los archivos del usuario. Regla: en ningún punto puede
//! perderse el original ni sobrescribirse un archivo ajeno.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    process,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use crate::error::{AppError, Result};

const TEMP_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

fn unique_id() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    format!("{}-{nanos}", process::id())
}

fn temp_dir() -> PathBuf {
    std::env::temp_dir().join("trashlive-videos")
}

pub fn new_temp_path() -> Result<PathBuf> {
    let dir = temp_dir();
    fs::create_dir_all(&dir)
        .map_err(|e| AppError::failed(format!("No se pudo crear el archivo temporal: {e}")))?;
    Ok(dir.join(format!("{}.mp4", unique_id())))
}

/// Borra temporales huérfanos de cierres forzados. Los recientes se respetan:
/// pueden ser de otra ventana de la app.
pub fn clean_stale_temps() {
    for entry in fs::read_dir(temp_dir()).into_iter().flatten().flatten() {
        let age = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if age.is_some_and(|age| age > TEMP_MAX_AGE) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Mueve sin sobrescribir jamás: el destino se reserva con `create_new`.
/// Funciona también entre discos distintos.
fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    drop(OpenOptions::new().write(true).create_new(true).open(to)?);
    let moved = fs::rename(from, to).or_else(|_| {
        fs::copy(from, to)?;
        File::options().write(true).open(to)?.sync_all()?;
        let _ = fs::remove_file(from);
        Ok(())
    });
    if moved.is_err() {
        let _ = fs::remove_file(to);
    }
    moved
}

/// `dir/stem.mp4`, y si está ocupado `dir/stem_2.mp4`, `dir/stem_3.mp4`...
fn move_unique(from: &Path, dir: &Path, stem: &str) -> io::Result<PathBuf> {
    let mut n = 1;
    loop {
        let suffix = if n == 1 { String::new() } else { format!("_{n}") };
        let to = dir.join(format!("{stem}{suffix}.mp4"));
        match move_new(from, &to) {
            Ok(()) => return Ok(to),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    }
}

fn split(original: &Path) -> Result<(&Path, String)> {
    match (original.parent(), original.file_stem()) {
        (Some(dir), Some(stem)) => Ok((dir, stem.to_string_lossy().into_owned())),
        _ => Err(AppError::failed("La ruta del original no es válida.")),
    }
}

pub fn save_copy(original: &Path, temp: &Path) -> Result<PathBuf> {
    let (dir, stem) = split(original)?;
    move_unique(temp, dir, &format!("{stem}_light"))
        .map_err(|e| AppError::failed(format!("No se pudo guardar la copia: {e}")))
}

/// El resultado siempre es MP4. MP4, M4V y MOV son la misma familia, así que
/// conservan la ruta exacta; un MKV o AVI con un MP4 dentro mentiría sobre su
/// contenido, de modo que esos conservan el nombre y cambian la extensión.
fn keeps_extension(original: &Path) -> bool {
    original.extension().is_some_and(|ext| {
        ["mp4", "m4v", "mov"].iter().any(|known| ext.eq_ignore_ascii_case(known))
    })
}

/// Manda el original a la papelera y pone el ligero en su lugar.
pub fn replace_original(original: &Path, temp: &Path) -> Result<PathBuf> {
    replace_with(original, temp, |path| move_to_trash(path).map_err(|e| e.to_string()))
}

fn replace_with(
    original: &Path,
    temp: &Path,
    trash: impl FnOnce(&Path) -> std::result::Result<(), String>,
) -> Result<PathBuf> {
    let (dir, stem) = split(original)?;

    // Primero se lleva el ligero a la carpeta de destino. Así los fallos
    // probables (disco lleno, sin permisos) ocurren con el original intacto, y
    // tras la papelera solo queda renombrar dentro de la misma carpeta.
    let staged = dir.join(format!(".trashlive-{}.mp4", unique_id()));
    move_new(temp, &staged)
        .map_err(|e| AppError::failed(format!("No se pudo escribir en esa carpeta: {e}")))?;

    if let Err(e) = trash(original) {
        // Se devuelve a su sitio para poder reintentar o guardar una copia.
        let _ = move_new(&staged, temp);
        return Err(AppError::failed(format!(
            "No se pudo mover el original a la papelera: {e}"
        )));
    }

    let placed = if keeps_extension(original) {
        move_new(&staged, original).map(|()| original.to_path_buf())
    } else {
        move_unique(&staged, dir, &stem)
    };
    placed.map_err(|e| {
        AppError::failed(format!(
            "El original está en la papelera y el video ligero en {}: {e}",
            staged.display()
        ))
    })
}

#[cfg(target_os = "macos")]
fn move_to_trash(path: &Path) -> std::result::Result<(), trash::Error> {
    use trash::macos::{DeleteMethod, TrashContextExtMacos};
    // El método por defecto controla el Finder con AppleScript y obliga a pedir
    // permiso de automatización. NSFileManager usa la misma papelera sin pedirlo.
    let mut context = trash::TrashContext::new();
    context.set_delete_method(DeleteMethod::NsFileManager);
    context.delete(path)
}

#[cfg(not(target_os = "macos"))]
fn move_to_trash(path: &Path) -> std::result::Result<(), trash::Error> {
    trash::delete(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Setup {
        dir: tempfile::TempDir,
        original: PathBuf,
        temp: PathBuf,
    }

    fn setup(name: &str) -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join(name);
        let temp = dir.path().join("salida-temporal");
        fs::write(&original, "pesado").unwrap();
        fs::write(&temp, "ligero").unwrap();
        Setup { dir, original, temp }
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn fake_trash(path: &Path) -> std::result::Result<(), String> {
        fs::rename(path, path.with_file_name("PAPELERA")).map_err(|e| e.to_string())
    }

    #[test]
    fn replace_keeps_the_exact_path() {
        let s = setup("mi video.MOV");
        let placed = replace_with(&s.original, &s.temp, fake_trash).unwrap();
        assert_eq!(placed, s.original);
        assert_eq!(read(&s.original), "ligero");
        assert_eq!(read(&s.dir.path().join("PAPELERA")), "pesado");
        assert_eq!(names(s.dir.path()), ["PAPELERA", "mi video.MOV"]);
    }

    #[test]
    fn replace_changes_foreign_containers_to_mp4_without_overwriting() {
        let s = setup("clip.mkv");
        fs::write(s.dir.path().join("clip.mp4"), "ajeno").unwrap();
        let placed = replace_with(&s.original, &s.temp, fake_trash).unwrap();
        assert_eq!(placed, s.dir.path().join("clip_2.mp4"));
        assert_eq!(read(&s.dir.path().join("clip.mp4")), "ajeno");
    }

    #[test]
    fn failed_trash_leaves_everything_as_it_was() {
        let s = setup("clip.mp4");
        let before = names(s.dir.path());
        replace_with(&s.original, &s.temp, |_| Err("no".into())).unwrap_err();
        assert_eq!(names(s.dir.path()), before);
        assert_eq!(read(&s.original), "pesado");
        assert_eq!(read(&s.temp), "ligero");
    }

    #[test]
    fn missing_temp_never_trashes_the_original() {
        let s = setup("clip.mp4");
        fs::remove_file(&s.temp).unwrap();
        replace_with(&s.original, &s.temp, |_| panic!("no debe tocar el original")).unwrap_err();
        assert_eq!(names(s.dir.path()), ["clip.mp4"]);
    }

    #[test]
    fn copies_never_overwrite() {
        let s = setup("clip.mov");
        fs::write(s.dir.path().join("clip_light.mp4"), "ajeno").unwrap();
        let saved = save_copy(&s.original, &s.temp).unwrap();
        assert_eq!(saved, s.dir.path().join("clip_light_2.mp4"));
        assert_eq!(read(&saved), "ligero");
        assert_eq!(read(&s.dir.path().join("clip_light.mp4")), "ajeno");
        assert_eq!(read(&s.original), "pesado");
    }
}
