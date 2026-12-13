//! Texture packs (#255): folders under `GT4-dev/packs/` beside the GT4 folder, each holding the
//! `manifest.tsv` that `prep pack-build` writes, made by hand from the player's disc (#310) and kept on
//! their machine. Every pack there is loaded after the sharp fonts through `PS2_HW_REPLACE`, which
//! takes several folders separated by ':'; where two replace the same texture, the earlier folder
//! wins. There is no on/off switch per pack yet (#255): a pack is on while its folder is there.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

/// The packs folder for the GT4 folder `root`: `GT4-dev/packs` beside it, never inside it (#276).
pub fn dir(root: &Path) -> PathBuf {
    root.with_file_name("GT4-dev").join("packs")
}

/// The packs in `dir`, by folder name: its folders that hold a manifest. Empty when `dir` is missing.
pub fn list(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut packs: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.join(prep::manifest::FILE).is_file())
        .collect();
    packs.sort();
    packs
}

/// The value of `PS2_HW_REPLACE` for `folders`, in order: joined by ':'. A folder whose path holds
/// a ':' cannot be named in it and is left out (logged). None when no folder is left.
pub fn replace_value(folders: &[PathBuf]) -> Option<OsString> {
    let usable: Vec<&PathBuf> = folders
        .iter()
        .filter(|folder| {
            let ok = !folder.as_os_str().as_encoded_bytes().contains(&b':');
            if !ok {
                log::warn!(
                    "{} has a ':' in its path and is not loaded",
                    folder.display()
                );
            }
            ok
        })
        .collect();
    if usable.is_empty() {
        return None;
    }
    std::env::join_paths(usable).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_beside_the_gt4_folder() {
        assert_eq!(
            dir(Path::new("/Users/a/Library/Application Support/GT4")),
            Path::new("/Users/a/Library/Application Support/GT4-dev/packs")
        );
    }

    #[test]
    fn lists_folders_with_a_manifest_by_name() {
        let root = std::env::temp_dir().join(format!("gt4-packs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (name, manifest) in [("tokyo", true), ("newyork", true), ("work", false)] {
            fs::create_dir_all(root.join(name)).unwrap();
            if manifest {
                fs::write(root.join(name).join(prep::manifest::FILE), "").unwrap();
            }
        }
        fs::write(root.join("notes.txt"), "").unwrap();
        assert_eq!(list(&root), [root.join("newyork"), root.join("tokyo")]);
        assert!(list(&root.join("missing")).is_empty());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn replace_value_joins_in_order_and_leaves_colons_out() {
        let folders = [
            PathBuf::from("/a/fonts"),
            PathBuf::from("/b/odd:name"),
            PathBuf::from("/c/newyork"),
        ];
        assert_eq!(
            replace_value(&folders),
            Some(OsString::from("/a/fonts:/c/newyork"))
        );
        assert_eq!(replace_value(&folders[1..2]), None);
    }
}
