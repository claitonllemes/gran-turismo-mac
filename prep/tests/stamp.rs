use std::fs;
use std::path::{Path, PathBuf};

use prep::kit::{self, Engine};
use prep::pipeline::{self, Pending};
use prep::stamp::{self, Freshness, Stamp};
use prep::version::Build;

/// A fake repository and output folder, with only what the stamp reads.
fn fixture(name: &str) -> (PathBuf, PathBuf, PathBuf) {
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&base);
    let source = base.join("repo");
    for dir in ["recomp", "runtime/src", "runner", "gt4", "badges/earned"] {
        fs::create_dir_all(source.join(dir)).unwrap();
    }
    fs::write(source.join("CMakeLists.txt"), "project(x)").unwrap();
    fs::write(source.join("recomp/main.cpp"), "int main() {}").unwrap();
    fs::write(source.join("runtime/src/gs.cpp"), "// gs").unwrap();
    fs::write(source.join("runner/main.cpp"), "// runner").unwrap();
    let root = base.join("out");
    fs::create_dir_all(&root).unwrap();
    let iso = base.join("gt4.iso");
    fs::write(&iso, "disco").unwrap();
    (source, root, iso)
}

fn prepare(source: &Path, root: &Path, iso: &Path) {
    let runner = root.join("build").join(kit::RUNNER);
    fs::create_dir_all(runner.parent().unwrap()).unwrap();
    fs::write(root.join("core.elf"), "elf").unwrap();
    fs::write(&runner, "jogo").unwrap();
    Stamp::current(&Engine::Source(source.to_path_buf()), iso, "SCUS-97328")
        .unwrap()
        .write(root)
        .unwrap();
}

#[test]
fn stamp_round_trips() {
    let stamp = Stamp {
        format: 1,
        prep: "0.1.0".into(),
        sources: "00ff".into(),
        iso: PathBuf::from("/Jogos/Gran Turismo 4.iso"),
        serial: "SCUS-97328".into(),
        vu_programs: Some(82),
        build: Some(Build {
            number: 161,
            commit: "a26871a".into(),
            dirty: true,
        }),
        explored: Some("5d0c7be21f94a386".into()),
    };
    assert_eq!(Stamp::parse(&stamp.to_text()), Some(stamp.clone()));
    let old = Stamp {
        vu_programs: None,
        build: None,
        explored: None,
        ..stamp
    };
    assert_eq!(Stamp::parse(&old.to_text()), Some(old));
    assert_eq!(Stamp::parse("format=1\nprep=0.1.0\n"), None);
}

#[test]
fn ready_after_prepare() {
    let (source, root, iso) = fixture("stamp-ready");
    assert_eq!(
        stamp::check(&root, &Engine::Source(source.clone()), &iso).unwrap(),
        Freshness::NotPrepared
    );
    prepare(&source, &root, &iso);
    assert_eq!(
        stamp::check(&root, &Engine::Source(source.clone()), &iso).unwrap(),
        Freshness::Ready
    );
    assert_eq!(Freshness::Ready.reason(), None);
}

#[test]
fn engine_change_needs_prepare() {
    let (source, root, iso) = fixture("stamp-sources");
    prepare(&source, &root, &iso);
    fs::write(source.join("runtime/src/gs.cpp"), "// gs 2").unwrap();
    assert_eq!(
        stamp::check(&root, &Engine::Source(source.clone()), &iso).unwrap(),
        Freshness::SourcesChanged
    );
    prepare(&source, &root, &iso);
    fs::write(source.join("recomp/novo.cpp"), "").unwrap();
    assert_eq!(
        stamp::check(&root, &Engine::Source(source.clone()), &iso).unwrap(),
        Freshness::SourcesChanged
    );
}

#[test]
fn hidden_files_do_not_count() {
    let (source, _, _) = fixture("stamp-hidden");
    let before = stamp::sources_hash(&source).unwrap();
    fs::write(source.join("runtime/.DS_Store"), "x").unwrap();
    assert_eq!(stamp::sources_hash(&source).unwrap(), before);
}

#[test]
fn other_disc_needs_prepare() {
    let (source, root, iso) = fixture("stamp-disc");
    prepare(&source, &root, &iso);
    let other = iso.with_file_name("outro.iso");
    fs::write(&other, "disco").unwrap();
    assert!(matches!(
        stamp::check(&root, &Engine::Source(source.clone()), &other).unwrap(),
        Freshness::OtherDisc { .. }
    ));
}

#[test]
fn missing_or_old_preparation() {
    let (source, root, iso) = fixture("stamp-old");
    prepare(&source, &root, &iso);
    fs::remove_file(root.join("build").join(kit::RUNNER)).unwrap();
    assert_eq!(
        stamp::check(&root, &Engine::Source(source.clone()), &iso).unwrap(),
        Freshness::Incomplete
    );

    fs::write(root.join("build").join(kit::RUNNER), "jogo").unwrap();
    Stamp::remove(&root).unwrap();
    assert_eq!(
        stamp::check(&root, &Engine::Source(source.clone()), &iso).unwrap(),
        Freshness::NoStamp
    );

    let mut old = Stamp::current(&Engine::Source(source.clone()), &iso, "SCUS-97328").unwrap();
    old.format = 0;
    old.write(&root).unwrap();
    assert_eq!(
        stamp::check(&root, &Engine::Source(source.clone()), &iso).unwrap(),
        Freshness::PrepChanged
    );
}

#[test]
fn pending_counts_what_the_game_recorded() {
    let (source, root, iso) = fixture("stamp-pending");
    let vu1 = root.join("vu1");
    fs::create_dir_all(&vu1).unwrap();
    fs::write(vu1.join("0000000000000001_0000.bin"), "").unwrap();
    let mut stamp = Stamp::current(&Engine::Source(source), &iso, "SCUS-97328").unwrap();
    stamp.vu_programs = Some(1);
    stamp.write(&root).unwrap();
    fs::write(root.join("entries.txt"), "100000\n").unwrap();
    assert!(!pipeline::pending(&root).any());

    fs::write(vu1.join("0000000000000002_0000.bin"), "").unwrap();
    fs::write(vu1.join("notas.txt"), "").unwrap();
    fs::write(root.join("misses.txt"), "100000\n200000\n300000\n").unwrap();
    assert_eq!(
        pipeline::pending(&root),
        Pending {
            functions: 2,
            programs: 1
        }
    );
}
