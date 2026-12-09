//! The sample project: every finding of a run on it, by rule, file and
//! line, and the lines that look like findings and must give none.

use assert_cmd::Command;
use fusorlint_core::rules;
use std::path::PathBuf;

/// The sample project, relative to the workspace root.
const SAMPLE: &str = "tests/fixtures/sample-project";

/// Every finding of a run on the sample project: rule, file below the
/// project, line and severity. In the order the tool prints them.
const FINDINGS: [(&str, &str, u32, &str); 16] = [
    ("cfg/evm-version", "foundry.toml", 7, "info"),
    ("cfg/fork", "foundry.toml", 13, "info"),
    ("cfg/key-in-config", "foundry.toml", 22, "error"),
    ("ts/plain-http-transport", "scripts/client.ts", 5, "info"),
    ("ts/multicall", "scripts/client.ts", 6, "warning"),
    ("ts/public-env-key", "scripts/client.ts", 11, "warning"),
    ("ts/websocket", "scripts/client.ts", 15, "warning"),
    ("ts/unlisted-action", "scripts/events.ts", 21, "error"),
    ("ts/node-signing", "scripts/register.ts", 21, "error"),
    // The client is imported from a file of the project, which the tool
    // cannot place.
    ("ts/override", "scripts/register.ts", 33, "warning"),
    ("ts/key-in-url", "scripts/report.ts", 9, "error"),
    ("ts/unlisted-action", "scripts/report.ts", 14, "error"),
    ("ts/unlisted-method", "scripts/report.ts", 16, "error"),
    ("parse-error", "scripts/watch.ts", 11, "warning"),
    ("sol/well-known-address", "src/Batcher.sol", 22, "warning"),
    ("sol/event-without-view", "src/Registry.sol", 22, "info"),
];

/// What `--include-tests` adds: the findings in `test/`, and no other.
const TEST_FINDINGS: [(&str, &str, u32, &str); 2] = [
    (
        "sol/well-known-address",
        "test/Batcher.t.sol",
        17,
        "warning",
    ),
    ("ts/unlisted-action", "test/events.test.ts", 10, "error"),
];

/// Lines that look like a finding and must give none: file, line, and a
/// piece of the line, so that the list cannot drift from the files.
const LOOK_ALIKES: [(&str, u32, &str); 20] = [
    // A local node is not a fork of another network.
    (
        "foundry.toml",
        9,
        r#"eth_rpc_url = "http://localhost:8545""#,
    ),
    // A fork switched off by a disable comment on the line before.
    (
        "foundry.toml",
        18,
        r#"eth_rpc_url = "https://rpc.example/mainnet""#,
    ),
    // A URL without a key.
    ("foundry.toml", 21, r#"local = "http://localhost:8545""#),
    // A URL written out, not taken from the environment.
    (
        "scripts/client.ts",
        19,
        r#"transport: http("http://localhost:8545"),"#,
    ),
    // Multicall batching switched off.
    ("scripts/client.ts", 20, "batch: { multicall: false },"),
    // A public variable that holds no key and reaches no transport.
    ("scripts/client.ts", 24, "process.env.NEXT_PUBLIC_CHAIN_ID"),
    // A local account signs in the process.
    ("scripts/register.ts", 15, "account: privateKeyToAccount("),
    // A read without an override.
    ("scripts/register.ts", 36, "await client.readContract({"),
    // A browser wallet, which signs the transaction it sends.
    (
        "app/pay.ts",
        6,
        r#"account: "0x3a9c7e5b1d2f4a6c8e0b9d7f5a3c1e2b4d6f8a0c","#,
    ),
    ("app/pay.ts", 9, "return wallet.sendTransaction("),
    // A getLogs of the file's own, in a file that imports no library.
    ("app/history.ts", 17, "return shown.getLogs();"),
    // The script's own getLogs, called and defined.
    ("scripts/events.ts", 13, "getLogs() {"),
    ("scripts/events.ts", 26, "return printed.getLogs();"),
    // A call in a comment.
    ("scripts/events.ts", 25, "// client.getLogs() in a comment"),
    // A view function, a listed method, and an ethers event that needs no log query.
    ("scripts/report.ts", 13, "await contract.ownerOf(name);"),
    (
        "scripts/report.ts",
        15,
        r#"provider.send("eth_chainId", [])"#,
    ),
    ("scripts/report.ts", 17, r#"provider.on("block","#),
    // A method name in a plain string, not in a request.
    ("scripts/report.ts", 19, r#"const via = "eth_getLogs";"#),
    // A well-known address in a comment.
    (
        "src/Batcher.sol",
        21,
        "// Multicall3 sits at 0xcA11bde05977b3631167028862bE2a173976CA11",
    ),
    // A method of a local test node.
    ("test/events.test.ts", 9, r#"method: "anvil_mine""#),
];

/// The workspace root, where `tests/fixtures` lives.
fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The tool, run from the workspace root on the sample project with a
/// relative path, so that no absolute path is printed.
fn run(extra: &[&str]) -> std::process::Output {
    Command::cargo_bin("fusorlint")
        .unwrap()
        .current_dir(workspace())
        .env_remove("NO_COLOR")
        .arg(SAMPLE)
        .args(extra)
        .output()
        .unwrap()
}

/// Rule, file below the sample project, line and severity of each finding
/// of a JSON run.
fn findings(extra: &[&str]) -> Vec<(String, String, u32, String)> {
    let mut args = vec!["--format", "json"];
    args.extend_from_slice(extra);
    let out = run(&args);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let prefix = format!("{SAMPLE}/");
    json.as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let path = f["path"].as_str().unwrap();
            let file = path.strip_prefix(&prefix).unwrap_or(path);
            (
                f["rule"].as_str().unwrap().to_string(),
                file.to_string(),
                u32::try_from(f["start"]["line"].as_u64().unwrap()).unwrap(),
                f["severity"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn owned(list: &[(&str, &str, u32, &str)]) -> Vec<(String, String, u32, String)> {
    list.iter()
        .map(|&(rule, file, line, severity)| {
            (
                rule.to_string(),
                file.to_string(),
                line,
                severity.to_string(),
            )
        })
        .collect()
}

#[test]
fn a_run_gives_exactly_the_pinned_findings() {
    assert_eq!(findings(&[]), owned(&FINDINGS));
}

#[test]
fn include_tests_adds_exactly_the_findings_in_the_test_folder() {
    let mut want = owned(&FINDINGS);
    want.extend(owned(&TEST_FINDINGS));
    want.sort_by(|a, b| (&a.1, a.2).cmp(&(&b.1, b.2)));
    assert_eq!(findings(&["--include-tests"]), want);
    assert!(TEST_FINDINGS
        .iter()
        .all(|(_, file, _, _)| file.starts_with("test/")));
}

#[test]
fn the_test_folder_given_to_scan_gives_exactly_the_findings_in_it() {
    let out = Command::cargo_bin("fusorlint")
        .unwrap()
        .current_dir(workspace().join(SAMPLE))
        .args(["test", "--format", "json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let found: Vec<(String, String, u32, String)> = json
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["rule"].as_str().unwrap().to_string(),
                f["path"].as_str().unwrap().to_string(),
                u32::try_from(f["start"]["line"].as_u64().unwrap()).unwrap(),
                f["severity"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(found, owned(&TEST_FINDINGS));
}

#[test]
fn every_rule_that_is_on_by_default_has_a_finding() {
    for r in rules().iter().filter(|r| r.default_on) {
        assert!(
            FINDINGS.iter().any(|(rule, _, _, _)| *rule == r.id),
            "{} has no finding in the sample project",
            r.id
        );
    }
}

#[test]
fn the_look_alikes_give_no_finding() {
    assert!(LOOK_ALIKES.len() >= 6);
    let found = findings(&["--include-tests"]);
    for (file, line, piece) in LOOK_ALIKES {
        let text = std::fs::read_to_string(workspace().join(SAMPLE).join(file)).unwrap();
        let shown = text.lines().nth(line as usize - 1).unwrap_or("");
        assert!(shown.contains(piece), "{file}:{line} is `{shown}`");
        assert!(
            !found.iter().any(|(_, f, l, _)| f == file && *l == line),
            "{file}:{line} gives a finding"
        );
    }
}

#[test]
fn no_output_shows_the_secret_of_the_key_in_the_sample() {
    let secret = "AbCdEfGh12345678";
    for format in ["text", "json", "sarif"] {
        let out = run(&["--format", format, "--include-tests"]);
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.contains("fk_canary0000000000.…"), "{format}");
        for i in 0..=secret.len() - 8 {
            assert!(!text.contains(&secret[i..i + 8]), "{format}: {text}");
        }
    }
}
