//! The scan in a child process, so that no file can end the run.
//!
//! A parser recurses as deep as the code nests, and a file can nest deeper
//! than any stack: the overflow aborts the process, and cannot be caught.
//! So the command starts one worker, itself with the hidden subcommand
//! `__scan-worker`, and hands it the files one at a time. When the worker
//! dies on a file, or takes longer than the time limit and is killed, that
//! file gets one `parse-error` finding of the tool's own, a new worker
//! starts, and the run goes on with the next file, however often that
//! happens. The parent never parses a source file and never reads one:
//! the worker reads each file, and the files that scripts import.
//!
//! A new worker first says it is ready, before it reads a file. One that
//! ends or stays silent before that has failed to start, whatever the
//! files: the parent tries once more, and when the second try fails too
//! the run stops and shows no findings, since a result with none would look
//! clean. A worker that ends after it said it is ready ends on a file, and
//! costs that file only.
//!
//! The protocol is one line of JSON each way:
//!
//! 1. The parent sends the setup, `{"roots": [...], "config": {...}}`; the
//!    worker reads it, makes its scanner on its scanning thread and answers
//!    `{"ready": <protocol>, "version": <package version>}` before it reads
//!    a file. The parent waits for that line for at most 10 seconds; a
//!    worker of another protocol or version, such as a binary replaced
//!    during the run, has failed to start.
//! 2. For each file the parent sends `{"path": ..., "kind": ...}`; the
//!    worker scans it and answers `{"findings": [...]}`.
//! 3. The parent closes the worker's input; the worker exits.
//!
//! Paths cross as the bytes the system names them by, in hexadecimal, so
//! that any path the parent found the worker can open. Findings come back
//! as data, and the parent makes each again through `Finding::new`, which
//! redacts, as for any finding: nothing the worker writes is shown as it
//! is, and its standard error is discarded.

use crate::debug_settings;
use fusorlint_core::config::Config;
use fusorlint_core::discover::{discover, FileKind};
use fusorlint_core::{rules, sort_findings, Finding, Position, RuleSwitches, Scanner, Severity};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// The name of the hidden subcommand that runs a worker: one that no folder
/// given to scan is likely to have.
pub const SUBCOMMAND: &str = "__scan-worker";

/// The protocol's version, which the worker gives when it is ready.
const PROTOCOL: u32 = 1;

/// The stack of the thread that scans in the worker. It is address space
/// set aside, touched only as deep as a file really recurses.
const WORKER_STACK: usize = 256 * 1024 * 1024;

/// The longest line read from a worker. A worker sends at most 101
/// findings of each rule for a file, far less than this; a line longer than
/// this counts as a worker that failed.
const MAX_LINE: u64 = 16 * 1024 * 1024;

/// How long a worker whose input is closed may take to exit before it is
/// killed.
const EXIT_WAIT: Duration = Duration::from_secs(2);

/// The wall time one file may take in the worker. Past it the worker is
/// killed. A shorter limit a test sets bounds [`READY_TIME_LIMIT`] too.
const FILE_TIME_LIMIT: Duration = Duration::from_secs(20);

/// How long a new worker may take to say it is ready. Past it, it has
/// failed to start, and is killed.
const READY_TIME_LIMIT: Duration = Duration::from_secs(10);

/// How many times in a row a worker is started before the run stops.
const START_TRIES: usize = 2;

const ENDED_MESSAGE: &str = "The parsers could not read this file (it nests too deeply or is \
                             damaged), so no rule ran on it.";
const SLOW_MESSAGE: &str = "This file took too long to read, so it was stopped and no rule ran \
                            on it.";
const ENDED_INSTEAD: &str = "Exclude the file in fusorlint.toml if it is generated or not meant \
                             to be scanned; the other files are still checked.";

// The worker.

#[derive(Serialize, Deserialize)]
struct Setup {
    roots: Vec<String>,
    config: Config,
}

#[derive(Serialize, Deserialize)]
struct Ready {
    ready: u32,
    /// The package version of the worker, which must be the parent's.
    version: String,
}

/// The package version of this program.
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Serialize, Deserialize)]
struct Request {
    path: String,
    kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Script,
    Solidity,
    Foundry,
    Hardhat,
}

impl From<FileKind> for Kind {
    fn from(kind: FileKind) -> Kind {
        match kind {
            FileKind::Script => Kind::Script,
            FileKind::Solidity => Kind::Solidity,
            FileKind::FoundryToml => Kind::Foundry,
            FileKind::HardhatConfig => Kind::Hardhat,
        }
    }
}

impl From<Kind> for FileKind {
    fn from(kind: Kind) -> FileKind {
        match kind {
            Kind::Script => FileKind::Script,
            Kind::Solidity => FileKind::Solidity,
            Kind::Foundry => FileKind::FoundryToml,
            Kind::Hardhat => FileKind::HardhatConfig,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Reply {
    findings: Vec<Found>,
}

/// One finding as it crosses: its path is the file asked about, and its
/// source is the rule's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Found {
    rule: String,
    severity: Level,
    start: [u32; 2],
    end: [u32; 2],
    message: String,
    instead: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Level {
    Info,
    Warning,
    Error,
}

impl Found {
    fn of(f: &Finding) -> Found {
        Found {
            rule: f.rule.to_string(),
            severity: match f.severity {
                Severity::Info => Level::Info,
                Severity::Warning => Level::Warning,
                Severity::Error => Level::Error,
            },
            start: [f.start.line, f.start.column],
            end: [f.end.line, f.end.column],
            message: f.message.clone(),
            instead: f.instead.clone(),
        }
    }

    /// The finding again, for `path`; `None` for a rule this tool does not
    /// have.
    fn finding(&self, path: &Path) -> Option<Finding> {
        rules().iter().find(|r| r.id == self.rule)?;
        let at = |[line, column]: [u32; 2]| Position { line, column };
        let mut f = Finding::new(
            &self.rule,
            path,
            at(self.start),
            at(self.end),
            &self.message,
            &self.instead,
        );
        f.severity = match self.severity {
            Level::Info => Severity::Info,
            Level::Warning => Severity::Warning,
            Level::Error => Severity::Error,
        };
        Some(f)
    }
}

/// Runs a worker on standard input and output; returns its exit code.
pub fn serve() -> u8 {
    let stack = debug_settings::worker_stack().unwrap_or(WORKER_STACK);
    // The thread is for its stack only: the files are scanned one at a time.
    match thread::Builder::new()
        .name("fusorlint-scan".into())
        .stack_size(stack)
        .spawn(serve_here)
    {
        Ok(handle) => handle.join().unwrap_or(1),
        // Without a thread of its own the worker scans on its main thread,
        // with the same limits: a file too deep for it ends the worker,
        // which the parent reports.
        Err(_) => serve_here(),
    }
}

fn serve_here() -> u8 {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut line = String::new();
    if !matches!(input.read_line(&mut line), Ok(n) if n > 0) {
        return 1;
    }
    let Ok(setup) = serde_json::from_str::<Setup>(&line) else {
        return 1;
    };
    let Some(roots) = setup
        .roots
        .iter()
        .map(|r| path_from_wire(r))
        .collect::<Option<Vec<PathBuf>>>()
    else {
        return 1;
    };
    let scanner = Scanner::new(&roots, &setup.config);
    let ready = Ready {
        ready: PROTOCOL,
        version: VERSION.to_string(),
    };
    if send(&mut output, &ready).is_err() {
        return 1;
    }
    loop {
        line.clear();
        match input.read_line(&mut line) {
            // The parent closed the input: the run is over.
            Ok(0) => return 0,
            Ok(_) => {}
            Err(_) => return 1,
        }
        let Ok(request) = serde_json::from_str::<Request>(&line) else {
            return 1;
        };
        let Some(path) = path_from_wire(&request.path) else {
            return 1;
        };
        let found = scanner.scan_file(&path, request.kind.into());
        if let Some(wait) = debug_settings::delay_for(&path) {
            thread::sleep(wait);
        }
        let reply = Reply {
            findings: found.iter().map(Found::of).collect(),
        };
        if send(&mut output, &reply).is_err() {
            return 1;
        }
    }
}

/// Writes one message as one line, and flushes it.
fn send(out: &mut impl Write, message: &impl Serialize) -> io::Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    out.write_all(&line)?;
    out.flush()
}

// Paths on the wire.

/// The path as the hexadecimal of the units the system names it by: bytes
/// on Unix, UTF-16 units on Windows.
fn path_to_wire(path: &Path) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        for b in path.as_os_str().as_bytes() {
            let _ = write!(out, "{b:02x}");
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        for u in path.as_os_str().encode_wide() {
            let _ = write!(out, "{u:04x}");
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        for b in path.to_string_lossy().as_bytes() {
            let _ = write!(out, "{b:02x}");
        }
    }
    out
}

/// The path that [`path_to_wire`] wrote; `None` for text it does not write.
fn path_from_wire(text: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    const UNIT: usize = 4;
    #[cfg(not(windows))]
    const UNIT: usize = 2;
    if !text.is_ascii() || !text.len().is_multiple_of(UNIT) {
        return None;
    }
    let units = (0..text.len())
        .step_by(UNIT)
        .map(|i| u16::from_str_radix(&text[i..i + UNIT], 16).ok())
        .collect::<Option<Vec<u16>>>()?;
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        let bytes = units.into_iter().map(|u| u as u8).collect();
        Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        Some(PathBuf::from(std::ffi::OsString::from_wide(&units)))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let bytes = units.into_iter().map(|u| u as u8).collect();
        String::from_utf8(bytes).ok().map(PathBuf::from)
    }
}

// The parent.

/// What a worker made of one file.
enum Answer {
    Findings(Vec<Finding>),
    /// The worker ended, or answered with something that is not an answer.
    Ended,
    /// The worker took longer than the time limit.
    TooSlow,
}

/// Why no answer came.
enum NoAnswer {
    Ended,
    TooSlow,
}

/// No worker could scan: the run stops and shows no findings.
pub struct CannotStart {
    /// The program that was to be started as the worker, when known.
    pub program: Option<PathBuf>,
}

/// One worker process, its input, and the lines it writes, read on a
/// thread of their own.
struct Worker {
    child: Child,
    input: Option<ChildStdin>,
    lines: Receiver<String>,
    reader: Option<JoinHandle<()>>,
    /// The process has been waited for.
    ended: bool,
}

impl Worker {
    /// Starts `program` as a worker and gives it the setup; `None` when it
    /// cannot be run, ends or stays silent before it says it is ready within
    /// `limit`, or says it is ready in another protocol or version.
    fn start(program: &Path, setup: &str, limit: Duration) -> Option<Worker> {
        let mut child = Command::new(program)
            .arg(SUBCOMMAND)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let (input, output) = (child.stdin.take(), child.stdout.take());
        let (tx, lines) = mpsc::channel();
        let reader = output.and_then(|output| {
            thread::Builder::new()
                .name("fusorlint-worker-output".into())
                .spawn(move || {
                    let mut output = BufReader::new(output);
                    while let Some(line) = read_line(&mut output) {
                        if tx.send(line).is_err() {
                            break;
                        }
                    }
                })
                .ok()
        });
        let mut worker = Worker {
            child,
            input,
            lines,
            reader,
            ended: false,
        };
        // Dropped on failure, the worker is killed.
        worker.reader.as_ref()?;
        let line = worker.exchange(setup, limit).ok()?;
        let ready: Ready = serde_json::from_str(&line).ok()?;
        (ready.ready == PROTOCOL && ready.version == VERSION).then_some(worker)
    }

    /// Sends one line and waits at most `limit` for the one that answers
    /// it. The line is read on the reader's thread, so that the wait can
    /// end.
    fn exchange(&mut self, line: &str, limit: Duration) -> Result<String, NoAnswer> {
        let input = self.input.as_mut().ok_or(NoAnswer::Ended)?;
        let mut bytes = Vec::with_capacity(line.len() + 1);
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
        input
            .write_all(&bytes)
            .and_then(|()| input.flush())
            .map_err(|_| NoAnswer::Ended)?;
        self.lines.recv_timeout(limit).map_err(|e| match e {
            mpsc::RecvTimeoutError::Timeout => NoAnswer::TooSlow,
            mpsc::RecvTimeoutError::Disconnected => NoAnswer::Ended,
        })
    }

    fn scan(&mut self, path: &Path, kind: FileKind, limit: Duration) -> Answer {
        let request = Request {
            path: path_to_wire(path),
            kind: kind.into(),
        };
        let Ok(request) = serde_json::to_string(&request) else {
            return Answer::Ended;
        };
        let line = match self.exchange(&request, limit) {
            Ok(line) => line,
            Err(NoAnswer::Ended) => return Answer::Ended,
            Err(NoAnswer::TooSlow) => return Answer::TooSlow,
        };
        let reply = serde_json::from_str::<Reply>(&line).ok().and_then(|r| {
            r.findings
                .iter()
                .map(|f| f.finding(path))
                .collect::<Option<Vec<Finding>>>()
        });
        match reply {
            Some(found) => Answer::Findings(found),
            None => Answer::Ended,
        }
    }

    /// Ends the worker: closes its input, so that it exits by itself, and
    /// kills it if it has not exited soon after.
    fn close(&mut self) {
        drop(self.input.take());
        let exited = loop {
            match self.lines.recv_timeout(EXIT_WAIT) {
                Ok(_) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break true,
                Err(mpsc::RecvTimeoutError::Timeout) => break false,
            }
        };
        if !exited {
            let _ = self.child.kill();
        }
        self.reap();
    }

    /// Kills the worker at once.
    fn kill(&mut self) {
        drop(self.input.take());
        let _ = self.child.kill();
        self.reap();
    }

    /// Waits for the process, then for the thread that read its output,
    /// which ends with it.
    fn reap(&mut self) {
        let _ = self.child.wait();
        self.ended = true;
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

impl Drop for Worker {
    /// A worker is never left running, whatever way the parent leaves:
    /// after an error, during a panic's unwinding, or on success.
    fn drop(&mut self) {
        if !self.ended {
            self.kill();
        }
    }
}

/// One line of the worker's output, without its newline; `None` at the end
/// of the output, on an error, or for a line that is too long or cut off.
fn read_line(output: &mut impl BufRead) -> Option<String> {
    let mut line = String::new();
    let n = Read::take(&mut *output, MAX_LINE)
        .read_line(&mut line)
        .ok()?;
    if n == 0 || !line.ends_with('\n') {
        return None;
    }
    line.pop();
    Some(line)
}

/// [`FILE_TIME_LIMIT`], or the shorter limit a test sets.
fn time_limit() -> Duration {
    debug_settings::time_limit().map_or(FILE_TIME_LIMIT, |t| t.min(FILE_TIME_LIMIT))
}

/// The program started as the worker: this one, or the one a test names.
fn worker_program() -> Option<PathBuf> {
    debug_settings::worker_program().or_else(|| std::env::current_exe().ok())
}

/// A new worker, tried [`START_TRIES`] times in a row; `None` when every
/// try failed to start.
fn start_worker(program: &Path, setup: &str, limit: Duration) -> Option<Worker> {
    (0..START_TRIES).find_map(|_| Worker::start(program, setup, limit))
}

/// What a run found, and how many files it scanned.
pub struct Scanned {
    pub findings: Vec<Finding>,
    /// The files handed to a worker, those that cost a worker included.
    pub files: usize,
}

/// Scans the files below `roots` that `config` selects, as
/// `fusorlint_core::scan` does, but in worker processes: this process
/// parses and reads no source file.
///
/// A file on which a worker ends, or that takes longer than the time limit,
/// gets one `parse-error` finding and is never tried again; the next file
/// goes to a new worker, however often that happens. The run stops with
/// [`CannotStart`] when a new worker fails to start twice in a row.
pub fn scan(roots: &[PathBuf], config: &Config) -> Result<Scanned, CannotStart> {
    let discovery = discover(roots, config);
    // The tool's own findings; it reads no file.
    let switches = RuleSwitches::new(config);
    let program = worker_program();
    let cannot_start = || CannotStart {
        program: program.clone(),
    };
    let setup = Setup {
        roots: roots.iter().map(|r| path_to_wire(r)).collect(),
        config: config.clone(),
    };
    let setup = serde_json::to_string(&setup).expect("a setup always serialises");
    let limit = time_limit();
    let ready_limit = READY_TIME_LIMIT.min(limit);
    let mut found = Vec::new();
    for (path, why) in &discovery.skipped {
        found.extend(switches.skipped(path, *why));
    }
    // Dropped on any way out of this function, a worker is killed.
    let mut worker: Option<Worker> = None;
    for (path, kind) in &discovery.files {
        let w = match worker.as_mut() {
            Some(w) => w,
            None => {
                let started = program
                    .as_deref()
                    .and_then(|program| start_worker(program, &setup, ready_limit));
                match started {
                    Some(w) => worker.insert(w),
                    None => return Err(cannot_start()),
                }
            }
        };
        let message = match w.scan(path, *kind, limit) {
            Answer::Findings(f) => {
                found.extend(f);
                continue;
            }
            Answer::Ended => ENDED_MESSAGE,
            Answer::TooSlow => SLOW_MESSAGE,
        };
        // The file is never tried again.
        found.extend(switches.parse_error(path, message, ENDED_INSTEAD));
        if let Some(mut stopped) = worker.take() {
            stopped.kill();
        }
    }
    if let Some(mut w) = worker.take() {
        w.close();
    }
    sort_findings(&mut found);
    Ok(Scanned {
        findings: found,
        files: discovery.files.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_cross_the_wire_unchanged() {
        for p in [
            "a.ts",
            "./src/a b.ts",
            "/tmp/fk_canary0000000000.AbCdEfGh12345678/ünï 🚀.ts",
            "",
        ] {
            let wire = path_to_wire(Path::new(p));
            assert!(wire.bytes().all(|b| b.is_ascii_hexdigit()), "{wire}");
            assert_eq!(path_from_wire(&wire).as_deref(), Some(Path::new(p)));
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let p = Path::new(std::ffi::OsStr::from_bytes(b"a\xff\xfe.ts"));
            assert_eq!(path_from_wire(&path_to_wire(p)).as_deref(), Some(p));
        }
        for bad in ["a", "zz", "é0", "0"] {
            assert_eq!(path_from_wire(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_finding_crosses_the_wire_unchanged() {
        let path = Path::new("a.ts");
        let at = Position { line: 2, column: 3 };
        let mut f = Finding::new("ts/multicall", path, at, at, "m", "i");
        f.severity = Severity::Info;
        let back = Found::of(&f).finding(path).unwrap();
        assert_eq!(back, f);
        let unknown = Found {
            rule: "ts/nope".into(),
            ..Found::of(&f)
        };
        assert!(unknown.finding(path).is_none());
    }

    #[test]
    fn a_message_from_the_wire_is_redacted_again() {
        let path = Path::new("a.ts");
        let at = Position { line: 1, column: 1 };
        let f = Finding::new("parse-error", path, at, at, "m", "i");
        let forged = Found {
            message: "fk_canary0000000000.AbCdEfGh12345678".into(),
            ..Found::of(&f)
        };
        let back = forged.finding(path).unwrap();
        assert_eq!(back.message, "fk_canary0000000000.…");
    }

    #[test]
    fn the_tool_s_own_messages_make_no_claim_about_the_service() {
        for text in [ENDED_MESSAGE, SLOW_MESSAGE, ENDED_INSTEAD] {
            let lower = text.to_lowercase();
            for word in ["served", "supports", "fusion", "quant"] {
                assert!(!lower.contains(word), "{text}");
            }
        }
    }
}
