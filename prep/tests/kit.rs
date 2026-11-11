use std::fs;
use std::path::PathBuf;

use prep::kit::{self, Engine, Kit};
use prep::stamp::{self, Freshness, Stamp};

/// A fake kit with all the files `Kit::check` looks for.
fn fake_kit(name: &str, id: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&base);
    let kit = base.join("Gran Turismo 4.app/Contents/Resources/kit");
    for file in [
        "bin/eerecomp",
        "bin/vurecomp",
        "bin/ninja",
        "lib/libps2runtime.a",
        "lib/libgt4runner.a",
        "lib/libgt4hooks.a",
        "lib/libSDL2.a",
        "lib/libwgpu_native.a",
        "include/ps2/generated.hpp",
    ] {
        let path = kit.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
    fs::write(kit.join("id"), format!("{id}\n")).unwrap();
    kit
}

#[test]
fn kit_reports_missing_files() {
    let root = fake_kit("kit-check", "abc");
    let kit = Kit::new(&root);
    kit.check().unwrap();
    assert_eq!(kit.id().unwrap(), "abc");
    fs::remove_file(root.join("lib/libSDL2.a")).unwrap();
    let error = kit.check().unwrap_err().to_string();
    assert!(error.contains("lib/libSDL2.a"), "{error}");
}

#[test]
fn stamp_follows_kit_id() {
    let kit = fake_kit("kit-stamp", "1111");
    let base = kit.ancestors().nth(4).unwrap().to_path_buf();
    let root = base.join("out");
    let iso = base.join("gt4.iso");
    let runner = root.join("build").join(kit::RUNNER);
    fs::create_dir_all(runner.parent().unwrap()).unwrap();
    fs::write(&iso, "disco").unwrap();
    fs::write(&runner, "jogo").unwrap();
    let engine = Engine::Kit(kit.clone());
    Stamp::current(&engine, &iso, "SCUS-97328")
        .unwrap()
        .write(&root)
        .unwrap();
    assert_eq!(
        stamp::check(&root, &engine, &iso).unwrap(),
        Freshness::Ready
    );
    // A new app brings a kit from different sources.
    fs::write(kit.join("id"), "2222\n").unwrap();
    assert_eq!(
        stamp::check(&root, &engine, &iso).unwrap(),
        Freshness::SourcesChanged
    );
}

#[test]
fn build_ninja_compiles_every_unit_and_links() {
    let units = vec!["table.cpp".to_string(), "unit_0000.cpp".to_string()];
    let text = kit::build_ninja(&units);
    assert!(text.contains("build obj/table.o: cxx ../generated/table.cpp\n"));
    assert!(text.contains("build obj/unit_0000.o: cxx ../generated/unit_0000.cpp\n"));
    assert!(text.contains("build GT4.app/Contents/MacOS/gt4-run: link obj/table.o obj/unit_0000.o | kit/lib/"));
    assert!(text.contains("-Wl,-force_load,kit/lib/libgt4runner.a"));
    assert!(text.contains("-Ikit/include"));
    assert!(text.contains("default GT4.app/Contents/MacOS/gt4-run\n"));
}

#[test]
fn build_ninja_escapes_paths() {
    let text = kit::build_ninja(&["a b:$.cpp".to_string()]);
    assert!(
        text.contains("build obj/a$ b$:$$.o: cxx ../generated/a$ b$:$$.cpp\n"),
        "{text}"
    );
}
