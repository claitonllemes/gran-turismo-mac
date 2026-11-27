//! Removing what the launcher keeps on the Mac (#172): the installed game, the logs, or all of
//! it. Nothing here follows a symbolic link: `disc.iso` links to the player's ISO, and removing
//! the link never touches the disc image itself.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use prep::pipeline::Layout;

/// The renderer's shader cache (`NSCachesDirectory`/GT4). The next install compiles it again.
pub fn shader_cache() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(Path::new(&home).join("Library/Caches/GT4"))
}

/// What an install writes and a reinstall builds again: the translated and built game, the
/// engine, `core.elf`, the disc link, the last exploration, the stamp and the shader cache.
/// The memory card, save states, captures, backups, settings, logs and what the game recorded
/// while playing (`entries.txt`, `misses.txt`, `vu1/`, which make the next install complete)
/// stay.
pub fn installed(root: &Path) -> Vec<PathBuf> {
    let layout = Layout {
        root: root.to_path_buf(),
    };
    let mut paths = vec![
        layout.build(),
        layout.generated(),
        layout.engine(),
        layout.kit(),
        layout.explore(),
        layout.elf(),
        layout.microcode(),
        layout.disc(),
        root.join(prep::stamp::FILE),
    ];
    paths.extend(shader_cache());
    paths
}

/// The logs that can go: everything in `logs/` but the running session's `launcher.log`.
pub fn logs(root: &Path) -> Vec<PathBuf> {
    let dir = crate::logs::dir(root);
    fs::read_dir(&dir).map_or_else(
        |_| Vec::new(),
        |entries| {
            entries
                .filter_map(|entry| Some(entry.ok()?.path()))
                .filter(|path| path.file_name().is_some_and(|name| name != "launcher.log"))
                .collect()
        },
    )
}

/// Everything: the GT4 folder and the shader cache.
pub fn everything(root: &Path) -> Vec<PathBuf> {
    let mut paths = vec![root.to_path_buf()];
    paths.extend(shader_cache());
    paths
}

/// Bytes on disk under `paths`, without following links.
pub fn size(paths: &[PathBuf]) -> u64 {
    fn walk(path: &Path) -> u64 {
        let Ok(meta) = fs::symlink_metadata(path) else {
            return 0;
        };
        if meta.is_dir() {
            fs::read_dir(path).map_or(0, |entries| {
                entries.flatten().map(|entry| walk(&entry.path())).sum()
            })
        } else {
            meta.len()
        }
    }
    paths.iter().map(|path| walk(path)).sum()
}

/// Removes each path: a folder with what is inside, a file or a link itself. Missing paths
/// are fine.
pub fn remove(paths: &[PathBuf]) -> Result<(), String> {
    for path in paths {
        let result = match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
            Ok(_) => fs::remove_file(path),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        };
        result.map_err(|error| {
            prep::tr!(
                "não apagou {}: {error}",
                "could not delete {}: {error}",
                path.display()
            )
        })?;
    }
    Ok(())
}

/// "9.8 GB", "640 MB", "12 KB".
pub fn bytes(n: u64) -> String {
    const KB: f64 = 1000.;
    let n = n as f64;
    if n >= KB * KB * KB {
        format!("{:.1} GB", n / (KB * KB * KB))
    } else if n >= KB * KB {
        format!("{:.0} MB", n / (KB * KB))
    } else {
        format!("{:.0} KB", (n / KB).ceil())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gt4-data-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn uninstall_keeps_the_players_data_and_the_iso() {
        let dir = scratch("uninstall");
        let root = dir.join("GT4");
        let iso = dir.join("Gran Turismo 4.iso");
        fs::write(&iso, vec![0u8; 4096]).unwrap();
        fs::create_dir_all(root.join("build/GT4.app")).unwrap();
        fs::write(root.join("build/GT4.app/gt4-run"), b"x").unwrap();
        fs::create_dir_all(root.join("generated")).unwrap();
        fs::write(root.join("core.elf"), b"elf").unwrap();
        std::os::unix::fs::symlink(&iso, root.join("disc.iso")).unwrap();
        for keep in ["memcard.ps2", "launcher.json", "entries.txt"] {
            fs::write(root.join(keep), b"keep").unwrap();
        }
        fs::create_dir_all(root.join("states")).unwrap();

        let paths: Vec<PathBuf> = installed(&root)
            .into_iter()
            .filter(|path| path.starts_with(&root))
            .collect();
        // The link counts as itself, not as the 4 KB it points to.
        assert!(size(&paths) < 4096);
        remove(&paths).unwrap();

        assert!(!root.join("build").exists());
        assert!(!root.join("generated").exists());
        assert!(!root.join("core.elf").exists());
        assert!(fs::symlink_metadata(root.join("disc.iso")).is_err());
        assert_eq!(fs::read(&iso).unwrap().len(), 4096);
        for keep in ["memcard.ps2", "launcher.json", "entries.txt", "states"] {
            assert!(root.join(keep).exists(), "{keep} was removed");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn clearing_logs_keeps_the_running_log() {
        let dir = scratch("logs");
        let logs = crate::logs::dir(&dir);
        fs::create_dir_all(logs.join("prep")).unwrap();
        for name in ["launcher.log", "launcher.prev.log", "gt4-run.log"] {
            fs::write(logs.join(name), b"line").unwrap();
        }
        remove(&super::logs(&dir)).unwrap();
        let left: Vec<_> = fs::read_dir(&logs)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(left, ["launcher.log"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn deleting_everything_leaves_the_iso() {
        let dir = scratch("everything");
        let root = dir.join("GT4");
        let iso = dir.join("disc.iso.real");
        fs::create_dir_all(&root).unwrap();
        fs::write(&iso, b"iso").unwrap();
        std::os::unix::fs::symlink(&iso, root.join("disc.iso")).unwrap();
        fs::write(root.join("memcard.ps2"), b"card").unwrap();
        remove(&[root.clone()]).unwrap();
        assert!(!root.exists());
        assert!(iso.is_file());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sizes_read_like_finder() {
        assert_eq!(bytes(9_800_000_000), "9.8 GB");
        assert_eq!(bytes(640_000_000), "640 MB");
        assert_eq!(bytes(1_500), "2 KB");
    }
}
