//! Puts the camera "Together" where other programs find it (ADR-0009). Its library is part of
//! this program and is laid down next to the settings once the user turns the own camera on.

use std::io;
use std::path::{Path, PathBuf};
use together_camera::install;

static LIBRARY: &[u8] = include_bytes!(env!("TOGETHER_CAMERA_LIBRARY"));

pub(crate) fn folder() -> io::Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?;
    Ok(PathBuf::from(base).join("Together"))
}

/// Another version gets another name: Discord may have the old one loaded.
fn name(library: &[u8]) -> String {
    let mix = |h: u64, b: &u8| (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3);
    let hash = library.iter().fold(0xcbf2_9ce4_8422_2325, mix);
    format!("camera-{hash:016x}.dll")
}

fn lay_down(folder: &Path, library: &[u8]) -> io::Result<PathBuf> {
    let path = folder.join(name(library));
    if std::fs::read(&path).is_ok_and(|old| old == library) {
        return Ok(path);
    }
    std::fs::create_dir_all(folder)?;
    // A half written library must never be found.
    let part = path.with_extension("part");
    std::fs::write(&part, library)?;
    std::fs::rename(&part, &path)?;
    Ok(path)
}

/// Removes our libraries but `keep`. One that is in use stays until the next time.
fn sweep(folder: &Path, keep: Option<&Path>) {
    let Ok(list) = std::fs::read_dir(folder) else {
        return;
    };
    for path in list.flatten().map(|e| e.path()) {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let ours = name.starts_with("camera-") && name.ends_with(".dll") && name.len() == 27;
        if ours && keep != Some(path.as_path()) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Adds the camera to the lists of other programs, or brings it up to date.
pub fn set_up() -> io::Result<()> {
    let folder = folder()?;
    let path = lay_down(&folder, LIBRARY)?;
    if install::installed().as_deref() != Some(&path) {
        install::install(&path).map_err(io::Error::other)?;
    }
    sweep(&folder, Some(&path));
    Ok(())
}

/// Takes it out of the lists again.
pub fn take_away() -> io::Result<()> {
    install::remove().map_err(io::Error::other)?;
    sweep(&folder()?, None);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn libraries_are_replaced_whole() {
        let dir = std::env::temp_dir().join(format!("together-camera-{}", std::process::id()));
        let old = lay_down(&dir, b"old").unwrap();
        let new = lay_down(&dir, b"new").unwrap();
        assert_eq!(lay_down(&dir, b"new").unwrap(), new);
        assert_ne!(old, new);
        std::fs::write(dir.join("settings.json"), b"{}").unwrap();
        sweep(&dir, Some(&new));
        assert!(!old.exists() && dir.join("settings.json").exists());
        assert_eq!(std::fs::read(&new).unwrap(), b"new");
        sweep(&dir, None);
        assert!(!new.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_library_is_one() {
        assert!(LIBRARY.starts_with(b"MZ") && LIBRARY.len() > 50_000);
    }
}
