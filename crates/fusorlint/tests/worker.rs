//! The scan runs in a child process: a file that ends that process costs
//! the run nothing but that file's findings.
//!
//! The worker's stack is made small through `FUSORLINT_WORKER_STACK_KB`, so
//! that a file of a few thousand nested operators ends it while touching
//! little memory.

use assert_cmd::Command;
use std::fs;
use std::path::Path;

/// The stack of the worker in these tests: 2 MiB.
const SMALL_STACK_KB: &str = "2048";

/// What the parse-error of a file that ended the worker says.
const ENDED: &str = "nests too deeply or is damaged";

const A: &str = "import { createPublicClient, http } from \"viem\";\n\
export const c = createPublicClient({ transport: http(), batch: { multicall: true } });\n\
export const logs = await c.getLogs();\n";

const C: &str = "import { createPublicClient, http } from \"viem\";\n\
export const d = createPublicClient({ transport: http() });\n\
export const block = await d.request({ method: \"eth_getLogs\" });\n";

fn write(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn run(cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> Run {
    let mut cmd = Command::cargo_bin("fusorlint").unwrap();
    cmd.current_dir(cwd).env_remove("NO_COLOR").args(args);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.output().unwrap();
    Run {
        code: out.status.code(),
        stdout: String::from_utf8(out.stdout).unwrap(),
        stderr: String::from_utf8(out.stderr).unwrap(),
    }
}

/// A file that overflows a 2 MiB stack in the parser, and that the checks
/// before parsing let through.
fn deadly() -> String {
    format!("export const x = {}a;\n", "!".repeat(20_000))
}

/// The blocks of the text output, one for each finding, and its last line.
fn text_blocks(text: &str) -> (Vec<&str>, &str) {
    let (blocks, summary) = text.trim_end_matches('\n').rsplit_once("\n\n").unwrap();
    (blocks.split("\n\n").collect(), summary)
}

#[test]
fn a_file_that_ends_the_worker_costs_only_its_own_findings() {
    let without = tempfile::tempdir().unwrap();
    write(without.path(), "a.ts", A);
    write(without.path(), "c.ts", C);
    let with = tempfile::tempdir().unwrap();
    write(with.path(), "a.ts", A);
    write(with.path(), "b.ts", &deadly());
    write(with.path(), "c.ts", C);
    let small = [("FUSORLINT_WORKER_STACK_KB", SMALL_STACK_KB)];

    // Text.
    let base = run(without.path(), &["."], &[]);
    let got = run(with.path(), &["."], &small);
    assert_eq!(base.code, Some(1), "{}", base.stdout);
    assert_eq!(got.code, base.code, "{}", got.stdout);
    assert_eq!(base.stderr, "");
    assert_eq!(got.stderr, "");
    let (base_blocks, base_summary) = text_blocks(&base.stdout);
    let (got_blocks, got_summary) = text_blocks(&got.stdout);
    let (b, others): (Vec<&str>, Vec<&str>) = got_blocks
        .iter()
        .partition(|block| block.starts_with("b.ts:"));
    assert_eq!(others, base_blocks);
    assert_eq!(b.len(), 1, "{}", got.stdout);
    assert!(
        b[0].starts_with("b.ts:1:1 warning parse-error\n"),
        "{}",
        b[0]
    );
    assert!(b[0].contains(ENDED), "{}", b[0]);
    assert_eq!(base_summary, "2 errors, 1 warning, 0 info in 2 files");
    assert_eq!(got_summary, "2 errors, 2 warnings, 0 info in 3 files");

    // JSON.
    let base = run(without.path(), &[".", "--format", "json"], &[]);
    let got = run(with.path(), &[".", "--format", "json"], &small);
    assert_eq!(got.code, base.code);
    assert_eq!(got.stderr, "");
    let base: Vec<serde_json::Value> = serde_json::from_str(&base.stdout).unwrap();
    let got: Vec<serde_json::Value> = serde_json::from_str(&got.stdout).unwrap();
    let (b, others): (Vec<_>, Vec<_>) = got.into_iter().partition(|f| f["path"] == "b.ts");
    assert_eq!(others, base);
    assert_eq!(b.len(), 1);
    assert_eq!(b[0]["rule"], "parse-error");
    assert!(b[0]["message"].as_str().unwrap().contains(ENDED));

    // SARIF.
    let base = run(without.path(), &[".", "--format", "sarif"], &[]);
    let got = run(with.path(), &[".", "--format", "sarif"], &small);
    assert_eq!(got.code, base.code);
    assert_eq!(got.stderr, "");
    let mut base: serde_json::Value = serde_json::from_str(&base.stdout).unwrap();
    let mut got: serde_json::Value = serde_json::from_str(&got.stdout).unwrap();
    let results = |log: &mut serde_json::Value| -> Vec<serde_json::Value> {
        let r = log["runs"][0]["results"].take();
        serde_json::from_value(r).unwrap()
    };
    let base_results = results(&mut base);
    let (b, others): (Vec<_>, Vec<_>) = results(&mut got)
        .into_iter()
        .partition(|r| r["locations"][0]["physicalLocation"]["artifactLocation"]["uri"] == "b.ts");
    assert_eq!(others, base_results);
    assert_eq!(b.len(), 1);
    assert_eq!(b[0]["ruleId"], "parse-error");
    assert_eq!(got, base, "the rest of the log is the same");
}

/// Code that nests 22,000 deep in the parser while the old checks before
/// parsing counted short statements in it.
fn bypasses() -> [(&'static str, String); 3] {
    let n = 22_000;
    [
        // `y.return <a>` compares in the parser; read as a JSX element,
        // the `!` after it were taken for text.
        (
            "jsx.js",
            format!("export const x = y.return <a> {}z;\n", "!".repeat(n)),
        ),
        // A backslash before CR LF continues the string; read as the end
        // of the string, the `;` after it ended a statement.
        (
            "crlf.ts",
            format!("export const x = {}c;\n", "a ? \"\\\r\n;\" : ".repeat(n)),
        ),
        // `y.return / ` divides in the parser; read as the start of a
        // regular expression to the line end, the template's `;` ended a
        // statement.
        (
            "regex.ts",
            format!(
                "export const x = {}c;\n",
                "a ? y.return / `\n;` : ".repeat(n)
            ),
        ),
    ]
}

#[test]
fn code_that_misled_the_checks_before_parsing_ends_in_a_parse_error() {
    let d = tempfile::tempdir().unwrap();
    for (name, src) in bypasses() {
        write(d.path(), name, &src);
    }
    write(d.path(), "a.ts", A);
    let got = run(
        d.path(),
        &[".", "--format", "json"],
        &[("FUSORLINT_WORKER_STACK_KB", SMALL_STACK_KB)],
    );
    assert_eq!(got.code, Some(1));
    assert_eq!(got.stderr, "");
    let found: Vec<serde_json::Value> = serde_json::from_str(&got.stdout).unwrap();
    for (name, _) in bypasses() {
        let of_file: Vec<_> = found.iter().filter(|f| f["path"] == name).collect();
        assert_eq!(of_file.len(), 1, "{name}: {found:#?}");
        assert_eq!(of_file[0]["rule"], "parse-error", "{name}");
        assert!(
            of_file[0]["message"].as_str().unwrap().contains(ENDED),
            "{name}: {}",
            of_file[0]["message"]
        );
    }
    assert!(found.iter().any(|f| f["rule"] == "ts/unlisted-action"));
}

/// The processes of this user whose environment holds `mark`.
#[cfg(target_os = "linux")]
fn processes_marked(mark: &str) -> Vec<String> {
    let needle = format!("FUSORLINT_TEST_MARK={mark}");
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc").unwrap().flatten() {
        let Ok(env) = fs::read(entry.path().join("environ")) else {
            continue;
        };
        if env.split(|b| *b == 0).any(|v| v == needle.as_bytes()) {
            found.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    found
}

#[cfg(target_os = "linux")]
#[test]
fn no_worker_is_left_running() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", A);
    write(d.path(), "b.ts", &deadly());
    write(d.path(), "c.ts", C);
    let mark = format!("{}-{}", std::process::id(), d.path().display());
    let small = [
        ("FUSORLINT_WORKER_STACK_KB", SMALL_STACK_KB),
        ("FUSORLINT_TEST_MARK", mark.as_str()),
    ];
    // The search sees a worker that is running: one waiting for its setup.
    let mut waiting = std::process::Command::new(assert_cmd::cargo::cargo_bin("fusorlint"))
        .arg("__scan-worker")
        .envs(small)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    // Its environment shows once it has started.
    let mut seen = Vec::new();
    for _ in 0..200 {
        seen = processes_marked(&mark);
        if !seen.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(seen, [waiting.id().to_string()]);
    drop(waiting.stdin.take());
    assert_eq!(waiting.wait().unwrap().code(), Some(1));
    assert_eq!(processes_marked(&mark), Vec::<String>::new());

    // A run that ends normally, after a worker died and another started.
    let got = run(d.path(), &["."], &small);
    assert_eq!(got.code, Some(1));
    assert_eq!(processes_marked(&mark), Vec::<String>::new());

    // A run whose standard output is closed before it writes.
    let mut child = std::process::Command::new(assert_cmd::cargo::cargo_bin("fusorlint"))
        .current_dir(d.path())
        .envs(small)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let status = child.wait().unwrap();
    assert_eq!(status.code(), Some(1));
    assert_eq!(processes_marked(&mark), Vec::<String>::new());
}

/// The JSON findings of a run, without those of `path`, and those of it.
fn json_split(stdout: &str, path: &str) -> (Vec<serde_json::Value>, Vec<serde_json::Value>) {
    let all: Vec<serde_json::Value> = serde_json::from_str(stdout).unwrap();
    let (of_path, others) = all.into_iter().partition(|f| f["path"] == path);
    (others, of_path)
}

#[test]
fn a_file_that_takes_too_long_is_stopped_and_the_run_goes_on() {
    // The worker waits 5 seconds before it answers for a file whose name
    // ends in `-slow.ts`; the limit is 1 second.
    let without = tempfile::tempdir().unwrap();
    write(without.path(), "a.ts", A);
    write(without.path(), "c.ts", C);
    let with = tempfile::tempdir().unwrap();
    write(with.path(), "a.ts", A);
    write(with.path(), "b-slow.ts", A);
    write(with.path(), "c.ts", C);
    let mark = format!("{}-{}", std::process::id(), with.path().display());
    let env = [
        ("FUSORLINT_WORKER_TIME_LIMIT_SECS", "1"),
        ("FUSORLINT_WORKER_DELAY", "5000:-slow.ts"),
        ("FUSORLINT_TEST_MARK", mark.as_str()),
    ];
    let base = run(without.path(), &[".", "--format", "json"], &[]);
    let started = std::time::Instant::now();
    let got = run(with.path(), &[".", "--format", "json"], &env);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(got.code, base.code);
    assert_eq!(got.stderr, "");
    let (others, b) = json_split(&got.stdout, "b-slow.ts");
    let (base, _) = json_split(&base.stdout, "b-slow.ts");
    assert_eq!(others, base);
    assert_eq!(b.len(), 1, "{b:#?}");
    assert_eq!(b[0]["rule"], "parse-error");
    assert_eq!(b[0]["severity"], "warning");
    assert!(
        b[0]["message"].as_str().unwrap().contains("took too long"),
        "{}",
        b[0]["message"]
    );
    // The worker stopped on the file was killed, not left to finish it.
    #[cfg(target_os = "linux")]
    assert_eq!(processes_marked(&mark), Vec::<String>::new());
}

#[test]
fn many_files_that_end_workers_in_a_row_cost_only_their_own_findings() {
    // Six files in a row end their workers; a new worker starts for each,
    // and for the good files after them.
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", A);
    let bad = ["b1.ts", "b2.ts", "b3.ts", "b4.ts", "b5.ts", "b6.ts"];
    for name in bad {
        write(d.path(), name, &deadly());
    }
    write(d.path(), "c.ts", C);
    write(d.path(), "d.ts", A);
    let base_dir = tempfile::tempdir().unwrap();
    write(base_dir.path(), "a.ts", A);
    write(base_dir.path(), "c.ts", C);
    write(base_dir.path(), "d.ts", A);
    let small = [("FUSORLINT_WORKER_STACK_KB", SMALL_STACK_KB)];
    let got = run(d.path(), &[".", "--format", "json"], &small);
    let base = run(base_dir.path(), &[".", "--format", "json"], &[]);
    assert_eq!(got.code, Some(1));
    assert_eq!(got.stderr, "");
    let found: Vec<serde_json::Value> = serde_json::from_str(&got.stdout).unwrap();
    for name in bad {
        let of_file: Vec<_> = found.iter().filter(|f| f["path"] == name).collect();
        assert_eq!(of_file.len(), 1, "{name}: {found:#?}");
        assert!(of_file[0]["message"].as_str().unwrap().contains(ENDED));
    }
    let good: Vec<serde_json::Value> = found
        .into_iter()
        .filter(|f| !bad.contains(&f["path"].as_str().unwrap()))
        .collect();
    let base: Vec<serde_json::Value> = serde_json::from_str(&base.stdout).unwrap();
    assert_eq!(good, base);
}

/// What the tool says on standard error when it cannot scan at all.
fn cannot_start(stderr: &str) -> bool {
    stderr.starts_with("fusorlint: could not start its scanning process (")
        && stderr.ends_with("), so it shows no findings\n")
        && stderr.lines().count() == 1
}

#[test]
fn deadly_files_that_sort_first_cost_only_their_own_findings() {
    // The workers said they were ready, then ended on these files: the
    // files are to blame, not the workers, however they sort.
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "1.ts", &deadly());
    write(d.path(), "2.ts", &deadly());
    write(d.path(), "a.ts", A);
    let base_dir = tempfile::tempdir().unwrap();
    write(base_dir.path(), "a.ts", A);
    let base = run(base_dir.path(), &[".", "--format", "json"], &[]);
    for format in ["text", "json", "sarif"] {
        let got = run(
            d.path(),
            &[".", "--format", format],
            &[("FUSORLINT_WORKER_STACK_KB", SMALL_STACK_KB)],
        );
        assert_eq!(got.code, Some(1), "{format}: {}", got.stderr);
        assert_eq!(got.stderr, "", "{format}");
        if format == "json" {
            let (rest, _) = json_split(&got.stdout, "1.ts");
            let rest: Vec<serde_json::Value> =
                rest.into_iter().filter(|f| f["path"] != "2.ts").collect();
            let (base, _) = json_split(&base.stdout, "1.ts");
            assert_eq!(rest, base);
            for name in ["1.ts", "2.ts"] {
                let (_, of_file) = json_split(&got.stdout, name);
                assert_eq!(of_file.len(), 1, "{name}");
                assert!(of_file[0]["message"].as_str().unwrap().contains(ENDED));
            }
        }
    }
}

/// A program written to `dir` to stand for the worker, made executable.
#[cfg(unix)]
fn fake_worker(dir: &Path, name: &str, script: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    fs::write(&path, script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

#[cfg(unix)]
#[test]
fn a_worker_that_ends_before_it_is_ready_twice_stops_the_run() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "src/a.ts", A);
    let program = fake_worker(d.path(), "ends", "#!/bin/sh\nexit 0\n");
    let got = run(
        d.path(),
        &["src"],
        &[("FUSORLINT_WORKER_PATH", program.as_str())],
    );
    assert_eq!(got.code, Some(2));
    assert_eq!(got.stdout, "");
    assert!(cannot_start(&got.stderr), "{}", got.stderr);
}

#[cfg(unix)]
#[test]
fn a_worker_of_another_version_has_failed_to_start() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "src/a.ts", A);
    let mark = format!("{}-{}", std::process::id(), d.path().display());
    // Ready in the protocol of this tool, but of another version; then it
    // waits for input, as a worker does.
    let program = fake_worker(
        d.path(),
        "other",
        "#!/bin/sh\nread line\necho '{\"ready\":1,\"version\":\"0.0.0\"}'\nexec cat >/dev/null\n",
    );
    let started = std::time::Instant::now();
    let got = run(
        d.path(),
        &["src"],
        &[
            ("FUSORLINT_WORKER_PATH", program.as_str()),
            ("FUSORLINT_WORKER_TIME_LIMIT_SECS", "1"),
            ("FUSORLINT_TEST_MARK", mark.as_str()),
        ],
    );
    assert_eq!(got.code, Some(2), "{}", got.stdout);
    assert_eq!(got.stdout, "");
    assert!(cannot_start(&got.stderr), "{}", got.stderr);
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
    #[cfg(target_os = "linux")]
    assert_eq!(processes_marked(&mark), Vec::<String>::new());
    // Without a version, the same.
    let program = fake_worker(
        d.path(),
        "unversioned",
        "#!/bin/sh\nread line\necho '{\"ready\":1}'\nexec cat >/dev/null\n",
    );
    let got = run(
        d.path(),
        &["src"],
        &[
            ("FUSORLINT_WORKER_PATH", program.as_str()),
            ("FUSORLINT_WORKER_TIME_LIMIT_SECS", "1"),
        ],
    );
    assert_eq!(got.code, Some(2));
    assert!(cannot_start(&got.stderr), "{}", got.stderr);
}

#[cfg(unix)]
#[test]
fn a_worker_that_never_says_it_is_ready_stops_the_run_and_is_killed() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "src/a.ts", A);
    let program = fake_worker(d.path(), "silent", "#!/bin/sh\nexec sleep 30\n");
    let mark = format!("{}-{}", std::process::id(), d.path().display());
    let started = std::time::Instant::now();
    let got = run(
        d.path(),
        &["src"],
        &[
            ("FUSORLINT_WORKER_PATH", program.as_str()),
            ("FUSORLINT_WORKER_TIME_LIMIT_SECS", "1"),
            ("FUSORLINT_TEST_MARK", mark.as_str()),
        ],
    );
    assert_eq!(got.code, Some(2));
    assert!(cannot_start(&got.stderr), "{}", got.stderr);
    // Two tries of a second each, not thirty.
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
    #[cfg(target_os = "linux")]
    assert_eq!(processes_marked(&mark), Vec::<String>::new());
}

#[test]
fn a_worker_that_cannot_be_started_stops_the_run() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", A);
    // A file that is not a program, named after a key.
    let exe = d.path().join("fk_canary0000000000.AbCdEfGh12345678");
    fs::write(&exe, "not a program\n").unwrap();
    let exe = exe.to_string_lossy().into_owned();
    for format in ["text", "json", "sarif"] {
        let got = run(
            d.path(),
            &[".", "--format", format],
            &[("FUSORLINT_WORKER_PATH", exe.as_str())],
        );
        assert_eq!(got.code, Some(2), "{format}");
        assert_eq!(got.stdout, "", "{format}");
        assert!(cannot_start(&got.stderr), "{format}: {}", got.stderr);
        assert!(
            got.stderr.contains("fk_canary0000000000.…)"),
            "{}",
            got.stderr
        );
        assert!(!got.stderr.contains("AbCdEfGh"), "{}", got.stderr);
    }
}
