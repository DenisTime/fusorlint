//! Nothing the tool prints, in any format, on standard output or standard
//! error, holds a key's secret or any 8-character piece of it: not when the
//! key is in a folder name, a file name, a source file, `fusorlint.toml`, or
//! the arguments.

use assert_cmd::Command;
use std::fs;
use std::path::Path;

const KEY: &str = "fk_canary0000000000.AbCdEfGh12345678";

/// No 8-character window of the secret, nor of the secret less its first
/// character (what is left after an escape such as `\x41`).
fn no_piece_of_the_secret(what: &str, text: &str) {
    for secret in ["AbCdEfGh12345678", "bCdEfGh12345678"] {
        for piece in secret.as_bytes().windows(8) {
            let piece = std::str::from_utf8(piece).unwrap();
            assert!(!text.contains(piece), "`{piece}` shown by {what}:\n{text}");
        }
    }
}

fn write(root: &Path, rel: &str, body: impl AsRef<[u8]>) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

/// A project in a folder named after the key, whose files hold the key in
/// every place a rule, a parser or the tool's own messages could show it.
fn keyed_project(parent: &Path) -> std::path::PathBuf {
    let root = parent.join(KEY);
    write(
        &root,
        "fusorlint.toml",
        format!(
            "# {KEY}\nexclude = [\"{KEY}/skip/**\"]\n\n[rules]\n\"ts/filtered-read\" = \"info\"\n"
        ),
    );
    write(
        &root,
        &format!("{KEY}.ts"),
        format!(
            "import {{ createPublicClient, http }} from \"viem\";\n\
             // {KEY}\n\
             export const c = createPublicClient({{ transport: http(\"https://g.example/rpc/{KEY}\"), batch: {{ multicall: true }} }});\n\
             export const logs = await c.getLogs();\n\
             export const block = await c.getBlock();\n"
        ),
    );
    write(
        &root,
        &format!("src/{KEY}/broken.ts"),
        "let a = 1 \"fk_canary0000000000.\\x41bCdEfGh12345678\";\n",
    );
    write(
        &root,
        "src/escaped.tsx",
        "const a = <fk_canary0000000000.\\u0041bCdEfGh12345678></div>;\n",
    );
    write(
        &root,
        "contracts/C.sol",
        format!("contract C {{ string s = \"{KEY}\"; uint x = 5 \"{KEY}\"; }}\n"),
    );
    write(
        &root,
        "foundry.toml",
        format!("[profile.default]\neth_rpc_url = \"https://g.example/rpc/{KEY}\"\nx = \"fk_canary0000000000.\\u0041bCdEfGh12345678\"\n"),
    );
    write(
        &root,
        "hardhat.config.ts",
        format!(
            "export default {{ networks: {{ f: {{ url: \"https://g.example/rpc/{KEY}\" }} }} }};\n"
        ),
    );
    write(&root, &format!("{KEY}-latin1.ts"), [b'a', 0xff, b'\n']);
    write(
        &root,
        &format!("{KEY}-deep.ts"),
        format!("const k = \"{KEY}\";\n{}", "[".repeat(3000)),
    );
    write(
        &root,
        &format!("skip/{KEY}.ts"),
        format!("const k = \"{KEY}\";\n"),
    );
    root
}

fn run(cwd: &Path, args: &[&str]) -> (Option<i32>, String) {
    let out = Command::cargo_bin("fusorlint")
        .unwrap()
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap();
    let mut all = String::from_utf8_lossy(&out.stdout).into_owned();
    all.push_str(&String::from_utf8_lossy(&out.stderr));
    (out.status.code(), all)
}

#[test]
fn no_output_format_shows_the_secret() {
    let d = tempfile::tempdir().unwrap();
    let root = keyed_project(d.path());
    let absolute = root.to_string_lossy().into_owned();
    for format in ["text", "json", "sarif"] {
        for (cwd, path) in [(d.path(), absolute.as_str()), (d.path(), KEY)] {
            let (code, all) = run(cwd, &[path, "--format", format]);
            assert_eq!(code, Some(1), "{all}");
            no_piece_of_the_secret(format, &all);
            for rule in [
                "ts/key-in-url",
                "cfg/key-in-config",
                "parse-error",
                "ts/filtered-read",
            ] {
                assert!(all.contains(rule), "no {rule} in {format}:\n{all}");
            }
            assert!(all.contains("fk_canary0000000000.…"), "{all}");
        }
        // The file given directly, and the folder from inside it.
        let (_, all) = run(&root, &[&format!("{KEY}.ts"), "--format", format]);
        assert!(all.contains("ts/key-in-url"), "{all}");
        no_piece_of_the_secret(format, &all);
        let (_, all) = run(&root, &["--format", format]);
        assert!(all.contains("ts/key-in-url"), "{all}");
        no_piece_of_the_secret(format, &all);
    }
}

/// The findings that cross from the worker process are those of the scan in
/// this process, field for field: the path shown, the message and the
/// advice included, so what each format prints is redacted the same.
#[test]
fn the_findings_shown_are_those_of_the_scan_in_process() {
    let d = tempfile::tempdir().unwrap();
    let root = keyed_project(d.path());
    let absolute = root.to_string_lossy().into_owned();
    let out = Command::cargo_bin("fusorlint")
        .unwrap()
        .current_dir(d.path())
        .args([absolute.as_str(), "--format", "json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let config = fusorlint_core::config::load_config(&root, None).unwrap();
    let in_process = fusorlint_core::scan(&[root], &config);
    assert!(in_process.len() > 5, "{in_process:#?}");
    let want = serde_json::to_string_pretty(&in_process).unwrap() + "\n";
    assert_eq!(String::from_utf8(out.stdout).unwrap(), want);
}

#[test]
fn a_broken_configuration_does_not_show_the_secret() {
    let d = tempfile::tempdir().unwrap();
    let root = keyed_project(d.path());
    for body in [
        format!("include_tests = \"{KEY}\"\n"),
        "exclude = [\"fk_canary0000000000.\\u0041bCdEfGh12345678/[a\"]\n".to_string(),
        format!("[rules]\n\"{KEY}\" = \"off\"\n"),
    ] {
        fs::write(root.join("fusorlint.toml"), &body).unwrap();
        for format in ["text", "json", "sarif"] {
            let (code, all) = run(d.path(), &[KEY, "--format", format]);
            assert_eq!(code, Some(2), "{all}");
            no_piece_of_the_secret(&body, &all);
        }
    }
}

/// The key with `c` at each place where it once stopped the redaction:
/// between `fk_`, the ID and the dot, and in the run after the dot.
fn keys_split_by(c: char) -> [String; 4] {
    [
        format!("fk_{c}canary0000000000.AbCdEfGh12345678"),
        format!("fk_canary0000000000{c}.AbCdEfGh12345678"),
        format!("fk_canary0000000000.{c}AbCdEfGh12345678"),
        format!("fk_canary0000000000.AbCd{c}EfGh12345678"),
    ]
}

#[test]
fn a_key_split_by_a_control_or_format_character_is_not_shown() {
    for c in ['\u{1}', '\u{200b}', '\u{202e}'] {
        for key in keys_split_by(c) {
            let d = tempfile::tempdir().unwrap();
            let folder = d.path().join(&key);
            if fs::create_dir(&folder).is_err() {
                // The file system refuses such names.
                continue;
            }
            write(&folder, "a.ts", "const a = ;\n");
            for format in ["text", "json", "sarif"] {
                let (code, all) = run(d.path(), &[&key, "--format", format]);
                assert_eq!(code, Some(0), "{key:?} {format}: {all}");
                assert!(all.contains("parse-error"), "{key:?} {format}: {all}");
                no_piece_of_the_secret(&format!("{key:?} {format}"), &all);
            }
            // In an argument that names no path.
            let missing = format!("no/{key}/here");
            let (code, all) = run(d.path(), &[&missing]);
            assert_eq!(code, Some(2), "{all}");
            no_piece_of_the_secret(&format!("{missing:?}"), &all);
        }
    }
}

#[test]
fn arguments_holding_the_key_are_not_echoed_whole() {
    let d = tempfile::tempdir().unwrap();
    let flag = format!("--{KEY}");
    let missing = format!("no/{KEY}/here");
    let config = format!("{KEY}.toml");
    let cases: Vec<Vec<&str>> = vec![
        vec![&flag],
        vec!["--format", KEY],
        vec!["--max-severity-ok", KEY],
        vec!["--rule", KEY],
        vec!["--no-rule", KEY],
        vec!["explain", KEY],
        vec![&missing],
        vec![".", "--config", &config],
        vec!["rules", KEY],
    ];
    for args in cases {
        let (code, all) = run(d.path(), &args);
        assert_eq!(code, Some(2), "{args:?}: {all}");
        no_piece_of_the_secret(&format!("{args:?}"), &all);
    }
}

/// In the parser's message, a key that a control character splits is
/// redacted before the character becomes its escape.
#[test]
fn arguments_holding_a_key_split_by_a_control_character_are_not_echoed_whole() {
    let d = tempfile::tempdir().unwrap();
    let before_secret = "fk_canary0000000000.\u{1}AbCdEfGh12345678";
    let inside_secret = "fk_canary0000000000.AbCdEfGh\u{1}ZzYyXxWw98765432";
    let flag = format!("--{before_secret}");
    let cases: [&[&str]; 3] = [
        &["--format", before_secret],
        &["--max-severity-ok", inside_secret],
        &[&flag],
    ];
    for args in cases {
        let (code, all) = run(d.path(), args);
        assert_eq!(code, Some(2), "{args:?}: {all}");
        for part in ["AbCdEfGh12345678", "ZzYyXxWw98765432"] {
            for piece in part.as_bytes().windows(8) {
                let piece = std::str::from_utf8(piece).unwrap();
                assert!(!all.contains(piece), "`{piece}` shown by {args:?}:\n{all}");
            }
        }
    }
}
