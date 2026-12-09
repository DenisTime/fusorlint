//! Arguments and exit codes.

use assert_cmd::Command;
use fusorlint_core::rules;
use std::path::PathBuf;

/// The workspace root, where `tests/fixtures` lives.
fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The tool, run from the workspace root.
fn fusorlint() -> Command {
    let mut c = Command::cargo_bin("fusorlint").unwrap();
    c.current_dir(workspace()).env_remove("NO_COLOR");
    c
}

fn stdout_of(args: &[&str]) -> String {
    let out = fusorlint().args(args).output().unwrap();
    String::from_utf8(out.stdout).unwrap()
}

const CLEAN: &str = "tests/fixtures/cli/clean";
const WARNINGS: &str = "tests/fixtures/cli/warnings";
const PROJECT: &str = "tests/fixtures/cli/project";

#[test]
fn version_flag_prints_the_version() {
    fusorlint()
        .arg("--version")
        .assert()
        .success()
        .stdout("fusorlint 0.1.0-alpha.0\n");
}

#[test]
fn a_clean_tree_exits_0() {
    fusorlint()
        .arg(CLEAN)
        .assert()
        .code(0)
        .stdout("no findings in 1 file\n");
}

#[test]
fn an_error_exits_1() {
    fusorlint().arg(PROJECT).assert().code(1);
}

#[test]
fn warnings_alone_exit_0_unless_only_info_is_allowed() {
    fusorlint().arg(WARNINGS).assert().code(0);
    fusorlint()
        .args([WARNINGS, "--max-severity-ok", "info"])
        .assert()
        .code(1);
    fusorlint()
        .args([WARNINGS, "--max-severity-ok", "warning"])
        .assert()
        .code(0);
}

#[test]
fn the_current_folder_is_scanned_by_default() {
    let out = fusorlint()
        .current_dir(workspace().join(WARNINGS))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.starts_with("app.ts:3:"), "{text}");
}

#[test]
fn an_unknown_flag_exits_2_with_a_message() {
    let out = fusorlint().args(["--nope", CLEAN]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("--nope"), "{err}");
}

#[test]
fn a_bad_format_exits_2() {
    fusorlint()
        .args(["--format", "xml", CLEAN])
        .assert()
        .code(2);
}

#[test]
fn a_broken_configuration_exits_2_with_a_message() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("fusorlint.toml"), "include_tests = 3\n").unwrap();
    std::fs::write(d.path().join("a.ts"), "export const a = 1;\n").unwrap();
    let out = fusorlint().arg(d.path()).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.starts_with("fusorlint: "), "{err}");
    assert!(err.contains("fusorlint.toml: line 1, column "), "{err}");
}

#[test]
fn a_missing_explicit_configuration_exits_2() {
    let out = fusorlint()
        .args([CLEAN, "--config", "no-such.toml"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("cannot read no-such.toml"), "{err}");
}

#[test]
fn an_explicit_configuration_is_used() {
    let d = tempfile::tempdir().unwrap();
    let config = d.path().join("quiet.toml");
    std::fs::write(&config, "[rules]\n\"ts/multicall\" = \"off\"\n").unwrap();
    fusorlint()
        .arg(WARNINGS)
        .arg("--config")
        .arg(&config)
        .assert()
        .code(0)
        .stdout("no findings in 1 file\n");
}

#[test]
fn a_missing_path_exits_2() {
    let out = fusorlint().arg("no/such/folder").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("no/such/folder"), "{err}");
}

#[test]
fn rules_lists_every_rule_with_its_source() {
    let text = stdout_of(&["rules"]);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), rules().len());
    assert_eq!(lines.len(), 16);
    for (line, rule) in lines.iter().zip(rules()) {
        assert!(line.starts_with(rule.id), "{line}");
        let source = match rule.source {
            fusorlint_core::Source::Docs(page) => format!("docs: {page}"),
            fusorlint_core::Source::Assumption => "assumption".to_string(),
        };
        assert!(line.contains(&source), "{line}");
        assert!(line.contains(rule.summary), "{line}");
    }
    let filtered = lines
        .iter()
        .find(|l| l.starts_with("ts/filtered-read"))
        .unwrap();
    assert!(filtered.contains("off by default"), "{filtered}");
    for line in &lines {
        let lowered = ["ts/override", "ts/unlisted-action", "ts/unlisted-method"]
            .iter()
            .any(|id| line.starts_with(id));
        assert_eq!(
            line.ends_with("(warning when the receiver cannot be placed)"),
            lowered,
            "{line}"
        );
    }
}

#[test]
fn explain_gives_the_severity_on_a_receiver_that_cannot_be_placed() {
    let text = stdout_of(&["explain", "ts/unlisted-action"]);
    assert!(
        text.contains(
            "\nseverity: error; warning when the receiver cannot be placed (on by default)\n"
        ),
        "{text}"
    );
    let text = stdout_of(&["explain", "ts/key-in-url"]);
    assert!(
        text.contains("\nseverity: error (on by default)\n"),
        "{text}"
    );
}

#[test]
fn json_carries_the_severity_of_each_finding() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(
        d.path().join("a.ts"),
        "import { createPublicClient, http } from \"viem\";\n\
         const c = createPublicClient({ transport: http() });\n\
         export const logs = await c.getLogs({});\n\
         export function f(s) { return s.getLogs({}); }\n",
    )
    .unwrap();
    let out = fusorlint()
        .current_dir(d.path())
        .args([".", "--format", "json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let found: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let graded: Vec<(u64, &str)> = found
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["start"]["line"].as_u64().unwrap(),
                f["severity"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(graded, [(3, "error"), (4, "warning")]);
    // Only a warning: the run passes.
    std::fs::write(
        d.path().join("a.ts"),
        "import { http } from \"viem\";\nexport function f(s) { return s.getLogs({}); }\n",
    )
    .unwrap();
    fusorlint().current_dir(d.path()).assert().code(0);
}

#[test]
fn explain_prints_the_long_text() {
    let rule = rules().iter().find(|r| r.id == "ts/override").unwrap();
    let text = stdout_of(&["explain", "ts/override"]);
    assert!(text.starts_with("ts/override\n"), "{text}");
    assert!(text.contains(rule.explain), "{text}");
    assert!(text.contains("docs: Fusion Rollup"), "{text}");
}

#[test]
fn explain_of_an_unknown_rule_exits_2() {
    let out = fusorlint().args(["explain", "nope"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("fusorlint rules"), "{err}");
    assert!(!err.contains("nope"), "{err}");
}

#[test]
fn no_rule_switches_a_rule_off_and_rule_switches_one_on() {
    fusorlint()
        .args([
            WARNINGS,
            "--no-rule",
            "ts/multicall",
            "--max-severity-ok",
            "info",
        ])
        .assert()
        .code(0)
        .stdout("no findings in 1 file\n");
    let text = stdout_of(&[CLEAN, "--rule", "ts/filtered-read"]);
    assert!(text.contains("ts/filtered-read"), "{text}");
}

#[test]
fn an_unknown_rule_flag_exits_2_without_echoing_it() {
    for flag in ["--rule", "--no-rule"] {
        let out = fusorlint().args([CLEAN, flag, "ts/nope"]).output().unwrap();
        assert_eq!(out.status.code(), Some(2));
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(err.contains(flag), "{err}");
        assert!(!err.contains("nope"), "{err}");
    }
}

#[test]
fn tests_are_skipped_unless_included() {
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("test");
    std::fs::create_dir(&t).unwrap();
    std::fs::write(
        t.join("a.ts"),
        "import { createPublicClient, http } from \"viem\";\n\
         export const c = createPublicClient({ transport: http(), batch: { multicall: true } });\n",
    )
    .unwrap();
    std::fs::write(d.path().join("b.ts"), "export const b = 1;\n").unwrap();
    fusorlint()
        .arg(d.path())
        .assert()
        .code(0)
        .stdout("no findings in 1 file\n");
    let out = fusorlint()
        .arg(d.path())
        .arg("--include-tests")
        .output()
        .unwrap();
    assert!(String::from_utf8(out.stdout)
        .unwrap()
        .contains("ts/multicall"));
}

#[test]
fn the_last_line_counts_the_files_scanned() {
    let text = stdout_of(&[PROJECT]);
    assert!(
        text.ends_with("\n2 errors, 3 warnings, 3 info in 5 files\n"),
        "{text}"
    );
    let text = stdout_of(&[CLEAN, WARNINGS]);
    assert!(
        text.ends_with("\n0 errors, 1 warning, 0 info in 2 files\n"),
        "{text}"
    );
}

#[test]
fn a_run_that_scans_no_file_exits_2() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("empty")).unwrap();
    std::fs::write(d.path().join("README.md"), "# a\n").unwrap();
    std::fs::create_dir(d.path().join("typo")).unwrap();
    std::fs::write(d.path().join("typo/a.ts"), "export const a = 1;\n").unwrap();
    std::fs::write(
        d.path().join("typo/fusorlint.toml"),
        "include = [\"src\"]\n",
    )
    .unwrap();
    for args in [
        &["empty"][..],
        &["README.md"][..],
        &["typo"][..],
        &["empty", "--format", "json"][..],
        &["empty", "--format", "sarif"][..],
    ] {
        let out = fusorlint()
            .current_dir(d.path())
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        assert_eq!(
            String::from_utf8(out.stderr).unwrap(),
            "fusorlint: no file to scan under the given paths\n",
            "{args:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_named_pipe_given_to_scan_is_no_file_to_scan() {
    let d = tempfile::tempdir().unwrap();
    if !make_fifo(&d.path().join("pipe.ts")) {
        return;
    }
    let out = bounded(d.path(), &["pipe.ts"]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stderr).unwrap(),
        "fusorlint: no file to scan under the given paths\n"
    );
}

#[test]
fn a_test_folder_given_to_scan_is_scanned_whole() {
    let d = tempfile::tempdir().unwrap();
    let multicall = "import { createPublicClient, http } from \"viem\";\n\
         export const c = createPublicClient({ transport: http(), batch: { multicall: true } });\n";
    for rel in ["test/a.test.ts", "test/unit/b.ts", "test/__tests__/c.ts"] {
        let p = d.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, multicall).unwrap();
    }
    std::fs::write(
        d.path().join("test/Helpers.t.sol"),
        "contract H { address constant M = 0xcA11bde05977b3631167028862bE2a173976CA11; }\n",
    )
    .unwrap();
    for (cwd, arg) in [
        (d.path().to_path_buf(), "test"),
        (d.path().join("test"), "."),
    ] {
        let out = fusorlint()
            .current_dir(&cwd)
            .args([arg, "--format", "json"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{arg}: {out:?}");
        let found: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(found.as_array().unwrap().len(), 4, "{arg}: {found:#?}");
    }
    // A folder that holds a test folder still leaves it out.
    let out = fusorlint().current_dir(d.path()).arg(".").output().unwrap();
    assert_eq!(out.status.code(), Some(2), "{out:?}");
}

#[test]
fn a_file_with_thousands_of_findings_of_a_rule_gives_a_hundred_and_one() {
    let d = tempfile::tempdir().unwrap();
    let mut src = String::from(
        "import { createPublicClient, http } from \"viem\";\n\
         const c = createPublicClient({ transport: http() });\n",
    );
    for _ in 0..3_000 {
        src.push_str("c.getLogs({});\n");
    }
    std::fs::write(d.path().join("a.ts"), src).unwrap();
    let out = fusorlint()
        .current_dir(d.path())
        .args([".", "--format", "json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let found: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let found = found.as_array().unwrap();
    assert_eq!(found.len(), 101);
    assert_eq!(
        found[0]["message"],
        "This file has 2900 more findings of this rule; only the first 100 are shown."
    );
}

#[test]
fn text_has_no_colour_when_stdout_is_not_a_terminal() {
    let out = fusorlint()
        .arg(PROJECT)
        .env("CLICOLOR", "1")
        .output()
        .unwrap();
    assert!(!out.stdout.contains(&0x1b));
    assert!(!out.stdout.is_empty());
}

#[test]
fn several_paths_keep_their_roots() {
    let text = stdout_of(&[WARNINGS, CLEAN]);
    assert!(
        text.starts_with("tests/fixtures/cli/warnings/app.ts:3:"),
        "{text}"
    );
}

#[test]
fn a_leading_dot_is_dropped_from_the_paths() {
    let text = stdout_of(&["./tests/fixtures/cli/warnings"]);
    assert!(
        text.starts_with("tests/fixtures/cli/warnings/app.ts:3:"),
        "{text}"
    );
}

#[test]
fn overlapping_roots_report_each_file_once() {
    let once = stdout_of(&[WARNINGS]);
    let twice = stdout_of(&[WARNINGS, "./tests/fixtures/cli/warnings", WARNINGS]);
    assert_eq!(twice, once);
    let nested = stdout_of(&["tests/fixtures/cli/warnings/app.ts", WARNINGS]);
    assert_eq!(nested, once);
}

#[cfg(unix)]
#[test]
fn a_root_that_cannot_be_listed_exits_2_and_a_folder_inside_gives_a_parse_error() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let locked = d.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::write(locked.join("a.ts"), "export const a = 1;\n").unwrap();
    // A file that is scanned, so that the run is not one with no file.
    std::fs::write(d.path().join("b.ts"), "export const b = 1;\n").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let readable = std::fs::read_dir(&locked).is_ok();
    let as_root = fusorlint()
        .current_dir(d.path())
        .arg("locked")
        .output()
        .unwrap();
    let inside = fusorlint()
        .current_dir(d.path())
        .args([".", "--format", "json"])
        .output()
        .unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    if readable {
        return;
    }
    assert_eq!(as_root.status.code(), Some(2));
    assert!(as_root.stdout.is_empty());
    assert_eq!(
        String::from_utf8(as_root.stderr).unwrap(),
        "fusorlint: locked: this folder cannot be listed\n"
    );
    assert_eq!(inside.status.code(), Some(0));
    let found: serde_json::Value = serde_json::from_slice(&inside.stdout).unwrap();
    let found = found.as_array().unwrap();
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0]["path"], "locked");
    assert_eq!(found[0]["rule"], "parse-error");
}

/// A named pipe at `path`; false when the system cannot make one.
#[cfg(unix)]
fn make_fifo(path: &std::path::Path) -> bool {
    std::process::Command::new("mkfifo")
        .arg(path)
        .status()
        .is_ok_and(|s| s.success())
}

/// The tool run in `cwd` with ten seconds at most: a run that waits on a
/// named pipe is killed and fails the test.
#[cfg(unix)]
fn bounded(cwd: &std::path::Path, args: &[&str]) -> std::process::Output {
    fusorlint()
        .current_dir(cwd)
        .args(args)
        .timeout(std::time::Duration::from_secs(10))
        .output()
        .unwrap()
}

#[cfg(unix)]
#[test]
fn a_configuration_that_is_a_named_pipe_stops_the_run_without_waiting() {
    let d = tempfile::tempdir().unwrap();
    let h = d.path().join("h");
    std::fs::create_dir(&h).unwrap();
    std::fs::write(h.join("a.ts"), "export const a = 1;\n").unwrap();
    if !make_fifo(&h.join("fusorlint.toml")) || !make_fifo(&d.path().join("pipe.toml")) {
        return;
    }
    for args in [&["h"][..], &["h", "--config", "pipe.toml"][..]] {
        let out = bounded(d.path(), args);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {out:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(err.ends_with(": it is not a regular file\n"), "{err}");
    }
}

#[cfg(unix)]
#[test]
fn an_ignore_file_that_is_a_named_pipe_is_never_opened() {
    for name in [".gitignore", ".ignore"] {
        let d = tempfile::tempdir().unwrap();
        let h = d.path().join("h");
        std::fs::create_dir_all(h.join("sub")).unwrap();
        std::fs::write(h.join("a.ts"), "export const a = 1;\n").unwrap();
        std::fs::write(h.join("sub/b.ts"), "export const b = 1;\n").unwrap();
        if !make_fifo(&h.join("sub").join(name)) {
            return;
        }
        // In a folder below the root: the folder gets a parse-error.
        let out = bounded(d.path(), &["h", "--format", "json"]);
        assert_eq!(out.status.code(), Some(0), "{name}: {out:?}");
        let found: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let found = found.as_array().unwrap();
        assert_eq!(found.len(), 1, "{name}: {found:#?}");
        assert_eq!(found[0]["path"], "h/sub", "{name}");
        assert_eq!(found[0]["rule"], "parse-error", "{name}");
        // In the root: the run stops, as for a root that cannot be listed.
        let out = bounded(d.path(), &["h/sub"]);
        assert_eq!(out.status.code(), Some(2), "{name}: {out:?}");
        assert!(out.stdout.is_empty(), "{name}");
        assert_eq!(
            String::from_utf8(out.stderr).unwrap(),
            format!("fusorlint: h/sub: its {name} is not a regular file of at most 1 MiB\n")
        );
    }
}

#[cfg(unix)]
#[test]
fn an_ignore_file_that_is_a_link_is_not_read() {
    for name in [".gitignore", ".ignore"] {
        let d = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let target = elsewhere.path().join("ignored");
        std::fs::write(&target, "*.gen.ts\n").unwrap();
        let h = d.path().join("h");
        std::fs::create_dir_all(h.join("linked")).unwrap();
        std::fs::create_dir_all(h.join("plain")).unwrap();
        let broken = "export const a = ;\n";
        std::fs::write(h.join("linked/a.ts"), broken).unwrap();
        std::fs::write(h.join("linked/b.gen.ts"), broken).unwrap();
        std::fs::write(h.join("plain/c.ts"), broken).unwrap();
        std::fs::write(h.join("plain/d.gen.ts"), broken).unwrap();
        std::os::unix::fs::symlink(&target, h.join("linked").join(name)).unwrap();
        // A real ignore file beside it is read.
        std::fs::write(h.join("plain").join(name), "*.gen.ts\n").unwrap();
        // In a folder below the root: the folder gets a parse-error, and no
        // file in it is scanned.
        let out = bounded(d.path(), &["h", "--format", "json"]);
        assert_eq!(out.status.code(), Some(0), "{name}: {out:?}");
        let found: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let mut found: Vec<(&str, &str)> = found
            .as_array()
            .unwrap()
            .iter()
            .map(|f| (f["path"].as_str().unwrap(), f["rule"].as_str().unwrap()))
            .collect();
        found.sort();
        assert_eq!(
            found,
            [("h/linked", "parse-error"), ("h/plain/c.ts", "parse-error")],
            "{name}"
        );
        // In the root: the run stops.
        let out = bounded(d.path(), &["h/linked"]);
        assert_eq!(out.status.code(), Some(2), "{name}: {out:?}");
        assert!(out.stdout.is_empty(), "{name}");
        assert_eq!(
            String::from_utf8(out.stderr).unwrap(),
            format!("fusorlint: h/linked: its {name} is not a regular file of at most 1 MiB\n")
        );
    }
}

#[test]
fn options_before_a_subcommand_reach_it() {
    let out = fusorlint()
        .args(["--format", "json", "rules"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        stdout_of(&["rules"])
    );
    let out = fusorlint()
        .args(["--max-severity-ok", "info", "explain", "ts/override"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        stdout_of(&["explain", "ts/override"])
    );
}

#[test]
fn a_folder_named_scan_worker_is_scanned_like_any_folder() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("scan-worker")).unwrap();
    std::fs::write(d.path().join("scan-worker/a.ts"), "export const a = 1;\n").unwrap();
    fusorlint()
        .current_dir(d.path())
        .arg("scan-worker")
        .write_stdin("")
        .timeout(std::time::Duration::from_secs(10))
        .assert()
        .code(0)
        .stdout("no findings in 1 file\n");
}

#[test]
fn the_help_says_which_configuration_applies_to_several_paths() {
    let help = stdout_of(&["--help"]);
    assert!(
        help.contains("The fusorlint.toml of the first PATH applies to all of them"),
        "{help}"
    );
    assert!(!help.contains("scan-worker"), "{help}");
}
