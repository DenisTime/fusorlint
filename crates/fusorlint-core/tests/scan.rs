//! The scan of a whole tree: every kind of file, disable comments, rule
//! switches and severities, and files that cannot be read.

use fusorlint_core::config::{Config, RuleSetting};
use fusorlint_core::{scan, Finding, Severity};
use std::fs;
use std::path::{Path, PathBuf};

fn write(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

const APP: &str = r#"import { createPublicClient, http } from "viem";
export const client = createPublicClient({ transport: http(), batch: { multicall: true } });
// fusorlint-disable-next-line ts/multicall
export const quiet = createPublicClient({ transport: http(), batch: { multicall: true } });
export const loud = await client.multicall({ contracts: [] });
export const block = await client.getBlock();
"#;

const SOL: &str = "// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

contract Helpers {
    address constant MULTICALL3 = 0xcA11bde05977b3631167028862bE2a173976CA11;
}
";

const FOUNDRY: &str = "[profile.default]\neth_rpc_url = \"https://rpc.example\"\n";

const HARDHAT: &str =
    "export default { solidity: { version: \"0.8.24\", settings: { evmVersion: \"cancun\" } } };\n";

/// A tree with one file of each kind.
fn tree() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "src/app.ts", APP);
    write(d.path(), "contracts/Helpers.sol", SOL);
    write(d.path(), "foundry.toml", FOUNDRY);
    write(d.path(), "hardhat.config.ts", HARDHAT);
    d
}

fn run(root: &Path, config: &Config) -> Vec<Finding> {
    scan(&[root.to_path_buf()], config)
}

fn with_rules(rules: &[(&str, RuleSetting)]) -> Config {
    Config {
        rules: rules.iter().map(|(id, s)| (id.to_string(), *s)).collect(),
        ..Config::default()
    }
}

/// (file below the root, line, rule) of each finding.
fn places(root: &Path, found: &[Finding]) -> Vec<(String, u32, &'static str)> {
    found
        .iter()
        .map(|f| {
            let rel = f.path.strip_prefix(root).unwrap();
            let rel = rel.to_string_lossy().replace('\\', "/");
            (rel, f.start.line, f.rule)
        })
        .collect()
}

fn lines_of(found: &[Finding], rule: &str) -> Vec<u32> {
    found
        .iter()
        .filter(|f| f.rule == rule)
        .map(|f| f.start.line)
        .collect()
}

#[test]
fn every_kind_of_file_is_scanned_and_the_findings_come_back_sorted() {
    let d = tree();
    let found = run(d.path(), &Config::default());
    let mut sorted = found.clone();
    sorted.sort_by(|a, b| (&a.path, a.start, a.rule).cmp(&(&b.path, b.start, b.rule)));
    assert_eq!(found, sorted);
    let got = places(d.path(), &found);
    for want in [
        (
            "contracts/Helpers.sol".to_string(),
            5,
            "sol/well-known-address",
        ),
        ("foundry.toml".to_string(), 2, "cfg/fork"),
        ("hardhat.config.ts".to_string(), 1, "cfg/evm-version"),
        ("src/app.ts".to_string(), 2, "ts/multicall"),
        ("src/app.ts".to_string(), 5, "ts/multicall"),
    ] {
        assert!(got.contains(&want), "{want:?} not in {got:#?}");
    }
}

#[test]
fn a_disable_comment_removes_the_finding_of_the_next_line() {
    let d = tree();
    let found = run(d.path(), &Config::default());
    assert_eq!(lines_of(&found, "ts/multicall"), [2, 5]);
}

#[test]
fn a_disable_comment_in_foundry_toml_starts_with_a_hash() {
    let d = tree();
    write(
        d.path(),
        "foundry.toml",
        "[profile.default]\n# fusorlint-disable-next-line cfg/fork\neth_rpc_url = \"https://rpc.example\"\n",
    );
    let found = run(d.path(), &Config::default());
    assert!(lines_of(&found, "cfg/fork").is_empty(), "{found:#?}");
}

#[test]
fn a_disable_comment_never_removes_a_parse_error() {
    for (rel, src) in [
        (
            "a.ts",
            "export const a = 1;\n// fusorlint-disable-next-line\nconst x;\n",
        ),
        (
            "b.ts",
            "export const a = 1;\n// fusorlint-disable-next-line parse-error\nconst x;\n",
        ),
        (
            "C.sol",
            "contract C {\n    // fusorlint-disable-next-line\n    uint x = 5 emit;\n}\n",
        ),
        (
            "D.sol",
            "contract D {\n    // fusorlint-disable-next-line parse-error sol/well-known-address\n    uint x = 5 emit;\n}\n",
        ),
        (
            "foundry.toml",
            "[profile.default]\n# fusorlint-disable-next-line\nsrc = \n",
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), rel, src);
        let found = run(d.path(), &Config::default());
        let lines = lines_of(&found, "parse-error");
        assert_eq!(lines, [3], "{rel}: {found:#?}");
        // Only the switch of `[rules]` turns it off.
        let off = run(d.path(), &with_rules(&[("parse-error", RuleSetting::Off)]));
        assert!(off.is_empty(), "{rel}: {off:#?}");
    }
}

#[test]
fn a_finding_on_a_receiver_that_cannot_be_placed_is_never_raised_to_an_error() {
    let d = tempfile::tempdir().unwrap();
    write(
        d.path(),
        "a.ts",
        "import { createPublicClient, http } from \"viem\";\n\
         const c = createPublicClient({ transport: http() });\n\
         export const logs = await c.getLogs({});\n\
         export function f(s) { return s.getLogs({}); }\n",
    );
    let graded = |setting: Option<RuleSetting>| -> Vec<(u32, Severity)> {
        let config = match setting {
            Some(s) => with_rules(&[("ts/unlisted-action", s)]),
            None => Config::default(),
        };
        run(d.path(), &config)
            .iter()
            .filter(|f| f.rule == "ts/unlisted-action")
            .map(|f| (f.start.line, f.severity))
            .collect()
    };
    use Severity::{Error, Info, Warning};
    assert_eq!(graded(None), [(3, Error), (4, Warning)]);
    assert_eq!(graded(Some(RuleSetting::Error)), [(3, Error), (4, Warning)]);
    assert_eq!(
        graded(Some(RuleSetting::Warning)),
        [(3, Warning), (4, Warning)]
    );
    assert_eq!(graded(Some(RuleSetting::Info)), [(3, Info), (4, Info)]);
    assert_eq!(graded(Some(RuleSetting::Off)), []);
}

#[test]
fn at_most_a_hundred_findings_of_a_rule_are_kept_for_a_file() {
    let d = tempfile::tempdir().unwrap();
    // Lines 3 to 122: calls on receivers that cannot be placed (warnings);
    // lines 123 to 147: calls on a client (errors); then multicall twice.
    let mut src = String::from(
        "import { createPublicClient, http } from \"viem\";\n\
         const c = createPublicClient({ transport: http() });\n",
    );
    for _ in 0..120 {
        src.push_str("export function f(s) { return s.getLogs({}); }\n");
    }
    for _ in 0..25 {
        src.push_str("c.getLogs({});\n");
    }
    src.push_str(
        "export const m = createPublicClient({ transport: http(), batch: { multicall: true } });\n",
    );
    src.push_str(
        "export const n = createPublicClient({ transport: http(), batch: { multicall: true } });\n",
    );
    write(d.path(), "a.ts", &src);
    let found = run(d.path(), &Config::default());
    let logs: Vec<&Finding> = found
        .iter()
        .filter(|f| f.rule == "ts/unlisted-action")
        .collect();
    assert_eq!(logs.len(), 101);
    // The extra finding: at the file's first line, of the rule, at the
    // highest severity of those it stands for.
    let extra = logs[0];
    assert_eq!((extra.start.line, extra.start.column), (1, 1));
    assert_eq!(
        extra.message,
        "This file has 45 more findings of this rule; only the first 100 are shown."
    );
    assert_eq!(extra.severity, Severity::Error);
    // The first hundred by position.
    let lines: Vec<u32> = logs[1..].iter().map(|f| f.start.line).collect();
    assert_eq!(lines, (3..=102).collect::<Vec<u32>>());
    assert!(logs[1..].iter().all(|f| f.severity == Severity::Warning));
    // A rule below the limit keeps all its findings.
    assert_eq!(lines_of(&found, "ts/multicall"), [148, 149]);
    // At the limit, no extra finding.
    let at_limit: String = src.lines().take(102).map(|l| format!("{l}\n")).collect();
    write(d.path(), "a.ts", &at_limit);
    let found = run(d.path(), &Config::default());
    assert_eq!(lines_of(&found, "ts/unlisted-action").len(), 100);
    assert!(found.iter().all(|f| f.start.line > 1), "{found:#?}");
}

#[test]
fn a_rule_switched_off_gives_no_finding() {
    let d = tree();
    let found = run(d.path(), &with_rules(&[("ts/multicall", RuleSetting::Off)]));
    assert!(lines_of(&found, "ts/multicall").is_empty(), "{found:#?}");
    assert!(!lines_of(&found, "cfg/fork").is_empty());
}

#[test]
fn a_raised_severity_is_applied_and_an_assumption_stops_at_warning() {
    let d = tree();
    let config = with_rules(&[
        ("ts/multicall", RuleSetting::Error),
        ("cfg/fork", RuleSetting::Error),
        ("sol/well-known-address", RuleSetting::Error),
        ("cfg/evm-version", RuleSetting::Error),
    ]);
    let found = run(d.path(), &config);
    let severity = |rule: &str| {
        let all: Vec<Severity> = found
            .iter()
            .filter(|f| f.rule == rule)
            .map(|f| f.severity)
            .collect();
        assert!(!all.is_empty(), "no {rule}");
        assert!(all.windows(2).all(|w| w[0] == w[1]));
        all[0]
    };
    assert_eq!(severity("cfg/fork"), Severity::Error);
    assert_eq!(severity("ts/multicall"), Severity::Warning);
    assert_eq!(severity("sol/well-known-address"), Severity::Warning);
    assert_eq!(severity("cfg/evm-version"), Severity::Warning);
}

#[test]
fn a_lowered_severity_is_applied() {
    let d = tree();
    let found = run(
        d.path(),
        &with_rules(&[("ts/multicall", RuleSetting::Info)]),
    );
    assert!(found
        .iter()
        .filter(|f| f.rule == "ts/multicall")
        .all(|f| f.severity == Severity::Info));
}

#[test]
fn a_rule_off_by_default_runs_when_given_a_severity() {
    let d = tree();
    let found = run(d.path(), &Config::default());
    assert!(lines_of(&found, "ts/filtered-read").is_empty());
    let found = run(
        d.path(),
        &with_rules(&[("ts/filtered-read", RuleSetting::Info)]),
    );
    assert_eq!(lines_of(&found, "ts/filtered-read").len(), 1, "{found:#?}");
}

#[test]
fn a_hardhat_config_goes_through_the_configuration_rules_only() {
    let d = tempfile::tempdir().unwrap();
    write(
        d.path(),
        "hardhat.config.ts",
        "export default { networks: { f: { url: \"https://g.example/rpc/fk_canary0000000000.AbCdEfGh12345678\" } } };\n",
    );
    let found = run(d.path(), &Config::default());
    let rules: Vec<&str> = found.iter().map(|f| f.rule).collect();
    assert_eq!(rules, ["cfg/key-in-config"], "{found:#?}");
}

/// The findings of `parse-error` for one file below the root.
fn parse_errors_of<'f>(root: &Path, found: &'f [Finding], rel: &str) -> Vec<&'f Finding> {
    found
        .iter()
        .filter(|f| f.rule == "parse-error" && f.path == root.join(rel))
        .collect()
}

/// The other files of the tree still give their findings.
fn the_rest_is_still_scanned(found: &[Finding]) {
    for rule in ["ts/multicall", "sol/well-known-address", "cfg/fork"] {
        assert!(
            found.iter().any(|f| f.rule == rule),
            "no {rule}: {found:#?}"
        );
    }
}

#[test]
fn a_file_that_is_not_utf8_gives_one_parse_error_and_the_run_goes_on() {
    let d = tree();
    fs::write(d.path().join("src/bad.ts"), [b'a', 0xff, 0xfe, b'\n']).unwrap();
    let found = run(d.path(), &Config::default());
    let bad = parse_errors_of(d.path(), &found, "src/bad.ts");
    assert_eq!(bad.len(), 1, "{found:#?}");
    assert!(
        bad[0].message.contains("not UTF-8 text"),
        "{}",
        bad[0].message
    );
    assert_eq!(bad[0].severity, Severity::Warning);
    the_rest_is_still_scanned(&found);
}

#[test]
fn a_file_over_four_megabytes_is_skipped_with_one_parse_error() {
    let d = tree();
    let big = "// filler\n".repeat(4 * 1024 * 1024 / 10 + 1);
    assert!(big.len() > 4 * 1024 * 1024);
    write(d.path(), "src/big.ts", &big);
    let found = run(d.path(), &Config::default());
    let bad = parse_errors_of(d.path(), &found, "src/big.ts");
    assert_eq!(bad.len(), 1, "{found:#?}");
    assert!(
        bad[0].message.contains("larger than 4 MiB"),
        "{}",
        bad[0].message
    );
    assert_eq!(
        bad[0].instead,
        "Exclude the file in fusorlint.toml, or split it."
    );
    the_rest_is_still_scanned(&found);
}

#[test]
fn a_file_that_nests_too_deeply_is_refused_and_the_run_goes_on() {
    let d = tree();
    let deep = format!(
        "export const x = {};\n",
        "[".repeat(2001) + &"]".repeat(2001)
    );
    write(d.path(), "src/deep.ts", &deep);
    write(d.path(), "contracts/Deep.sol", &"(".repeat(100_000));
    write(
        d.path(),
        "foundry.toml",
        &format!("x = {}\n", "[".repeat(50_000)),
    );
    let found = run(d.path(), &Config::default());
    for rel in ["src/deep.ts", "contracts/Deep.sol", "foundry.toml"] {
        let bad = parse_errors_of(d.path(), &found, rel);
        assert_eq!(bad.len(), 1, "{rel}: {found:#?}");
        assert!(
            bad[0].message.contains("nests too deeply"),
            "{}",
            bad[0].message
        );
    }
    for rule in ["ts/multicall", "sol/well-known-address"] {
        assert!(found.iter().any(|f| f.rule == rule), "no {rule}");
    }
}

#[test]
fn nesting_up_to_the_limit_is_parsed() {
    let d = tempfile::tempdir().unwrap();
    let src = format!(
        "export const x = {};\n",
        "[".repeat(2000) + &"]".repeat(2000)
    );
    write(d.path(), "a.ts", &src);
    let found = run(d.path(), &Config::default());
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn parse_errors_of_the_tool_respect_the_rule_switch() {
    let d = tree();
    fs::write(d.path().join("src/bad.ts"), [0xff]).unwrap();
    write(d.path(), "src/deep.ts", &"[".repeat(3000));
    let found = run(d.path(), &with_rules(&[("parse-error", RuleSetting::Off)]));
    assert!(found.iter().all(|f| f.rule != "parse-error"), "{found:#?}");
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_opened_gives_one_parse_error() {
    use std::os::unix::fs::PermissionsExt;
    let d = tree();
    let locked = d.path().join("src/locked.ts");
    fs::write(&locked, "export const a = 1;\n").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&locked).is_ok() {
        // Running as a user that reads everything: nothing to check.
        return;
    }
    let found = run(d.path(), &Config::default());
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o600)).unwrap();
    let bad = parse_errors_of(d.path(), &found, "src/locked.ts");
    assert_eq!(bad.len(), 1, "{found:#?}");
    assert!(
        bad[0].message.contains("permission denied"),
        "{}",
        bad[0].message
    );
    the_rest_is_still_scanned(&found);
}

/// A script whose only library signal comes from the relative import
/// `./client`, and that file.
const USES_NEIGHBOUR: &str = "import { client } from \"./client\";\n\
export const logs = await client.request({ method: \"eth_getLogs\" });\n";
const CLIENT: &str = "import { createPublicClient, http } from \"viem\";\n\
export const client = createPublicClient({ transport: http() });\n";

#[test]
fn a_neighbour_inside_the_root_gives_its_signal() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "app.ts", USES_NEIGHBOUR);
    write(d.path(), "client.ts", CLIENT);
    let found = run(d.path(), &Config::default());
    assert_eq!(lines_of(&found, "ts/unlisted-method"), [2], "{found:#?}");
}

#[test]
fn a_neighbour_outside_the_roots_is_not_read() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("project");
    write(
        &root,
        "app.ts",
        USES_NEIGHBOUR.replace("./client", "../client").as_str(),
    );
    write(d.path(), "client.ts", CLIENT);
    let found = run(&root, &Config::default());
    assert!(
        lines_of(&found, "ts/unlisted-method").is_empty(),
        "{found:#?}"
    );
    // Given as a second root, the same file is read.
    let found = scan(
        &[root.clone(), d.path().join("client.ts")],
        &Config::default(),
    );
    assert_eq!(lines_of(&found, "ts/unlisted-method"), [2], "{found:#?}");
}

#[cfg(unix)]
#[test]
fn a_link_that_leads_out_of_the_root_is_not_followed_for_a_neighbour() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("project");
    write(&root, "app.ts", USES_NEIGHBOUR);
    write(d.path(), "outside/client.ts", CLIENT);
    std::os::unix::fs::symlink(d.path().join("outside/client.ts"), root.join("client.ts")).unwrap();
    let found = run(&root, &Config::default());
    assert!(
        lines_of(&found, "ts/unlisted-method").is_empty(),
        "{found:#?}"
    );
}

#[test]
fn a_neighbour_that_nests_too_deeply_gives_no_signal() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "app.ts", USES_NEIGHBOUR);
    write(
        d.path(),
        "client.ts",
        &format!("{CLIENT}export const x = {};\n", "[".repeat(3000)),
    );
    let found = run(d.path(), &with_rules(&[("parse-error", RuleSetting::Off)]));
    assert!(
        lines_of(&found, "ts/unlisted-method").is_empty(),
        "{found:#?}"
    );
}

#[test]
fn several_roots_are_scanned_and_sorted_together() {
    let a = tree();
    let b = tree();
    let roots: Vec<PathBuf> = vec![b.path().to_path_buf(), a.path().to_path_buf()];
    let found = scan(&roots, &Config::default());
    let mut sorted = found.clone();
    sorted.sort_by(|x, y| (&x.path, x.start, x.rule).cmp(&(&y.path, y.start, y.rule)));
    assert_eq!(found, sorted);
    assert_eq!(lines_of(&found, "ts/multicall"), [2, 5, 2, 5]);
}

#[test]
fn many_short_statements_are_parsed() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", &"a;\n".repeat(99_000));
    let found = run(d.path(), &Config::default());
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn the_severity_of_parse_error_applies_to_the_tool_s_own() {
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("bad.ts"), [0xff]).unwrap();
    write(d.path(), "deep.ts", &"[".repeat(3000));
    let found = run(d.path(), &with_rules(&[("parse-error", RuleSetting::Info)]));
    assert_eq!(found.len(), 2, "{found:#?}");
    assert!(found.iter().all(|f| f.severity == Severity::Info));
}

/// No `parse-error` of any kind for the files of `d`.
fn parsed_without_error(d: &Path) {
    let found = run(d, &with_rules(&[("parse-error", RuleSetting::Warning)]));
    let errors: Vec<&Finding> = found.iter().filter(|f| f.rule == "parse-error").collect();
    assert!(errors.is_empty(), "{errors:#?}");
}

#[test]
fn a_two_megabyte_minified_bundle_is_parsed() {
    let d = tempfile::tempdir().unwrap();
    let mut bundle = String::from("\"use strict\";");
    let mut i = 0;
    while bundle.len() < 2 * 1024 * 1024 {
        bundle.push_str(&format!(
            "function a{i}(b,c){{var d=b+c,e=d/2;if(d>10){{return d*2}}for(var f=0;f<d;f++){{c+=f}}\
             return/\\d+/.test(String(c))?c:e}}var x{i}=a{i}(1,2),y{i}={{k:\"s{i}\",j:[1,2,3],\
             m:function(){{return this.k}}}};!function(){{x{i}++}}();\
             const z{i}=`t${{x{i}}}`,w{i}=(x{i}>1&&x{i}<9)?\"a;b\":'c;d';"
        ));
        i += 1;
    }
    write(d.path(), "bundle.min.js", &bundle);
    parsed_without_error(d.path());
}

#[test]
fn a_long_array_an_object_on_many_lines_and_code_without_semicolons_are_parsed() {
    let d = tempfile::tempdir().unwrap();
    let elements: Vec<String> = (0..5_000)
        .map(|i| format!("{{ id: {i}, name: \"n{i}\", tags: [\"a\", \"b\"] }}"))
        .collect();
    write(
        d.path(),
        "array.ts",
        &format!("export const xs = [\n  {},\n];\n", elements.join(",\n  ")),
    );
    let lines: Vec<String> = (0..3_000)
        .map(|i| format!("  key{i}: \"value {i}\","))
        .collect();
    write(
        d.path(),
        "object.ts",
        &format!("export const o = {{\n{}\n}};\n", lines.join("\n")),
    );
    let asi: String = (0..3_000)
        .map(|i| {
            format!("const v{i} = f({i})\nlet w{i} = v{i}.x + 1\nw{i}++\nif (w{i} > 2) g(w{i})\n")
        })
        .collect();
    write(
        d.path(),
        "asi.js",
        &format!("import f from \"./f\"\nimport g from \"./g\"\n{asi}"),
    );
    parsed_without_error(d.path());
}

/// A React component of about 33 lines, numbered `i`: hooks, handlers, a
/// generic call, a template literal, a regular expression, and JSX whose
/// text and attributes hold `;`, `<`, `{`, quotes and apostrophes.
fn component(i: usize) -> String {
    r#"
type Props@I@ = { items: Item[]; onPick: (item: Item) => void };

export function Panel@I@({ items, onPick }: Props@I@) {
  const [count, setCount] = useState<number>(0);
  const [open, setOpen] = useState(false);
  const total = useMemo(() => items.reduce((a, b) => a + b.size, 0), [items]);
  const label = `${count} of ${items?.length ?? 0}`;
  useEffect(() => {
    if (count > 3 && !open) setOpen(true);
  }, [count, open]);
  const handleClick = useCallback((e: MouseEvent) => {
    e.preventDefault();
    if (/^\d+$/.test(label)) setCount((c) => c + 1);
    onPick(items[count % items.length]);
  }, [count, items, onPick, label]);
  return (
    <section className="panel" data-index={@I@} title="Total < 100; it's {not} code">
      <h2>Panel @I@: don't panic; it's "fine"</h2>
      <p>
        Total is {total} &lt; 100 when count {"<"} 3; {"{braces}"} and {'quotes'} text.
      </p>
      <ul>
        {items.map((item) => (
          <li key={item.id} onClick={handleClick}>
            {item.name} &mdash; {item.size > 10 ? "big" : "small"}; it's <b>{label}</b>
          </li>
        ))}
      </ul>
      <button type="button" disabled={count >= 5} onClick={() => setOpen(!open)}>
        {open ? "Close" : "Open"}; clicked {count} times
      </button>
    </section>
  );
}
"#
    .replace("@I@", &i.to_string())
}

/// A React module of at least `lines` lines and `bytes` bytes, ending with
/// a call that `ts/unlisted-action` flags. Returns the source and the line
/// of that call.
fn react_module(lines: usize, bytes: usize) -> (String, u32) {
    let mut src = String::from(
        "import { useCallback, useEffect, useMemo, useState } from \"react\";\n\
         import { createPublicClient, http } from \"viem\";\n\n\
         type Item = { id: string; name: string; size: number };\n",
    );
    let mut i = 0;
    while src.lines().count() < lines || src.len() < bytes {
        src.push_str(&component(i));
        i += 1;
    }
    src.push_str("\nconst client = createPublicClient({ transport: http() });\n");
    let line = src.lines().count() as u32 + 1;
    src.push_str("export const logs = await client.getLogs();\n");
    (src, line)
}

#[test]
fn a_react_file_of_six_thousand_lines_is_parsed_and_its_findings_found() {
    let d = tempfile::tempdir().unwrap();
    let (src, line) = react_module(6_000, 0);
    write(d.path(), "src/Panels.tsx", &src);
    let found = run(
        d.path(),
        &with_rules(&[("parse-error", RuleSetting::Warning)]),
    );
    let errors: Vec<&Finding> = found.iter().filter(|f| f.rule == "parse-error").collect();
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(lines_of(&found, "ts/unlisted-action"), [line], "{found:#?}");
}

#[test]
fn a_react_file_of_three_hundred_kilobytes_is_parsed() {
    let d = tempfile::tempdir().unwrap();
    let (src, line) = react_module(0, 300 * 1024);
    write(d.path(), "src/Panels.tsx", &src);
    let found = run(d.path(), &Config::default());
    assert!(found.iter().all(|f| f.rule != "parse-error"), "{found:#?}");
    assert_eq!(lines_of(&found, "ts/unlisted-action"), [line]);
}

#[test]
fn a_large_script_with_shifts_is_parsed() {
    let d = tempfile::tempdir().unwrap();
    let mut src = String::from("let value = 0, integer = 7, shift = 3;\n");
    while src.len() < 1_200_000 {
        src.push_str("value |= (integer & 31) << shift;\n");
    }
    write(d.path(), "bits.js", &src);
    parsed_without_error(d.path());
}

#[test]
fn a_generic_arrow_in_tsx_followed_by_eight_thousand_lines_is_parsed() {
    let d = tempfile::tempdir().unwrap();
    let mut src = String::from("export const first = <T,>(x: T) => x;\n");
    for i in 0..8_000 {
        src.push_str(&format!(
            "export const v{i} = first({{ id: {i}, name: \"n{i}\", tags: [\"a\", \"b\"] }});\n"
        ));
    }
    write(d.path(), "generic.tsx", &src);
    parsed_without_error(d.path());
}

#[test]
fn a_react_file_of_three_thousand_lines_with_a_generic_arrow_is_parsed() {
    let d = tempfile::tempdir().unwrap();
    let (src, line) = react_module(3_000, 0);
    let src = format!("const pick = <T,>(xs: T[]): T => xs[0];\n{src}");
    write(d.path(), "src/Panels.tsx", &src);
    let found = run(
        d.path(),
        &with_rules(&[("parse-error", RuleSetting::Warning)]),
    );
    let errors: Vec<&Finding> = found.iter().filter(|f| f.rule == "parse-error").collect();
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(lines_of(&found, "ts/unlisted-action"), [line + 1]);
}

#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_listed_gives_one_parse_error_at_the_folder() {
    use std::os::unix::fs::PermissionsExt;
    let d = tree();
    write(d.path(), "src/locked/inner.ts", APP);
    let locked = d.path().join("src/locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let readable = fs::read_dir(&locked).is_ok();
    let found = run(d.path(), &Config::default());
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    if readable {
        return;
    }
    let bad = parse_errors_of(d.path(), &found, "src/locked");
    assert_eq!(bad.len(), 1, "{found:#?}");
    assert_eq!(
        bad[0].message,
        "This folder could not be listed, so the files in it were not scanned."
    );
    the_rest_is_still_scanned(&found);
}

#[cfg(unix)]
#[test]
fn a_file_whose_name_is_not_utf8_gives_one_parse_error() {
    use std::os::unix::ffi::OsStrExt;
    let d = tree();
    let odd = d
        .path()
        .join(std::ffi::OsStr::from_bytes(b"src/odd\xff.ts"));
    if fs::write(&odd, APP).is_err() {
        return;
    }
    let found = run(d.path(), &Config::default());
    let bad: Vec<&Finding> = found.iter().filter(|f| f.path == odd).collect();
    assert_eq!(bad.len(), 1, "{found:#?}");
    assert_eq!(bad[0].rule, "parse-error");
    assert_eq!(
        bad[0].message,
        "This file's name is not UTF-8 text, so it was not read and no rule ran on it."
    );
    the_rest_is_still_scanned(&found);
}

#[test]
fn declaration_files_of_every_extension_are_read_as_declarations() {
    // A constant without a value and a function without a body parse in a
    // declaration file only.
    let declarations = "export const x: number;\nexport function f(a: string): void;\n";
    let d = tempfile::tempdir().unwrap();
    for name in ["a.d.ts", "b.d.mts", "c.d.cts"] {
        write(d.path(), name, declarations);
    }
    parsed_without_error(d.path());
    // The same text outside a declaration file does not parse.
    write(d.path(), "e.mts", declarations);
    let found = run(d.path(), &Config::default());
    assert_eq!(parse_errors_of(d.path(), &found, "e.mts").len(), 1);
}
