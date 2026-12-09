//! The three output formats on the same tree.

use assert_cmd::Command;
use serde_sarif::sarif::{ResultLevel, Sarif};
use std::path::PathBuf;

const PROJECT: &str = "tests/fixtures/cli/project";

/// The tool's standard output on the sample tree, run from the workspace
/// root with a relative path, so that no absolute path is printed.
fn output(format: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = Command::cargo_bin("fusorlint")
        .unwrap()
        .current_dir(root)
        .env_remove("NO_COLOR")
        .args([PROJECT, "--format", format])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

/// Neither the fixture's secret nor any 8-character piece of it.
fn no_piece_of_the_secret(text: &str) {
    let secret = "AbCdEfGh12345678";
    for i in 0..=secret.len() - 8 {
        assert!(!text.contains(&secret[i..i + 8]), "{text}");
    }
}

#[test]
fn text() {
    let text = output("text");
    no_piece_of_the_secret(&text);
    assert!(!text.contains('\u{1b}'));
    insta::assert_snapshot!(text);
}

#[test]
fn json() {
    let json = output("json");
    no_piece_of_the_secret(&json);
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert!(parsed.as_array().is_some_and(|a| !a.is_empty()));
    insta::assert_snapshot!(json);
}

#[test]
fn sarif() {
    let sarif = output("sarif");
    no_piece_of_the_secret(&sarif);
    // The tool's version, which changes with each release, is not pinned.
    let version = format!("\"{}\"", env!("CARGO_PKG_VERSION"));
    assert_eq!(sarif.matches(&version).count(), 2, "{sarif}");
    let sarif = sarif.replace(&version, "\"[version]\"");
    insta::assert_snapshot!(sarif);
}

#[test]
fn sarif_reads_as_sarif_2_1_0_and_maps_the_severities() {
    let log: Sarif = serde_json::from_str(&output("sarif")).unwrap();
    assert_eq!(log.version, serde_json::json!("2.1.0"));
    assert_eq!(log.runs.len(), 1);
    let run = &log.runs[0];
    assert_eq!(run.tool.driver.name, "fusorlint");
    let rules = run.tool.driver.rules.as_ref().unwrap();
    assert_eq!(rules.len(), fusorlint_core::rules().len());
    let json: serde_json::Value = serde_json::from_str(&output("json")).unwrap();
    let findings = json.as_array().unwrap();
    let results = run.results.as_ref().unwrap();
    assert_eq!(results.len(), findings.len());
    for (result, finding) in results.iter().zip(findings) {
        let want = match finding["severity"].as_str().unwrap() {
            "error" => ResultLevel::Error,
            "warning" => ResultLevel::Warning,
            "info" => ResultLevel::Note,
            other => panic!("{other}"),
        };
        assert_eq!(result.level, Some(want));
        assert_eq!(result.rule_id.as_deref(), finding["rule"].as_str());
        let index = result.rule_index.unwrap() as usize;
        assert_eq!(Some(rules[index].id.as_str()), finding["rule"].as_str());
        let location = &result.locations.as_ref().unwrap()[0];
        let physical = location.physical_location.as_ref().unwrap();
        let uri = physical.artifact_location.as_ref().unwrap().uri.as_deref();
        assert_eq!(uri, finding["path"].as_str());
        let region = physical.region.as_ref().unwrap();
        assert_eq!(region.start_line, finding["start"]["line"].as_i64());
        assert_eq!(region.start_column, finding["start"]["column"].as_i64());
    }
    for level in [ResultLevel::Error, ResultLevel::Warning, ResultLevel::Note] {
        assert!(results.iter().any(|r| r.level == Some(level)), "{level:?}");
    }
}
