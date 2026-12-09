//! Which files are scanned.

use crate::config::Config;
use globset::{Glob, GlobSet, GlobSetBuilder};
use ignore::WalkBuilder;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FileKind {
    Script,
    Solidity,
    FoundryToml,
    HardhatConfig,
}

/// What a walk of the roots found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Discovery {
    /// The files to scan, sorted by path, each once.
    pub files: Vec<(PathBuf, FileKind)>,
    /// What could not be scanned, and why, sorted by path, each once.
    pub skipped: Vec<(PathBuf, Skipped)>,
}

/// Why a path below the roots was not scanned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Skipped {
    /// A folder whose content could not be listed.
    Unlisted,
    /// A file that would be scanned, but whose name is not UTF-8 text.
    NameNotText,
    /// A folder whose `.gitignore` or `.ignore` is not a regular file of at
    /// most [`MAX_IGNORE_BYTES`]: it is not entered.
    IgnoreFile,
}

impl Skipped {
    /// What the `parse-error` finding of this path says.
    pub fn message(self) -> &'static str {
        match self {
            Skipped::Unlisted => {
                "This folder could not be listed, so the files in it were not scanned."
            }
            Skipped::NameNotText => {
                "This file's name is not UTF-8 text, so it was not read and no rule ran on it."
            }
            Skipped::IgnoreFile => {
                "This folder holds a .gitignore or .ignore that is not a regular file of at most \
                 1 MiB, so the folder was not entered and the files in it were not scanned."
            }
        }
    }

    /// What the finding advises.
    pub fn instead(self) -> &'static str {
        match self {
            Skipped::Unlisted => {
                "Make the folder readable, or exclude it in fusorlint.toml if it is not meant to \
                 be scanned."
            }
            Skipped::NameNotText => {
                "Rename the file in UTF-8, or exclude its folder in fusorlint.toml if it is not \
                 meant to be scanned."
            }
            Skipped::IgnoreFile => {
                "Make the ignore file a regular file of at most 1 MiB, or exclude the folder in \
                 fusorlint.toml if it is not meant to be scanned."
            }
        }
    }
}

/// The largest ignore file that the walk reads.
pub const MAX_IGNORE_BYTES: u64 = 1024 * 1024;

/// The ignore files of a folder that the walk reads, the later taking
/// precedence.
const IGNORE_FILES: [&str; 2] = [".gitignore", ".ignore"];

/// The first ignore file of `dir` that exists but is not a regular file of
/// at most [`MAX_IGNORE_BYTES`], a link counting as not one: the walk must
/// not enter `dir`, since it would open that file, and opening a named pipe
/// waits for a writer and a device may never end. A file that cannot be
/// looked at counts as missing, as it does for the walk.
pub fn unreadable_ignore_file(dir: &Path) -> Option<&'static str> {
    IGNORE_FILES
        .into_iter()
        .find(|name| match std::fs::symlink_metadata(dir.join(name)) {
            Ok(m) => !m.is_file() || m.len() > MAX_IGNORE_BYTES,
            Err(_) => false,
        })
}

const SKIPPED_DIRS: [&str; 5] = ["node_modules", "out", "cache", "artifacts", "dist"];
const TEST_DIRS: [&str; 3] = ["test", "tests", "__tests__"];
const SCRIPT_EXTS: [&str; 8] = ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];

/// The kind of a file by its name, if it is one that is scanned.
fn kind_of_name(name: &str) -> Option<FileKind> {
    if name == "foundry.toml" {
        return Some(FileKind::FoundryToml);
    }
    if let Some(ext) = name.strip_prefix("hardhat.config.") {
        return SCRIPT_EXTS
            .contains(&ext)
            .then_some(FileKind::HardhatConfig);
    }
    // As `Path::extension`: a name that starts with its only dot has none.
    let (stem, ext) = name.rsplit_once('.')?;
    if stem.is_empty() {
        None
    } else if ext == "sol" {
        Some(FileKind::Solidity)
    } else if SCRIPT_EXTS.contains(&ext) {
        Some(FileKind::Script)
    } else {
        None
    }
}

/// The kind of the file at `path`, if it is one that is scanned, and
/// whether its name is UTF-8 text. A name that is not is told by the text
/// that remains when its stray bytes are replaced.
fn kind_of(path: &Path) -> Option<(FileKind, bool)> {
    let name = path.file_name()?;
    match name.to_str() {
        Some(name) => kind_of_name(name).map(|k| (k, true)),
        None => kind_of_name(&name.to_string_lossy()).map(|k| (k, false)),
    }
}

fn is_test_file(name: &str) -> bool {
    let stem_parts: Vec<&str> = name.split('.').collect();
    name.ends_with(".t.sol")
        || stem_parts.len() > 2
            && (stem_parts[stem_parts.len() - 2] == "test"
                || stem_parts[stem_parts.len() - 2] == "spec")
}

/// Whether a folder given to scan is a test folder itself (`test`,
/// `tests/`, `.` inside `__tests__`): then it is scanned whole, its test
/// files and folders included. A folder that only lies inside a test folder
/// is not one.
fn is_test_root(root: &Path) -> bool {
    let name = match root.file_name() {
        Some(name) => Some(name.to_owned()),
        // `.` and `..` name the folder they resolve to.
        None => root
            .canonicalize()
            .ok()
            .and_then(|p| p.file_name().map(ToOwned::to_owned)),
    };
    name.and_then(|n| n.to_str().map(|n| TEST_DIRS.contains(&n)))
        .unwrap_or(false)
}

/// Why a list of path patterns does not compile, without the patterns'
/// text: the place of the bad pattern in the list (`None` when the list
/// fails as a whole) and the reason in the tool's own words, when known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PatternError {
    pub index: Option<usize>,
    pub reason: Option<&'static str>,
}

/// The glob library's reason, in the tool's own words. Kinds whose text
/// could hold the pattern (a regex error) give none.
fn reason(kind: &globset::ErrorKind) -> Option<&'static str> {
    use globset::ErrorKind as K;
    match kind {
        K::InvalidRecursive => Some("** must be a whole path component"),
        K::UnclosedClass => Some("a character class is not closed"),
        K::InvalidRange(..) => Some("a character range runs backwards"),
        K::UnopenedAlternates => Some("a } has no { before it"),
        K::UnclosedAlternates => Some("a { is not closed"),
        K::NestedAlternates | K::TooManyNestedAlternates => {
            Some("{ } groups are nested too deeply")
        }
        K::DanglingEscape => Some("the pattern ends in a backslash"),
        _ => None,
    }
}

/// Compiles path patterns. A bare folder name such as `src` also covers its
/// content. On failure, says which pattern of the list is not a valid glob.
pub(crate) fn compile_patterns(patterns: &[String]) -> Result<GlobSet, PatternError> {
    let mut b = GlobSetBuilder::new();
    for (index, p) in patterns.iter().enumerate() {
        let trimmed = p.trim_start_matches("./");
        for candidate in [
            trimmed.to_string(),
            format!("{}/**", trimmed.trim_end_matches('/')),
        ] {
            let glob = Glob::new(&candidate).map_err(|e| PatternError {
                index: Some(index),
                reason: reason(e.kind()),
            })?;
            b.add(glob);
        }
    }
    b.build().map_err(|e| PatternError {
        index: None,
        reason: reason(e.kind()),
    })
}

fn rel_str(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// The path a walk error names, if any.
fn error_path(e: &ignore::Error) -> Option<&Path> {
    use ignore::Error as E;
    match e {
        E::WithPath { path, .. } => Some(path),
        E::WithDepth { err, .. } | E::WithLineNumber { err, .. } => error_path(err),
        E::Partial(errs) => errs.iter().find_map(error_path),
        E::Loop { child, .. } => Some(child),
        _ => None,
    }
}

/// The paths found so far. With more than one root, a path reached through
/// two of them, under two spellings, counts once, under the first.
struct Gathered {
    overlap: bool,
    seen: HashSet<PathBuf>,
    found: Discovery,
}

impl Gathered {
    /// Whether `path` is met for the first time.
    fn first(&mut self, path: &Path) -> bool {
        if !self.overlap {
            return true;
        }
        let key = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        self.seen.insert(key)
    }

    fn file(&mut self, path: PathBuf) {
        let Some((kind, text)) = kind_of(&path) else {
            return;
        };
        if !self.first(&path) {
            return;
        }
        if text {
            self.found.files.push((path, kind));
        } else {
            self.found.skipped.push((path, Skipped::NameNotText));
        }
    }

    fn skip(&mut self, path: PathBuf, why: Skipped) {
        if self.first(&path) {
            self.found.skipped.push((path, why));
        }
    }
}

/// Walks the roots and returns the files to scan, and what could not be
/// scanned: a folder that could not be listed or whose ignore file is not a
/// regular file of at most [`MAX_IGNORE_BYTES`], and a file that would be
/// scanned but whose name is not UTF-8 text.
///
/// Hidden files and folders are skipped, and the `.gitignore` and `.ignore`
/// files inside the roots are honoured (no git repository is needed). No
/// other ignore file is read: not those of the folders above a root, not
/// `.git/info/exclude`, not the user's global one. Links are not followed.
/// `node_modules`, `out`, `cache`, `artifacts` and `dist` are skipped at any
/// depth; `lib` only where its parent folder holds a `foundry.toml`. Test
/// code is skipped unless `include_tests` is set, or the root is a test
/// folder itself. A file reached through two roots is listed once, under
/// the spelling of the first.
///
/// Panics if `include` or `exclude` holds an invalid pattern; `load_config`
/// refuses such patterns, so a loaded configuration never does.
pub fn discover(roots: &[PathBuf], config: &Config) -> Discovery {
    let include = compile_patterns(&config.include).expect("invalid include pattern");
    let exclude = compile_patterns(&config.exclude).expect("invalid exclude pattern");
    let mut gathered = Gathered {
        overlap: roots.len() > 1,
        seen: HashSet::new(),
        found: Discovery::default(),
    };
    // Folders not entered for their ignore files, found by the filter.
    let refused: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    for root in roots {
        if root.is_file() {
            gathered.file(root.clone());
            continue;
        }
        if root.is_dir() && unreadable_ignore_file(root).is_some() {
            gathered.skip(root.clone(), Skipped::IgnoreFile);
            continue;
        }
        let base = root.clone();
        let include_tests = config.include_tests || is_test_root(root);
        let exclude_for_walk = exclude.clone();
        let refused_by_walk = Arc::clone(&refused);
        // The ignore files are read as custom ones, which the walk reads in
        // the folders it enters only. Read as git's, they would be read in
        // every folder above the root too.
        let walker = WalkBuilder::new(root)
            .require_git(false)
            .ignore(false)
            .git_ignore(false)
            .git_global(false)
            .git_exclude(false)
            .parents(false)
            .add_custom_ignore_filename(IGNORE_FILES[0])
            .add_custom_ignore_filename(IGNORE_FILES[1])
            .filter_entry(move |e| {
                if e.depth() == 0 {
                    return true;
                }
                let rel = rel_str(e.path(), &base);
                if exclude_for_walk.is_match(&rel) {
                    return false;
                }
                let name = e.file_name().to_string_lossy();
                if e.file_type().is_some_and(|t| t.is_dir()) {
                    let foundry_lib = name == "lib"
                        && e.path()
                            .parent()
                            .is_some_and(|p| p.join("foundry.toml").is_file());
                    let skipped = foundry_lib
                        || SKIPPED_DIRS.contains(&name.as_ref())
                        || (!include_tests && TEST_DIRS.contains(&name.as_ref()));
                    if skipped {
                        return false;
                    }
                    if unreadable_ignore_file(e.path()).is_some() {
                        refused_by_walk
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .push(e.path().to_path_buf());
                        return false;
                    }
                    true
                } else {
                    include_tests || !is_test_file(&name)
                }
            })
            .build();
        for entry in walker {
            let entry = match entry {
                Ok(entry) => entry,
                // A folder that could not be listed, or an entry that could
                // not be read: never passed over in silence.
                Err(e) => {
                    let path = error_path(&e).map_or_else(|| root.clone(), Path::to_path_buf);
                    gathered.skip(path, Skipped::Unlisted);
                    continue;
                }
            };
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            if !config.include.is_empty() && !include.is_match(rel_str(entry.path(), root)) {
                continue;
            }
            gathered.file(entry.into_path());
        }
        let walked = std::mem::take(&mut *refused.lock().unwrap_or_else(|e| e.into_inner()));
        for folder in walked {
            gathered.skip(folder, Skipped::IgnoreFile);
        }
    }
    let mut found = gathered.found;
    found.files.sort();
    found.skipped.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    fn touch(root: &Path, rel: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, "x").unwrap();
    }

    fn names(root: &Path, cfg: &Config) -> Vec<String> {
        discover(&[root.to_path_buf()], cfg)
            .files
            .into_iter()
            .map(|(p, _)| {
                p.strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect()
    }

    #[test]
    fn finds_the_listed_extensions_sorted_with_kinds() {
        let d = tempfile::tempdir().unwrap();
        for f in [
            "a.ts",
            "b.tsx",
            "c.mts",
            "d.cts",
            "e.js",
            "f.jsx",
            "g.mjs",
            "h.cjs",
            "i.sol",
            "foundry.toml",
            "hardhat.config.ts",
            "hardhat.config.js",
            "readme.md",
            "x.json",
            "src/z.ts",
        ] {
            touch(d.path(), f);
        }
        let got = names(d.path(), &Config::default());
        assert_eq!(
            got,
            [
                "a.ts",
                "b.tsx",
                "c.mts",
                "d.cts",
                "e.js",
                "f.jsx",
                "foundry.toml",
                "g.mjs",
                "h.cjs",
                "hardhat.config.js",
                "hardhat.config.ts",
                "i.sol",
                "src/z.ts"
            ]
        );
        let kinds: Vec<_> = discover(&[d.path().to_path_buf()], &Config::default())
            .files
            .into_iter()
            .map(|(p, k)| (p.file_name().unwrap().to_string_lossy().into_owned(), k))
            .collect();
        assert!(kinds.contains(&("i.sol".into(), FileKind::Solidity)));
        assert!(kinds.contains(&("foundry.toml".into(), FileKind::FoundryToml)));
        assert!(kinds.contains(&("hardhat.config.ts".into(), FileKind::HardhatConfig)));
        assert!(kinds.contains(&("a.ts".into(), FileKind::Script)));
    }

    #[test]
    fn always_skipped_folders_without_gitignore() {
        let d = tempfile::tempdir().unwrap();
        for dir in ["node_modules", "out", "cache", "artifacts", "dist"] {
            touch(d.path(), &format!("{dir}/a.ts"));
            touch(d.path(), &format!("pkg/{dir}/b.sol"));
        }
        touch(d.path(), "keep.ts");
        assert_eq!(names(d.path(), &Config::default()), ["keep.ts"]);
    }

    #[test]
    fn gitignore_is_honoured() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join(".gitignore"), "generated/\n*.gen.ts\n").unwrap();
        touch(d.path(), "generated/a.ts");
        touch(d.path(), "b.gen.ts");
        touch(d.path(), "keep.ts");
        assert_eq!(names(d.path(), &Config::default()), ["keep.ts"]);
    }

    #[test]
    fn tests_are_skipped_unless_included() {
        let d = tempfile::tempdir().unwrap();
        for f in [
            "test/a.ts",
            "tests/b.ts",
            "src/__tests__/c.ts",
            "d.test.ts",
            "e.spec.js",
            "F.t.sol",
            "keep.ts",
            "keep.sol",
        ] {
            touch(d.path(), f);
        }
        assert_eq!(names(d.path(), &Config::default()), ["keep.sol", "keep.ts"]);
        let cfg = Config {
            include_tests: true,
            ..Config::default()
        };
        assert_eq!(names(d.path(), &cfg).len(), 8);
    }

    #[test]
    fn a_test_folder_given_as_a_root_is_scanned_whole() {
        let d = tempfile::tempdir().unwrap();
        for f in [
            "tests/a.test.ts",
            "tests/B.t.sol",
            "tests/unit/c.ts",
            "tests/__tests__/d.ts",
            "tests/e.ts",
            "src/f.test.ts",
        ] {
            touch(d.path(), f);
        }
        let root = d.path().join("tests");
        let got = discover(std::slice::from_ref(&root), &Config::default());
        assert_eq!(got.files.len(), 5, "{got:?}");
        // Written with a trailing `.` the folder is the same.
        let got = discover(&[root.join(".")], &Config::default());
        assert_eq!(got.files.len(), 5, "{got:?}");
        // A folder that only lies above or beside a test folder is not.
        assert_eq!(names(d.path(), &Config::default()), Vec::<String>::new());
        let got = discover(&[root.join("unit")], &Config::default());
        assert_eq!(got.files.len(), 1, "{got:?}");
    }

    #[test]
    fn exclude_removes_a_folder() {
        let d = tempfile::tempdir().unwrap();
        touch(d.path(), "packages/mainnet/a.ts");
        touch(d.path(), "packages/mainnet/deep/b.sol");
        touch(d.path(), "packages/fusion/c.ts");
        let cfg = Config {
            exclude: vec!["packages/mainnet/**".into()],
            ..Config::default()
        };
        assert_eq!(names(d.path(), &cfg), ["packages/fusion/c.ts"]);
    }

    #[test]
    fn include_limits_the_scan() {
        let d = tempfile::tempdir().unwrap();
        touch(d.path(), "src/a.ts");
        touch(d.path(), "other/b.ts");
        let cfg = Config {
            include: vec!["src/**".into()],
            ..Config::default()
        };
        assert_eq!(names(d.path(), &cfg), ["src/a.ts"]);
    }

    #[test]
    fn a_file_root_is_scanned_directly() {
        let d = tempfile::tempdir().unwrap();
        touch(d.path(), "a.ts");
        let got = discover(&[d.path().join("a.ts")], &Config::default());
        assert_eq!(got.files.len(), 1);
    }

    #[test]
    fn lib_is_skipped_only_beside_foundry_toml() {
        let d = tempfile::tempdir().unwrap();
        touch(d.path(), "web/src/lib/util.ts");
        touch(d.path(), "web/keep.ts");
        touch(d.path(), "sc/foundry.toml");
        touch(d.path(), "sc/lib/forge-std/src/Test.sol");
        touch(d.path(), "sc/src/lib/Own.sol");
        assert_eq!(
            names(d.path(), &Config::default()),
            [
                "sc/foundry.toml",
                "sc/src/lib/Own.sol",
                "web/keep.ts",
                "web/src/lib/util.ts"
            ]
        );
    }

    #[test]
    fn hardhat_config_needs_a_script_extension() {
        let d = tempfile::tempdir().unwrap();
        touch(d.path(), "hardhat.config.ts");
        touch(d.path(), "hardhat.config.json");
        touch(d.path(), "hardhat.config.md");
        assert_eq!(names(d.path(), &Config::default()), ["hardhat.config.ts"]);
    }

    #[test]
    fn hidden_files_are_skipped() {
        let d = tempfile::tempdir().unwrap();
        touch(d.path(), ".hidden/a.ts");
        touch(d.path(), ".b.ts");
        touch(d.path(), "keep.ts");
        assert_eq!(names(d.path(), &Config::default()), ["keep.ts"]);
    }

    #[test]
    fn overlapping_roots_give_each_file_once_with_the_first_spelling() {
        let d = tempfile::tempdir().unwrap();
        touch(d.path(), "cli/err/a.ts");
        touch(d.path(), "cli/err/b.sol");
        touch(d.path(), "cli/c.ts");
        let first = d.path().join("cli/err");
        let second = d.path().join("cli/./err");
        let third = d.path().join("cli");
        let found = discover(&[first.clone(), second, third.clone()], &Config::default());
        let paths: Vec<PathBuf> = found.files.into_iter().map(|(p, _)| p).collect();
        assert_eq!(
            paths,
            [third.join("c.ts"), first.join("a.ts"), first.join("b.sol")]
        );
        assert!(found.skipped.is_empty());
        // A file given as a root, and again through its folder.
        let found = discover(&[first.join("a.ts"), first.clone()], &Config::default());
        let paths: Vec<PathBuf> = found.files.into_iter().map(|(p, _)| p).collect();
        assert_eq!(paths, [first.join("a.ts"), first.join("b.sol")]);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_listed_is_reported() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        touch(d.path(), "keep.ts");
        touch(d.path(), "locked/inside.ts");
        let locked = d.path().join("locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let readable = fs::read_dir(&locked).is_ok();
        let found = discover(&[d.path().to_path_buf()], &Config::default());
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        if readable {
            // Running as a user that reads everything: nothing to check.
            return;
        }
        assert_eq!(found.files, [(d.path().join("keep.ts"), FileKind::Script)]);
        assert_eq!(found.skipped, [(locked, Skipped::Unlisted)]);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_whose_name_is_not_utf8_is_reported_when_it_would_be_scanned() {
        use std::os::unix::ffi::OsStrExt;
        let d = tempfile::tempdir().unwrap();
        let name = |bytes: &[u8]| d.path().join(std::ffi::OsStr::from_bytes(bytes));
        if fs::write(name(b"a\xff.ts"), "x").is_err() {
            // The file system refuses such names.
            return;
        }
        fs::write(name(b"b\xff.png"), "x").unwrap();
        fs::write(name(b"\xfe"), "x").unwrap();
        touch(d.path(), "keep.sol");
        let found = discover(&[d.path().to_path_buf()], &Config::default());
        assert_eq!(
            found.files,
            [(d.path().join("keep.sol"), FileKind::Solidity)]
        );
        assert_eq!(found.skipped, [(name(b"a\xff.ts"), Skipped::NameNotText)]);
        // Given as a root, the same.
        let found = discover(&[name(b"a\xff.ts")], &Config::default());
        assert!(found.files.is_empty());
        assert_eq!(found.skipped, [(name(b"a\xff.ts"), Skipped::NameNotText)]);
    }

    /// The discovery of `roots`, on a thread of its own and given ten
    /// seconds at most.
    #[cfg(unix)]
    fn discover_within_ten_seconds(roots: &[PathBuf]) -> Discovery {
        let roots = roots.to_vec();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(discover(&roots, &Config::default()));
        });
        rx.recv_timeout(std::time::Duration::from_secs(10))
            .expect("did not finish within ten seconds")
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_whose_ignore_file_is_not_a_regular_file_is_not_entered() {
        for name in [".gitignore", ".ignore"] {
            let d = tempfile::tempdir().unwrap();
            touch(d.path(), "keep.ts");
            touch(d.path(), "sub/inside.ts");
            touch(d.path(), "other/b.ts");
            if !crate::config::tests::make_fifo(&d.path().join("sub").join(name)) {
                return;
            }
            let found = discover_within_ten_seconds(&[d.path().to_path_buf()]);
            let files: Vec<PathBuf> = found.files.into_iter().map(|(p, _)| p).collect();
            assert_eq!(
                files,
                [d.path().join("keep.ts"), d.path().join("other/b.ts")],
                "{name}"
            );
            assert_eq!(
                found.skipped,
                [(d.path().join("sub"), Skipped::IgnoreFile)],
                "{name}"
            );
            // Given as a root, the folder is not entered either.
            let found = discover_within_ten_seconds(&[d.path().join("sub")]);
            assert!(found.files.is_empty(), "{name}");
            assert_eq!(
                found.skipped,
                [(d.path().join("sub"), Skipped::IgnoreFile)],
                "{name}"
            );
        }
    }

    #[test]
    fn an_ignore_file_larger_than_a_mebibyte_keeps_its_folder_out() {
        let d = tempfile::tempdir().unwrap();
        touch(d.path(), "keep.ts");
        touch(d.path(), "big/inside.ts");
        let comment = format!("# {}\n", "x".repeat(1024 * 1024));
        fs::write(d.path().join("big/.gitignore"), comment).unwrap();
        let found = discover(&[d.path().to_path_buf()], &Config::default());
        assert_eq!(found.files, [(d.path().join("keep.ts"), FileKind::Script)]);
        assert_eq!(found.skipped, [(d.path().join("big"), Skipped::IgnoreFile)]);
    }

    #[cfg(unix)]
    #[test]
    fn ignore_files_above_the_roots_are_not_read() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join(".gitignore"), "*.ts\n").unwrap();
        fs::write(d.path().join(".ignore"), "*.sol\n").unwrap();
        touch(d.path(), "root/a.ts");
        touch(d.path(), "root/b.sol");
        let found = discover(&[d.path().join("root")], &Config::default());
        assert_eq!(found.files.len(), 2, "{found:?}");
        // A named pipe above the root is never opened.
        let pipes = tempfile::tempdir().unwrap();
        touch(pipes.path(), "root/a.ts");
        if !crate::config::tests::make_fifo(&pipes.path().join(".gitignore"))
            || !crate::config::tests::make_fifo(&pipes.path().join(".ignore"))
        {
            return;
        }
        let found = discover_within_ten_seconds(&[pipes.path().join("root")]);
        assert_eq!(found.files.len(), 1, "{found:?}");
        assert!(found.skipped.is_empty(), "{found:?}");
    }

    #[test]
    fn an_ignore_file_beside_another_takes_precedence_over_the_gitignore() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join(".gitignore"), "*.gen.ts\nlogs/\n").unwrap();
        fs::write(d.path().join(".ignore"), "!keep.gen.ts\n").unwrap();
        touch(d.path(), "keep.gen.ts");
        touch(d.path(), "drop.gen.ts");
        touch(d.path(), "logs/a.ts");
        touch(d.path(), "sub/c.ts");
        fs::write(d.path().join("sub/.ignore"), "c.ts\n").unwrap();
        assert_eq!(names(d.path(), &Config::default()), ["keep.gen.ts"]);
    }

    #[test]
    fn the_messages_of_what_is_skipped_are_the_tool_s_own() {
        for why in [Skipped::Unlisted, Skipped::NameNotText, Skipped::IgnoreFile] {
            let m = why.message();
            assert!(m.starts_with("This "), "{m}");
            let lower = format!("{m} {}", why.instead()).to_lowercase();
            for claim in crate::rules::SERVICE_CLAIMS {
                assert!(!lower.contains(claim), "{m}");
            }
        }
    }
}
