//! Files of the app, in %APPDATA%\\ilot.

use std::io::Write;
use std::path::{Path, PathBuf};

/// Where a module keeps its file `name`.
pub fn path(name: &str) -> Option<PathBuf> {
    Some(
        Path::new(&std::env::var_os("APPDATA")?)
            .join("ilot")
            .join(name),
    )
}

/// The previous file stays whole until the new one is safely on the disk.
pub fn replace_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let temp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&temp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(temp, path)
}

/// What `decode` makes of a file, `None` when there is no file. One it refuses is moved aside
/// rather than lost. After an error the file is still in place: do not write over it.
pub fn load<T>(path: &Path, decode: impl FnOnce(&[u8]) -> Option<T>) -> std::io::Result<Option<T>> {
    let bytes = match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        bytes => bytes?,
    };
    let value = decode(&bytes);
    if value.is_none() {
        let mut aside = path.with_extension("bad");
        let mut n = 1;
        while aside.try_exists()? {
            n += 1;
            aside = path.with_extension(format!("bad{n}"));
        }
        std::fs::rename(path, aside)?;
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refused_files_are_kept() {
        let folder = std::env::temp_dir().join(format!("orbit-store-{}", std::process::id()));
        let path = folder.join("a.json");
        assert_eq!(load(&path, |_| Some(1)).unwrap(), None);
        for n in ["a.bad", "a.bad2"] {
            replace_file(&path, b"x").unwrap();
            assert_eq!(load(&path, |b| (b == b"y").then_some(1)).unwrap(), None);
            assert!(!path.exists());
            assert_eq!(std::fs::read(folder.join(n)).unwrap(), b"x");
        }
        replace_file(&path, b"y").unwrap();
        assert_eq!(load(&path, |b| (b == b"y").then_some(1)).unwrap(), Some(1));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
