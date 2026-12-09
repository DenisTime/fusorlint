//! A file or folder name holding control characters (an escape sequence, a
//! newline) reaches the terminal and the logs escaped: it can neither
//! rewrite what a person sees nor forge a line of findings.

use assert_cmd::Command;
use serde_sarif::sarif::Sarif;
use std::fs;
use std::path::Path;

const ESC_NAME: &str = "a\u{1b}[31mred\u{1b}[0m.ts";
const NEWLINE_NAME: &str = "b\nforged.ts:1:1 error ts-key-in-url.ts";
const BIDI_NAME: &str = "c\u{202e}st.ts";
const SEPARATOR_NAME: &str = "d\u{2028}e\u{200b}f\u{e0041}.ts";

const MULTICALL: &str = "import { createPublicClient, http } from \"viem\";\n\
export const c = createPublicClient({ transport: http(), batch: { multicall: true } });\n";

/// Writes the file, or says the platform cannot name it so.
fn try_write(path: &Path, body: &str) -> bool {
    fs::write(path, body).is_ok()
}

fn run(cwd: &Path, args: &[&str]) -> (Option<i32>, Vec<u8>, Vec<u8>) {
    let out = Command::cargo_bin("fusorlint")
        .unwrap()
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap();
    (out.status.code(), out.stdout, out.stderr)
}

/// A control, format or separator character, as far as these names use
/// them.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

/// No control byte but the newline that ends a line, and none of the
/// invisible formatting characters.
fn no_raw_control(what: &str, bytes: &[u8]) {
    let text = String::from_utf8_lossy(bytes);
    for c in text.chars() {
        let bad = hidden(c) && c != '\n';
        assert!(!bad, "{what}: raw {:?} in {text:?}", c);
    }
}

#[test]
fn names_with_control_characters_are_escaped_in_text_and_valid_in_json_and_sarif() {
    let d = tempfile::tempdir().unwrap();
    let mut names = Vec::new();
    for name in [ESC_NAME, NEWLINE_NAME, BIDI_NAME, SEPARATOR_NAME] {
        if try_write(&d.path().join(name), MULTICALL) {
            names.push(name);
        }
    }
    if names.is_empty() {
        // The platform cannot create such names.
        return;
    }
    let (code, stdout, stderr) = run(d.path(), &["."]);
    assert_eq!(code, Some(0));
    no_raw_control("text", &stdout);
    no_raw_control("stderr", &stderr);
    let text = String::from_utf8(stdout).unwrap();
    // One block of four lines and a blank line for each file, then the
    // summary: a newline in a name adds no line.
    assert_eq!(text.lines().count(), names.len() * 5 + 1, "{text}");
    for name in &names {
        let escaped: String = name
            .chars()
            .map(|c| {
                if hidden(c) {
                    format!("\\u{{{:x}}}", c as u32)
                } else {
                    c.to_string()
                }
            })
            .collect();
        assert!(
            text.contains(&format!("{escaped}:2:")),
            "{escaped} in {text}"
        );
    }

    let (_, stdout, _) = run(d.path(), &[".", "--format", "json"]);
    let json: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    let paths: Vec<&str> = json
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    for name in &names {
        assert!(paths.contains(name), "{name:?} not in {paths:?}");
    }

    let (_, stdout, _) = run(d.path(), &[".", "--format", "sarif"]);
    no_raw_control("sarif", &stdout);
    let log: Sarif = serde_json::from_slice(&stdout).unwrap();
    let results = log.runs[0].results.as_ref().unwrap();
    assert_eq!(results.len(), names.len());
}

#[test]
fn stderr_escapes_control_characters_of_paths_and_arguments() {
    let d = tempfile::tempdir().unwrap();
    let missing = format!("no/{ESC_NAME}");
    let flag = "--x\u{1b}]0;title\u{7}";
    let cases: Vec<Vec<&str>> = vec![
        vec![&missing],
        vec![flag],
        vec!["--format", "x\u{1b}[2J"],
        vec![".", "--config", &missing],
    ];
    for args in cases {
        let (code, stdout, stderr) = run(d.path(), &args);
        assert_eq!(code, Some(2), "{args:?}");
        no_raw_control("stdout", &stdout);
        no_raw_control(&format!("stderr of {args:?}"), &stderr);
        let err = String::from_utf8(stderr).unwrap();
        assert!(err.contains("\\u{1b}"), "{err}");
    }

    let folder = d.path().join("bad\u{1b}[31m");
    if fs::create_dir(&folder).is_err() {
        return;
    }
    fs::write(folder.join("fusorlint.toml"), "include_tests = 3\n").unwrap();
    let (code, _, stderr) = run(d.path(), &["bad\u{1b}[31m"]);
    assert_eq!(code, Some(2));
    no_raw_control("configuration error", &stderr);
    assert!(String::from_utf8(stderr)
        .unwrap()
        .contains("bad\\u{1b}[31m"));
}
