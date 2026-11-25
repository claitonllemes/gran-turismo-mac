use std::path::Path;

use prep::version::Build;

#[test]
fn build_round_trips() {
    for text in ["161 a26871a", "161 a26871a dirty"] {
        assert_eq!(Build::parse(text).unwrap().to_text(), text);
    }
    assert_eq!(Build::parse("161"), None);
    assert_eq!(Build::parse("x a26871a"), None);
    assert_eq!(Build::parse("161 a26871a other"), None);
}

#[test]
fn repository_build() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    // Without git (a source tarball) there is no build to read.
    let Some(build) = Build::of_repo(&repo) else {
        return;
    };
    assert!(build.number > 0);
    assert!(!build.commit.is_empty());
    // A folder inside the repository is not a repository of its own.
    assert_eq!(Build::of_repo(&repo.join("prep")), None);
}
