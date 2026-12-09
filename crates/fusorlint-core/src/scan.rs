//! The scan of a whole tree: discovery, reading, the rules of each kind of
//! file, disable comments, rule switches and severities.

use crate::config::{Config, RuleSetting};
use crate::discover::{discover, FileKind, Skipped};
use crate::guard::bracket_depth;
use crate::ts::{self, ScriptScan};
use crate::{cfg, rules, sol, suppress, Finding, Position, Severity, Source};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::io::{self, Read};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// A file larger than this is not read.
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// A file whose brackets nest deeper than this, counted on its raw text, is
/// not parsed: the parsers and the tree walks recurse as deep as the code
/// nests.
pub const MAX_NESTING: usize = 2_000;

/// The stack of the thread that scans. It is address space set aside,
/// touched only as deep as a file really recurses.
const SCAN_STACK: usize = 256 * 1024 * 1024;

/// How much text of the files that scripts import is kept for the run.
const NEIGHBOUR_CACHE_BYTES: usize = 64 * 1024 * 1024;

const PARSE_ERROR: &str = "parse-error";

/// Scans the files below `roots` that `config` selects and returns the
/// findings, sorted by path, line, column and rule. Disable comments, rule
/// switches and the severities of `[rules]` are applied; a rule whose source
/// is an assumption, and any Solidity rule, is never raised above `warning`.
/// A file keeps at most [`MAX_FINDINGS_PER_RULE`] findings of each rule, and
/// one more that says how many were left out.
///
/// One bad file never stops the run: a file that cannot be read, that is
/// larger than [`MAX_FILE_BYTES`], whose brackets nest deeper than
/// [`MAX_NESTING`], or on which a parser panics gives one `parse-error`
/// finding of its own; so does a folder that cannot be listed, and a file
/// whose name is not UTF-8 text.
///
/// The parsers run in the calling process, on a thread with a large stack.
/// Code nests without brackets too, and a file can nest deeply enough to
/// overflow that stack, which aborts the process; a parser can also take
/// very long on some inputs. A caller that reads files it does not trust
/// should not call this: it should scan each file through a [`Scanner`] in a
/// child process that it can lose and kill, as the `fusorlint` command does.
///
/// A parser that panics is caught, but the panic hook still runs: a program
/// that calls this should set a hook that prints nothing of the panic, whose
/// message may quote the file.
pub fn scan(roots: &[PathBuf], config: &Config) -> Vec<Finding> {
    let found = discover(roots, config);
    let files = found.files.as_slice();
    // The files are scanned one after the other on one thread, whose only
    // purpose is a stack large enough for deeply nested code (the main
    // thread has 8 MiB on Linux, 1 MiB on Windows). No two files are ever
    // scanned at the same time: this is not concurrency. When that thread
    // cannot be started, the scan runs on the calling thread.
    let mut findings = std::thread::scope(|s| {
        let worker = std::thread::Builder::new()
            .name("fusorlint-scan".into())
            .stack_size(SCAN_STACK)
            .spawn_scoped(s, || scan_here(roots, config, files));
        match worker {
            Ok(handle) => handle
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            Err(_) => scan_here(roots, config, files),
        }
    });
    let switches = RuleSwitches::new(config);
    for (path, why) in &found.skipped {
        findings.extend(switches.skipped(path, *why));
    }
    sort_findings(&mut findings);
    findings
}

fn scan_here(roots: &[PathBuf], config: &Config, files: &[(PathBuf, FileKind)]) -> Vec<Finding> {
    let scanner = Scanner::new(roots, config);
    let mut found = Vec::new();
    for (path, kind) in files {
        found.extend(scanner.scan_file(path, *kind));
    }
    sort_findings(&mut found);
    found
}

/// Sorts findings as [`scan`] gives them: by path, then start, rule, end
/// and message.
pub fn sort_findings(found: &mut [Finding]) {
    found.sort_by(|a, b| {
        (&a.path, a.start, a.rule, a.end, &a.message)
            .cmp(&(&b.path, b.start, b.rule, b.end, &b.message))
    });
}

/// The scan of one file at a time, for one run over `roots` with one
/// configuration: the rule switches and severities, and the texts of the
/// files that scripts import, read once for the run.
///
/// It runs the parsers in the calling thread, which needs a large stack for
/// deeply nested code, and in the calling process, which a file can abort
/// by overflowing that stack: a caller that reads files it does not trust
/// should use it only in a child process of its own.
pub struct Scanner {
    rules: RuleSwitches,
    neighbours: Neighbours,
}

impl Scanner {
    /// The scanner of a run over `roots` with `config`.
    pub fn new(roots: &[PathBuf], config: &Config) -> Scanner {
        Scanner {
            rules: RuleSwitches::new(config),
            neighbours: Neighbours::new(roots),
        }
    }

    /// The findings of one file, as [`scan`] gives them, unsorted.
    pub fn scan_file(&self, path: &Path, kind: FileKind) -> Vec<Finding> {
        scan_file(path, kind, &self.rules, &self.neighbours)
    }
}

/// Which rules run, and at what severity, under a configuration. It reads
/// no file.
pub struct RuleSwitches {
    severity: HashMap<&'static str, Severity>,
}

impl RuleSwitches {
    /// The switches and severities of `config`.
    pub fn new(config: &Config) -> RuleSwitches {
        let mut severity = HashMap::new();
        for meta in rules() {
            let chosen = match config.rules.get(meta.id) {
                Some(RuleSetting::Off) => None,
                Some(RuleSetting::Info) => Some(Severity::Info),
                Some(RuleSetting::Warning) => Some(Severity::Warning),
                Some(RuleSetting::Error) => Some(Severity::Error),
                None => meta.default_on.then_some(meta.default),
            };
            let capped = meta.source == Source::Assumption || meta.id.starts_with("sol/");
            if let Some(s) = chosen {
                let s = if capped { s.min(Severity::Warning) } else { s };
                severity.insert(meta.id, s);
            }
        }
        RuleSwitches { severity }
    }

    /// One `parse-error` finding of the tool's own at the start of `path`,
    /// with the message and advice given, at the severity of `parse-error`:
    /// none when that rule is off.
    pub fn parse_error(&self, path: &Path, message: &str, instead: &str) -> Vec<Finding> {
        let found = own_parse_error(path, &|id| self.enabled(id), message, instead);
        self.apply(found)
    }

    /// The `parse-error` finding of a path that discovery skipped.
    pub fn skipped(&self, path: &Path, why: Skipped) -> Vec<Finding> {
        self.parse_error(path, why.message(), why.instead())
    }

    fn enabled(&self, id: &str) -> bool {
        self.severity.contains_key(id)
    }

    /// The findings of rules switched on, at their severities. A finding
    /// made below its rule's severity ([`Finding::at_most`]) keeps that as
    /// its ceiling: the severity chosen here may lower it further, never
    /// raise it.
    fn apply(&self, found: Vec<Finding>) -> Vec<Finding> {
        found
            .into_iter()
            .filter_map(|mut f| {
                let chosen = *self.severity.get(f.rule)?;
                let lowered = rules()
                    .iter()
                    .find(|m| m.id == f.rule)
                    .is_some_and(|m| f.severity < m.default);
                f.severity = if lowered {
                    chosen.min(f.severity)
                } else {
                    chosen
                };
                Some(f)
            })
            .collect()
    }
}

fn scan_file(
    path: &Path,
    kind: FileKind,
    rules: &RuleSwitches,
    neighbours: &Neighbours,
) -> Vec<Finding> {
    let enabled = |id: &str| rules.enabled(id);
    let scanned = match read_text(path) {
        Err(why) => own_parse_error(path, &enabled, &why.message(), why.instead()),
        Ok(src) if too_deep(&src) => {
            own_parse_error(path, &enabled, &nesting_message(), TOO_BIG_INSTEAD)
        }
        Ok(src) => {
            let scanned = guarded(path, &enabled, || match kind {
                FileKind::Script => {
                    let read = |p: &Path| neighbours.read(p);
                    let signal = ts::file_signal(path, &src, &read);
                    ts::analyse_script(path, &src, &signal, &enabled)
                }
                FileKind::Solidity => {
                    let s = sol::scan_solidity_with_comments(path, &src, &enabled);
                    ScriptScan {
                        findings: s.findings,
                        comment_starts: s.comment_starts,
                    }
                }
                FileKind::FoundryToml => cfg::analyse_foundry_toml(path, &src, &enabled),
                // Only the configuration rules: the script rules would
                // report its keys and its parse errors a second time.
                FileKind::HardhatConfig => cfg::analyse_hardhat_config(path, &src, &enabled),
            });
            without_disabled(&src, scanned)
        }
    };
    capped(path, rules.apply(scanned))
}

/// The most findings of one rule kept for one file.
pub const MAX_FINDINGS_PER_RULE: usize = 100;

const CAPPED_INSTEAD: &str =
    "Fix the findings shown first, or exclude the file in fusorlint.toml if it is generated.";

/// The findings of one file, at most [`MAX_FINDINGS_PER_RULE`] of each
/// rule: the first by position. A rule that has more gets one finding more,
/// at the file's first line and at the highest severity of those it stands
/// for, that says how many were left out.
fn capped(path: &Path, mut found: Vec<Finding>) -> Vec<Finding> {
    let mut count: HashMap<&'static str, usize> = HashMap::new();
    for f in &found {
        *count.entry(f.rule).or_default() += 1;
    }
    if count.values().all(|&n| n <= MAX_FINDINGS_PER_RULE) {
        return found;
    }
    sort_findings(&mut found);
    let mut seen: HashMap<&'static str, usize> = HashMap::new();
    let mut left_out: BTreeMap<&'static str, (usize, Severity)> = BTreeMap::new();
    let mut kept = Vec::new();
    for f in found {
        let n = seen.entry(f.rule).or_default();
        *n += 1;
        if *n <= MAX_FINDINGS_PER_RULE {
            kept.push(f);
        } else {
            let (more, severity) = left_out.entry(f.rule).or_insert((0, f.severity));
            *more += 1;
            *severity = (*severity).max(f.severity);
        }
    }
    let at = Position { line: 1, column: 1 };
    for (rule, (more, severity)) in left_out {
        let message = format!(
            "This file has {more} more findings of this rule; only the first \
             {MAX_FINDINGS_PER_RULE} are shown."
        );
        let mut f = Finding::new(rule, path, at, at, &message, CAPPED_INSTEAD);
        f.severity = severity;
        kept.push(f);
    }
    kept
}

/// The findings of a scan less those its disable comments switch off. A
/// `parse-error` finding stays whatever a comment says: a file that is not
/// read must not pass unseen. Only `[rules]` and `--no-rule` switch it off.
fn without_disabled(src: &str, scanned: ScriptScan) -> Vec<Finding> {
    let disabled = suppress::disabled_lines(src, &scanned.comment_starts);
    scanned
        .findings
        .into_iter()
        .filter(|f| match disabled.get(&f.start.line) {
            _ if f.rule == PARSE_ERROR => true,
            Some(ids) => !(ids.is_empty() || ids.iter().any(|id| id == f.rule)),
            None => true,
        })
        .collect()
}

/// Runs one file's scan; a panic gives one `parse-error` finding instead of
/// ending the run. The panic's message is dropped: it may quote the file.
fn guarded(
    path: &Path,
    enabled: &dyn Fn(&str) -> bool,
    scan: impl FnOnce() -> ScriptScan,
) -> ScriptScan {
    match catch_unwind(AssertUnwindSafe(scan)) {
        Ok(scanned) => scanned,
        Err(_) => ScriptScan {
            findings: own_parse_error(path, enabled, PANIC_MESSAGE, PANIC_INSTEAD),
            comment_starts: Vec::new(),
        },
    }
}

const READ_INSTEAD: &str =
    "Make the file readable as UTF-8 text, or exclude it in fusorlint.toml if it is not meant \
     to be scanned.";
const TOO_LARGE_INSTEAD: &str = "Exclude the file in fusorlint.toml, or split it.";
const TOO_BIG_INSTEAD: &str =
    "Exclude the file in fusorlint.toml if it is generated, or split it into smaller files.";
const PANIC_MESSAGE: &str = "The parser stopped on this file, so no rule ran on it.";
const PANIC_INSTEAD: &str =
    "Exclude the file in fusorlint.toml if it is not meant to be scanned; the other files are \
     still checked.";

/// Whether the brackets of `src` nest deeper than [`MAX_NESTING`].
fn too_deep(src: &str) -> bool {
    bracket_depth(src) > MAX_NESTING
}

fn nesting_message() -> String {
    format!(
        "This file nests too deeply to be read (brackets more than {MAX_NESTING} deep), so no \
         rule ran on it."
    )
}

/// One `parse-error` finding of the tool's own, at the start of the file,
/// when the rule is switched on.
fn own_parse_error(
    path: &Path,
    enabled: &dyn Fn(&str) -> bool,
    message: &str,
    instead: &str,
) -> Vec<Finding> {
    if !enabled(PARSE_ERROR) {
        return Vec::new();
    }
    let at = Position { line: 1, column: 1 };
    vec![Finding::new(PARSE_ERROR, path, at, at, message, instead)]
}

/// Why a file was not read, in the tool's own words: never the text of the
/// system's error, never anything of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unreadable {
    TooLarge,
    NotText,
    NotAFile,
    Io(io::ErrorKind),
}

impl Unreadable {
    fn message(self) -> String {
        let why = match self {
            Unreadable::TooLarge => {
                return format!(
                    "This file is larger than {} MiB, so it was skipped and no rule ran on it.",
                    MAX_FILE_BYTES / (1024 * 1024)
                )
            }
            Unreadable::NotText => "it is not UTF-8 text",
            Unreadable::NotAFile => "it is not a regular file",
            Unreadable::Io(io::ErrorKind::NotFound) => "it no longer exists",
            Unreadable::Io(io::ErrorKind::PermissionDenied) => "permission denied",
            Unreadable::Io(_) => "an input or output error",
        };
        format!("This file could not be read ({why}), so no rule ran on it.")
    }

    /// What the finding advises.
    fn instead(self) -> &'static str {
        match self {
            Unreadable::TooLarge => TOO_LARGE_INSTEAD,
            _ => READ_INSTEAD,
        }
    }
}

/// The text of a regular file of at most [`MAX_FILE_BYTES`].
fn read_text(path: &Path) -> Result<String, Unreadable> {
    let io = |e: io::Error| Unreadable::Io(e.kind());
    // Checked before opening: opening a named pipe would wait for a writer.
    if !std::fs::metadata(path).map_err(io)?.is_file() {
        return Err(Unreadable::NotAFile);
    }
    let file = std::fs::File::open(path).map_err(io)?;
    if file.metadata().map_err(io)?.len() > MAX_FILE_BYTES {
        return Err(Unreadable::TooLarge);
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(io)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(Unreadable::TooLarge);
    }
    String::from_utf8(bytes).map_err(|_| Unreadable::NotText)
}

/// Reads the files that a script's relative imports name, for its library
/// signal: only files inside the roots (after links are resolved), within
/// [`MAX_FILE_BYTES`] and [`MAX_NESTING`]; anything else counts as a file
/// that cannot be read. The texts read are kept for the run, up to
/// [`NEIGHBOUR_CACHE_BYTES`]; past that, a file is read again when asked.
struct Neighbours {
    /// The roots, resolved. A file given as a root stands for its folder,
    /// so that the files beside it give their signal.
    roots: Vec<PathBuf>,
    cache: RefCell<HashMap<PathBuf, Option<Rc<str>>>>,
    kept: Cell<usize>,
}

impl Neighbours {
    fn new(roots: &[PathBuf]) -> Neighbours {
        let roots = roots
            .iter()
            .filter_map(|r| {
                let real = r.canonicalize().ok()?;
                if real.is_file() {
                    real.parent().map(Path::to_path_buf)
                } else {
                    Some(real)
                }
            })
            .collect();
        Neighbours {
            roots,
            cache: RefCell::new(HashMap::new()),
            kept: Cell::new(0),
        }
    }

    fn read(&self, path: &Path) -> Option<String> {
        let real = path.canonicalize().ok()?;
        if !self.roots.iter().any(|r| real.starts_with(r)) {
            return None;
        }
        if let Some(known) = self.cache.borrow().get(&real) {
            return known.as_deref().map(str::to_owned);
        }
        let text: Option<Rc<str>> = read_text(&real).ok().filter(|t| !too_deep(t)).map(Rc::from);
        let size = text.as_ref().map_or(0, |t| t.len());
        if self.kept.get() + size <= NEIGHBOUR_CACHE_BYTES {
            self.kept.set(self.kept.get() + size);
            self.cache.borrow_mut().insert(real, text.clone());
        }
        text.as_deref().map(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nesting_deeper_than_the_limit_is_refused_with_its_message() {
        let at_limit = "[".repeat(MAX_NESTING) + &"]".repeat(MAX_NESTING);
        assert!(!too_deep(&at_limit));
        assert!(too_deep(&format!("[{at_limit}]")));
        assert_eq!(
            nesting_message(),
            "This file nests too deeply to be read (brackets more than 2000 deep), so no rule \
             ran on it."
        );
    }

    #[test]
    fn a_panic_gives_one_parse_error_without_its_message() {
        let path = Path::new("a.ts");
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let scanned = guarded(path, &|_| true, || {
            panic!("fk_canary0000000000.AbCdEfGh12345678")
        });
        std::panic::set_hook(previous);
        assert_eq!(scanned.findings.len(), 1);
        let f = &scanned.findings[0];
        assert_eq!(f.rule, "parse-error");
        assert_eq!(f.message, PANIC_MESSAGE);
        assert!(!format!("{f:?}").contains("AbCdEfGh"));
        let none = guarded(path, &|id| id != "parse-error", || panic!("x"));
        assert!(none.findings.is_empty());
    }

    #[test]
    fn the_messages_of_the_tool_are_its_own() {
        for why in [
            Unreadable::TooLarge,
            Unreadable::NotText,
            Unreadable::NotAFile,
            Unreadable::Io(io::ErrorKind::NotFound),
            Unreadable::Io(io::ErrorKind::PermissionDenied),
            Unreadable::Io(io::ErrorKind::Other),
        ] {
            let m = why.message();
            assert!(m.starts_with("This file "), "{m}");
            let lower = m.to_lowercase();
            for claim in crate::rules::SERVICE_CLAIMS {
                assert!(!lower.contains(claim), "{m}");
            }
        }
    }

    #[test]
    fn a_vanished_file_is_reported_as_gone() {
        let d = tempfile::tempdir().unwrap();
        let gone = d.path().join("gone.ts");
        assert_eq!(
            read_text(&gone),
            Err(Unreadable::Io(io::ErrorKind::NotFound))
        );
        assert!(Unreadable::Io(io::ErrorKind::NotFound)
            .message()
            .contains("no longer exists"));
    }

    #[test]
    fn a_folder_is_not_read_as_a_file() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(read_text(d.path()), Err(Unreadable::NotAFile));
    }

    #[test]
    fn neighbour_texts_are_read_once() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("client.ts");
        std::fs::write(&p, "export const a = 1;\n").unwrap();
        let n = Neighbours::new(&[d.path().to_path_buf()]);
        assert_eq!(n.read(&p).as_deref(), Some("export const a = 1;\n"));
        std::fs::write(&p, "changed").unwrap();
        assert_eq!(n.read(&p).as_deref(), Some("export const a = 1;\n"));
        assert_eq!(n.kept.get(), 20);
    }
}
