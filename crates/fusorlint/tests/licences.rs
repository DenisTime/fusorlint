//! The licence files of the two crates: regular files with the same bytes as
//! the licence files of the workspace, so that every package carries them
//! and they cannot drift.

use std::path::PathBuf;

/// The workspace root, where the licence files live.
fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn neither_crate_is_published() {
    for krate in ["crates/fusorlint", "crates/fusorlint-core"] {
        let manifest = std::fs::read_to_string(workspace().join(krate).join("Cargo.toml")).unwrap();
        assert!(
            manifest.lines().any(|l| l.trim() == "publish = false"),
            "{krate}/Cargo.toml"
        );
    }
}

#[test]
fn each_crate_holds_a_copy_of_both_licence_files() {
    for krate in ["crates/fusorlint", "crates/fusorlint-core"] {
        for name in ["LICENSE-MIT", "LICENSE-APACHE"] {
            let copy = workspace().join(krate).join(name);
            let kind = std::fs::symlink_metadata(&copy).unwrap().file_type();
            assert!(kind.is_file(), "{krate}/{name} is not a regular file");
            let original = std::fs::read(workspace().join(name)).unwrap();
            assert!(!original.is_empty(), "{name}");
            assert!(
                std::fs::read(&copy).unwrap() == original,
                "{krate}/{name} differs from {name}"
            );
        }
    }
}
