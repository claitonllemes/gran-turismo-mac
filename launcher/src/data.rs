//! Removing what the launcher keeps on the Mac (#172): the installed game, the logs, or all of
//! it, and the finer parts of Game's Manage data panel (#264): save states and old shader
//! archives. Nothing here follows a symbolic link: `disc.iso` links to the player's ISO,
//! and removing the link never touches the disc image itself.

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
/// engine, `core.elf`, the disc link, the last exploration, the sharp fonts (`fonts/`, #242), the
/// stamp and the shader cache.
/// The memory card, the achievements earned, save states, captures, backups, settings, logs, what the game recorded
/// while playing (`entries.txt`, `misses.txt`, `vu1/`, which make the next install complete) and
/// the GT Mode map tiles in `fonts/` (`prep map`, made from a picture no install makes) stay.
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
    paths.extend(sharp_fonts(&layout.fonts()));
    paths.extend(shader_cache());
    paths
}

/// The sharp fonts of `fonts/`: the folder itself, or every file in it but the GT Mode map's when
/// the map is there too (#275).
fn sharp_fonts(dir: &Path) -> Vec<PathBuf> {
    let files: Vec<PathBuf> = fs::read_dir(dir).map_or_else(
        |_| Vec::new(),
        |entries| {
            entries
                .filter_map(|entry| Some(entry.ok()?.path()))
                .collect()
        },
    );
    if !files.iter().any(|path| is_map(path)) {
        return vec![dir.to_path_buf()];
    }
    files.into_iter().filter(|path| !is_map(path)).collect()
}

/// A file `prep map` writes: `manifest.map.tsv` or a `map.NN.png` tile.
fn is_map(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name == prep::map::MANIFEST || (name.starts_with("map.") && name.ends_with(".png"))
        })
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

/// The whole renderer cache, which the next game start fills again.
pub fn shaders() -> Vec<PathBuf> {
    shader_cache().into_iter().collect()
}

/// The shader archives the renderer no longer uses (#264). Its archives are named by the hash
/// of the shader source (`hw-draw-<hash>.archive`, `hw-metal-<hash>.archive`), so every update
/// that changes a shader leaves the previous one behind. The cache does not say which hash the
/// installed game has, so the newest of each kind is the one in use (a game run writes it when it
/// closes) and the rest are old.
pub fn stale_shader_archives(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(&'static str, std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let prefix = ["hw-draw-", "hw-metal-"]
            .into_iter()
            .find(|prefix| name.starts_with(prefix));
        let (true, Some(prefix), Ok(meta)) = (
            kind.is_file() && name.ends_with(".archive"),
            prefix,
            entry.metadata(),
        ) else {
            continue;
        };
        let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        files.push((prefix, modified, entry.path()));
    }
    // Newest first within each kind; the first of a kind stays.
    files.sort_by(|a, b| (a.0, b.1, &b.2).cmp(&(b.0, a.1, &a.2)));
    let mut stale = Vec::new();
    let mut last = "";
    for (prefix, _, path) in files {
        if prefix == last {
            stale.push(path);
        }
        last = prefix;
    }
    stale.sort();
    stale
}

/// How a file in `states/` stands against the installed game: the in-game menu loads a slot
/// only when its `.stamp` is the install's `prep.stamp` (#32), and every update changes that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// A slot of this install: the in-game menu loads it.
    Loads,
    /// A slot saved by another build: the menu refuses it and the space is wasted.
    OtherInstall,
    /// A slot, but the game is not installed, so what it will match is not known.
    NotInstalled,
    /// Not a slot of the in-game menu: a state copied in by hand, a half-written save.
    NotASlot,
}

/// A save state: a slot's `.state` and its `.stamp` together, or one other file of `states/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateFile {
    /// The `.state` file's name, or the other file's.
    pub name: String,
    /// The in-game menu's slot, 1 to 4.
    pub slot: Option<u32>,
    /// What the slot's two files take.
    pub bytes: u64,
    /// When it was saved, seconds since 1970.
    pub saved: Option<i64>,
    pub fit: Fit,
    /// The files that go with it, the state first.
    pub paths: Vec<PathBuf>,
}

/// `slot3.state` is (3, "state"); `slot03.state` and `slot0.state` are not the menu's.
fn slot_file(name: &str) -> Option<(u32, &str)> {
    let rest = name.strip_prefix("slot")?;
    let (digits, ext) = rest.split_once('.')?;
    let number: u32 = digits.parse().ok()?;
    (number >= 1 && number.to_string() == digits && matches!(ext, "state" | "stamp"))
        .then_some((number, ext))
}

/// The files of `root/states`, slots first in order, then the rest by name.
pub fn states(root: &Path) -> Vec<StateFile> {
    let dir = root.join("states");
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let installed = fs::read(root.join(prep::stamp::FILE)).ok();
    // Regular files only: a link is never followed, and never listed.
    let files: std::collections::BTreeMap<String, fs::Metadata> = entries
        .flatten()
        .filter_map(|entry| {
            let meta = fs::symlink_metadata(entry.path()).ok()?;
            if !meta.is_file() {
                return None;
            }
            Some((entry.file_name().into_string().ok()?, meta))
        })
        .collect();
    let saved = |meta: &fs::Metadata| {
        let since = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH);
        i64::try_from(since.ok()?.as_secs()).ok()
    };
    let mut out = Vec::new();
    for (name, meta) in &files {
        let slot = slot_file(name);
        let mut paths = vec![dir.join(name)];
        let mut bytes = meta.len();
        let (number, fit) = match slot {
            Some((number, "state")) => {
                let stamp = format!("slot{number}.stamp");
                if let Some(stamp_meta) = files.get(&stamp) {
                    bytes += stamp_meta.len();
                    paths.push(dir.join(&stamp));
                }
                let fit = match &installed {
                    None => Fit::NotInstalled,
                    Some(now) if fs::read(dir.join(&stamp)).ok().as_ref() == Some(now) => {
                        Fit::Loads
                    }
                    Some(_) => Fit::OtherInstall,
                };
                (Some(number), fit)
            }
            // The stamp of a slot that has its state is listed with it.
            Some((number, _)) if files.contains_key(&format!("slot{number}.state")) => continue,
            _ => (None, Fit::NotASlot),
        };
        out.push(StateFile {
            name: name.clone(),
            slot: number,
            bytes,
            saved: saved(meta),
            fit,
            paths,
        });
    }
    out.sort_by(|a, b| {
        (a.slot.is_none(), a.slot, &a.name).cmp(&(b.slot.is_none(), b.slot, &b.name))
    });
    out
}

/// What Game's Manage data panel lists (#264), measured on the background executor.
#[derive(Clone, Debug, Default)]
pub struct Manage {
    pub states: Vec<StateFile>,
    /// The whole renderer cache and what of it is old (see [`stale_shader_archives`]).
    pub shaders: u64,
    pub stale: Vec<PathBuf>,
    pub stale_bytes: u64,
    /// The colour LUTs (the player's own files too) and what the game recorded
    /// while playing: parts of "Other" in the storage bar.
    pub luts: u64,
    pub recorded: u64,
}

pub fn manage(root: &Path) -> Manage {
    let layout = Layout {
        root: root.to_path_buf(),
    };
    let stale = shader_cache()
        .map(|dir| stale_shader_archives(&dir))
        .unwrap_or_default();
    Manage {
        states: states(root),
        shaders: size(&shaders()),
        stale_bytes: size(&stale),
        stale,
        luts: size(&[crate::luts::dir(root)]),
        recorded: size(&[layout.entries(), layout.misses(), layout.vu1()]),
    }
}

/// Everything: the GT4 folder and the shader cache.
pub fn everything(root: &Path) -> Vec<PathBuf> {
    let mut paths = vec![root.to_path_buf()];
    paths.extend(shader_cache());
    paths
}

/// What the launcher keeps on the Mac, in parts, for the storage bar in Game (#202).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The translated and built game, the engine, the sharp fonts and the disc link: what
    /// Uninstall removes, but the shader cache.
    Game,
    ShaderCache,
    /// `memcard.ps2` and its backups.
    MemoryCard,
    SaveStates,
    Captures,
    Logs,
    /// The rest of the GT4 folder: settings, what the game recorded while playing and the GT Mode
    /// map tiles.
    Other,
}

/// The bytes each [`Part`] takes, in the enum's order, and the space free on the disk that
/// holds the GT4 folder.
#[derive(Clone, Debug, Default)]
pub struct Usage {
    pub parts: Vec<(Part, u64)>,
    pub free: Option<u64>,
}

impl Usage {
    pub fn total(&self) -> u64 {
        self.parts.iter().map(|(_, n)| n).sum()
    }
}

/// Measures [`Usage`]: walks the GT4 folder and the shader cache, so it runs on the background
/// executor.
pub fn usage(root: &Path) -> Usage {
    let cache = shader_cache();
    let game: Vec<PathBuf> = installed(root)
        .into_iter()
        .filter(|path| Some(path) != cache.as_ref())
        .collect();
    let card = vec![root.join("memcard.ps2"), root.join("backups")];
    let states = vec![root.join("states")];
    let captures = vec![root.join("captures")];
    let logs = vec![crate::logs::dir(root)];
    let mut parts = vec![
        (Part::Game, size(&game)),
        (Part::ShaderCache, cache.map_or(0, |c| size(&[c]))),
        (Part::MemoryCard, size(&card)),
        (Part::SaveStates, size(&states)),
        (Part::Captures, size(&captures)),
        (Part::Logs, size(&logs)),
    ];
    // Everything in the folder that no part above counts.
    let counted: u64 = parts
        .iter()
        .filter(|(part, _)| *part != Part::ShaderCache)
        .map(|(_, n)| n)
        .sum();
    let folder = size(&[root.to_path_buf()]);
    parts.push((Part::Other, folder.saturating_sub(counted)));
    Usage {
        parts,
        free: free_space(root),
    }
}

/// The bytes free for the player on the disk that holds `path`.
fn free_space(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `statfs` is plain C data, for which all-zero bytes are a valid value.
    let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a NUL-terminated path and `stat` is a valid out-pointer.
    if unsafe { libc::statfs(c.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    Some(stat.f_bavail * u64::from(stat.f_bsize))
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
        fs::create_dir_all(root.join("fonts")).unwrap();
        fs::write(root.join("fonts/manifest.tsv"), b"font").unwrap();
        fs::write(root.join("fonts/map.00.png"), b"map").unwrap();
        fs::write(root.join("fonts/manifest.map.tsv"), b"map").unwrap();
        std::os::unix::fs::symlink(&iso, root.join("disc.iso")).unwrap();
        for keep in [
            "memcard.ps2",
            "launcher.json",
            "entries.txt",
            "achievements.txt",
            "speed-tests.txt",
        ] {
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
        assert!(!root.join("fonts/manifest.tsv").exists());
        assert!(root.join("fonts/map.00.png").is_file());
        assert!(root.join("fonts/manifest.map.tsv").is_file());
        assert!(fs::symlink_metadata(root.join("disc.iso")).is_err());
        assert_eq!(fs::read(&iso).unwrap().len(), 4096);
        for keep in [
            "memcard.ps2",
            "launcher.json",
            "entries.txt",
            "achievements.txt",
            "speed-tests.txt",
            "states",
        ] {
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
        remove(std::slice::from_ref(&root)).unwrap();
        assert!(!root.exists());
        assert!(iso.is_file());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn usage_counts_each_file_once() {
        let dir = scratch("usage");
        let root = dir.join("GT4");
        fs::create_dir_all(root.join("generated")).unwrap();
        fs::write(root.join("generated/a.cpp"), vec![0u8; 100]).unwrap();
        fs::create_dir_all(root.join("fonts")).unwrap();
        fs::write(root.join("fonts/manifest.tsv"), vec![0u8; 40]).unwrap();
        fs::write(root.join("fonts/map.00.png"), vec![0u8; 7]).unwrap();
        fs::write(root.join("memcard.ps2"), vec![0u8; 30]).unwrap();
        fs::create_dir_all(root.join("backups")).unwrap();
        fs::write(root.join("backups/memcard-1.ps2"), vec![0u8; 30]).unwrap();
        fs::create_dir_all(root.join("states")).unwrap();
        fs::write(root.join("states/1.state"), vec![0u8; 20]).unwrap();
        fs::write(root.join("launcher.json"), vec![0u8; 5]).unwrap();
        let usage = usage(&root);
        let of = |part| usage.parts.iter().find(|(p, _)| *p == part).unwrap().1;
        assert_eq!(of(Part::Game), 140);
        assert_eq!(of(Part::MemoryCard), 60);
        assert_eq!(of(Part::SaveStates), 20);
        assert_eq!(of(Part::Captures), 0);
        assert_eq!(of(Part::Other), 12);
        assert!(usage.free.is_some_and(|free| free > 0));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_shader_archives_are_all_but_the_newest_of_each_kind() {
        let dir = scratch("shaders");
        let set = |name: &str, age: u64| {
            let path = dir.join(name);
            fs::write(&path, b"archive").unwrap();
            let file = fs::File::options().write(true).open(&path).unwrap();
            let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000 - age);
            file.set_modified(at).unwrap();
        };
        set("hw-draw-aaaa.archive", 30);
        set("hw-draw-bbbb.archive", 10);
        set("hw-draw-cccc.archive", 20);
        set("hw-metal-1111.archive", 5);
        set("hw-metal-2222.archive", 50);
        set("hw-keys-v2.txt", 100);
        set("other.archive", 100);
        let stale: Vec<String> = stale_shader_archives(&dir)
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            stale,
            [
                "hw-draw-aaaa.archive",
                "hw-draw-cccc.archive",
                "hw-metal-2222.archive"
            ]
        );
        // One archive of a kind is never old, and a missing folder has none.
        fs::remove_file(dir.join("hw-draw-aaaa.archive")).unwrap();
        fs::remove_file(dir.join("hw-draw-cccc.archive")).unwrap();
        assert_eq!(stale_shader_archives(&dir).len(), 1);
        assert!(stale_shader_archives(&dir.join("none")).is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn states_are_told_apart_by_their_stamp() {
        let dir = scratch("states");
        let root = dir.join("GT4");
        let states = root.join("states");
        fs::create_dir_all(&states).unwrap();
        fs::write(root.join(prep::stamp::FILE), "build=2").unwrap();
        for (slot, stamp) in [(1, "build=2"), (2, "build=1")] {
            fs::write(states.join(format!("slot{slot}.state")), vec![0u8; 100]).unwrap();
            fs::write(states.join(format!("slot{slot}.stamp")), stamp).unwrap();
        }
        // A slot with no stamp, a state copied in by hand, a half-written save, a slot name that
        // is not the menu's, an orphan stamp, and a link that must never be followed.
        fs::write(states.join("slot3.state"), vec![0u8; 100]).unwrap();
        fs::write(states.join("tokyo-12800.state"), vec![0u8; 50]).unwrap();
        fs::write(states.join("slot1.state.tmp"), vec![0u8; 10]).unwrap();
        fs::write(states.join("slot01.state"), vec![0u8; 7]).unwrap();
        fs::write(states.join("slot4.stamp"), "build=2").unwrap();
        std::os::unix::fs::symlink(root.join("memcard.ps2"), states.join("slot5.state")).unwrap();

        let list = super::states(&root);
        let view: Vec<_> = list
            .iter()
            .map(|file| {
                (
                    file.name.as_str(),
                    file.slot,
                    file.fit,
                    file.bytes,
                    file.paths.len(),
                )
            })
            .collect();
        assert_eq!(
            view,
            [
                ("slot1.state", Some(1), Fit::Loads, 107, 2),
                ("slot2.state", Some(2), Fit::OtherInstall, 107, 2),
                ("slot3.state", Some(3), Fit::OtherInstall, 100, 1),
                ("slot01.state", None, Fit::NotASlot, 7, 1),
                ("slot1.state.tmp", None, Fit::NotASlot, 10, 1),
                ("slot4.stamp", None, Fit::NotASlot, 7, 1),
                ("tokyo-12800.state", None, Fit::NotASlot, 50, 1),
            ]
        );
        // Without an install nobody can say which slots will load.
        fs::remove_file(root.join(prep::stamp::FILE)).unwrap();
        assert!(
            super::states(&root)
                .iter()
                .filter(|file| file.slot.is_some())
                .all(|file| file.fit == Fit::NotInstalled)
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_new_removal_reaches_the_card_or_the_iso() {
        let dir = scratch("reach");
        let root = dir.join("GT4");
        let states = root.join("states");
        fs::create_dir_all(&states).unwrap();
        fs::write(states.join("slot1.state"), b"s").unwrap();
        let listed: Vec<PathBuf> = super::states(&root)
            .into_iter()
            .flat_map(|file| file.paths)
            .collect();
        for path in listed {
            assert!(path.starts_with(&states));
            assert_ne!(path, root.join("memcard.ps2"));
            assert_ne!(path, root.join("disc.iso"));
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sizes_read_like_finder() {
        assert_eq!(bytes(9_800_000_000), "9.8 GB");
        assert_eq!(bytes(640_000_000), "640 MB");
        assert_eq!(bytes(1_500), "2 KB");
    }
}
