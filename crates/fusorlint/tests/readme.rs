//! The blocks of `README.md` that the tool itself makes: the run on the
//! sample project and the rule table. Each lies between the lines
//! `<!-- gen:NAME:start -->` and `<!-- gen:NAME:end -->`. A block that
//! differs from what the tool gives fails its test; with `UPDATE_README=1`
//! set, the test writes the block instead.

use assert_cmd::Command;
use fusorlint_core::{rules, Source};
use std::path::PathBuf;
use std::sync::Mutex;

/// The sample project, relative to the workspace root.
const SAMPLE: &str = "tests/fixtures/sample-project";

/// Held while the README is read and written, so that two tests that
/// write it do not overwrite each other.
static README: Mutex<()> = Mutex::new(());

/// The workspace root, where `README.md` and `tests/fixtures` live.
fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn markers(name: &str) -> (String, String) {
    (
        format!("<!-- gen:{name}:start -->"),
        format!("<!-- gen:{name}:end -->"),
    )
}

/// The README with `\n` line ends, the place of the block named `name`
/// (from the end of its start marker to the start of its end marker), and
/// the block without the blank lines around it.
fn read_block(name: &str) -> (String, std::ops::Range<usize>, String) {
    let readme = std::fs::read_to_string(workspace().join("README.md"))
        .unwrap()
        .replace("\r\n", "\n");
    let (start, end) = markers(name);
    let from = readme
        .find(&start)
        .unwrap_or_else(|| panic!("README.md has no line `{start}`"))
        + start.len();
    let to = from
        + readme[from..]
            .find(&end)
            .unwrap_or_else(|| panic!("README.md has no line `{end}` after `{start}`"));
    let block = readme[from..to].trim_matches('\n').to_string();
    (readme, from..to, block)
}

/// Fails when the block named `name` is not `want`; writes it instead when
/// `UPDATE_README` is set.
fn check(name: &str, want: &str) {
    let _held = README.lock().unwrap_or_else(|e| e.into_inner());
    let want = want.trim_matches('\n');
    let (readme, place, block) = read_block(name);
    if block == want {
        return;
    }
    if std::env::var_os("UPDATE_README").is_some() {
        let mut updated = readme;
        updated.replace_range(place, &format!("\n\n{want}\n\n"));
        std::fs::write(workspace().join("README.md"), updated).unwrap();
        return;
    }
    panic!(
        "the block `{name}` of README.md differs from what the tool gives; run the \
         tests with UPDATE_README=1 to write it. It should read:\n\n{want}\n"
    );
}

/// The tool's text output on the sample project, run from the workspace
/// root as the README shows it.
fn sample_run() -> String {
    let out = Command::cargo_bin("fusorlint")
        .unwrap()
        .current_dir(workspace())
        .env_remove("NO_COLOR")
        .arg(SAMPLE)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(!text.contains('\u{1b}'), "{text}");
    text
}

/// The rule table, one row for each rule of `rules()`.
fn rule_table() -> String {
    let mut out =
        String::from("| Rule | Severity | Source | What it reports |\n| --- | --- | --- | --- |\n");
    for r in rules() {
        let severity = r.severity_text();
        let severity = if r.default_on {
            severity
        } else {
            format!("{severity}, off by default")
        };
        let source = match r.source {
            Source::Docs(page) => format!("docs: {page}"),
            Source::Assumption => "assumption".to_string(),
        };
        out.push_str(&format!(
            "| `{}` | {severity} | {source} | {} |\n",
            r.id,
            r.summary.replace('|', "\\|")
        ));
    }
    out
}

#[test]
fn the_sample_run_in_the_readme_is_the_tool_s_output() {
    check("sample-run", &format!("```text\n{}```", sample_run()));
}

#[test]
fn the_rule_table_in_the_readme_is_the_tool_s_rule_table() {
    check("rules", &rule_table());
}

#[test]
fn the_readme_recommends_no_package() {
    let readme = std::fs::read_to_string(workspace().join("README.md")).unwrap();
    assert!(!readme.to_lowercase().contains("fusorkit"));
}

#[test]
fn the_rule_table_has_a_row_for_each_rule() {
    let table = rule_table();
    assert_eq!(table.lines().count(), 2 + rules().len());
    for r in rules() {
        assert!(table.contains(&format!("| `{}` |", r.id)), "{}", r.id);
    }
}
