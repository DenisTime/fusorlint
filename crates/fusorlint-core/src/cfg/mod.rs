//! A project's own configuration files: `foundry.toml` and
//! `hardhat.config.*`. Rules: `cfg/key-in-config`, `cfg/fork`,
//! `cfg/evm-version`.

mod foundry;
mod hardhat;

use crate::ts::{counted_keys, ScriptScan};
use crate::{Finding, LineIndex};
use std::path::Path;

const KEY_IN_CONFIG: &str = "cfg/key-in-config";
const FORK: &str = "cfg/fork";
const EVM_VERSION: &str = "cfg/evm-version";
const PARSE_ERROR: &str = "parse-error";

/// The findings of the configuration rules that `enabled` allows in a
/// `foundry.toml`.
///
/// Keys are searched in the raw text (values, comments and keys alike), so
/// a file that does not parse as TOML still gets them; when it parses, each
/// decoded string value is searched too, for a key written with an escape.
/// The settings are read from the parsed file; a file that does not parse
/// gives one `parse-error` finding beside its keys.
///
/// The parser runs in the calling thread and process, on whatever it is
/// given: it can take very long on some inputs, or overflow the thread's
/// stack on deeply nested ones, which aborts the process, and one that
/// panics is not caught here. A caller that reads files it does not trust
/// should not call this: it should scan each file through a
/// [`crate::Scanner`] in a child process that it can lose and kill, as the
/// `fusorlint` command does.
pub fn scan_foundry_toml(path: &Path, src: &str, enabled: &dyn Fn(&str) -> bool) -> Vec<Finding> {
    analyse_foundry_toml(path, src, enabled).findings
}

/// Like [`scan_foundry_toml`], and also gives the offsets at which the
/// file's `#` comments start, for the disable comments.
pub fn analyse_foundry_toml(path: &Path, src: &str, enabled: &dyn Fn(&str) -> bool) -> ScriptScan {
    foundry::scan(path, src, enabled)
}

/// The findings of the configuration rules that `enabled` allows in a
/// `hardhat.config.*`, parsed as a script. A file that does not parse gives
/// one `parse-error` finding, as a script does, and its raw text is searched
/// for keys, as a `foundry.toml` that does not parse is.
///
/// A key in a string or template literal is reported here as
/// `cfg/key-in-config`, never as `ts/key-in-url`; no rule of the script
/// scan runs here.
///
/// The parser runs in the calling thread and process, on whatever it is
/// given. Code can nest deeply enough to overflow the thread's stack, which
/// aborts the process; a parser can take very long on some inputs, and one
/// that panics is not caught here. A caller that reads files it does not
/// trust should not call this: it should scan each file through a
/// [`crate::Scanner`] in a child process that it can lose and kill, as the
/// `fusorlint` command does.
pub fn scan_hardhat_config(path: &Path, src: &str, enabled: &dyn Fn(&str) -> bool) -> Vec<Finding> {
    analyse_hardhat_config(path, src, enabled).findings
}

/// Like [`scan_hardhat_config`], and also gives the offsets at which the
/// file's comments start, for the disable comments.
pub fn analyse_hardhat_config(
    path: &Path,
    src: &str,
    enabled: &dyn Fn(&str) -> bool,
) -> ScriptScan {
    hardhat::scan(path, src, enabled)
}

// --- cfg/key-in-config ---

/// The rule table's advice, word for word.
const KEY_TABLE: &str = "keep it out of the file.";

fn key_message(key: &str) -> String {
    format!(
        "This configuration file holds a key-shaped text ({key}); if it is a key, its secret \
         travels with the repository to everyone who can read it."
    )
}

/// How to silence, in a script, a text that only has the shape of a key.
const NOT_A_KEY: &str =
    "If it is not a key, put // fusorlint-disable-next-line cfg/key-in-config on the line before \
     it.";

/// The advice for a key in a script, with `how` the way the file's tool
/// reads a value from the environment.
fn key_instead(how: &str) -> String {
    format!("Revoke this key, then {how}; {KEY_TABLE} {NOT_A_KEY}")
}

/// A `cfg/key-in-config` finding for each key of the raw text, comments
/// included, each with the advice `instead`.
fn raw_key_findings(path: &Path, src: &str, lines: &LineIndex<'_>, instead: &str) -> Vec<Finding> {
    counted_keys(src)
        .map(|(start, end)| key_finding(path, lines, start..end, &src[start..end], instead))
        .collect()
}

/// A `cfg/key-in-config` finding for `key`, over the byte range `at`.
fn key_finding(
    path: &Path,
    lines: &LineIndex<'_>,
    at: std::ops::Range<usize>,
    key: &str,
    instead: &str,
) -> Finding {
    Finding::new(
        KEY_IN_CONFIG,
        path,
        lines.position(at.start as u32),
        lines.position(at.end as u32),
        &key_message(key),
        instead,
    )
}

// --- cfg/fork ---

/// What Foundry does with `eth_rpc_url`, in short.
const FOUNDRY_FORK: &str = "eth_rpc_url is set in this profile, so forge test and forge script \
                            run against a fork of that endpoint, pinned to fork_block_number or \
                            to the latest block.";

/// The hosts of a node on this machine or beside it, whose fork reads
/// nothing from the rollup.
const LOCAL_HOSTS: [&str; 5] = [
    "localhost",
    "127.0.0.1",
    "0.0.0.0",
    "[::1]",
    "host.docker.internal",
];

/// Whether `url` is a URL (with a scheme) whose host is one of
/// [`LOCAL_HOSTS`]. An alias, an environment reference or any other URL is
/// not. Nor is a URL whose authority holds a character outside what a host,
/// a port and a bracketed IPv6 address allow (user info, a backslash, a
/// percent escape, a space): URL parsers do not agree on where its host is.
/// `cfg/fork` and `ts/node-signing` both use it.
pub(crate) fn is_local_node(url: &str) -> bool {
    let Some((_, rest)) = url.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']');
    if !authority.chars().all(allowed) {
        return false;
    }
    let host = if authority.starts_with('[') {
        authority.split_inclusive(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    LOCAL_HOSTS.iter().any(|h| h.eq_ignore_ascii_case(host))
}

/// The rule table's reason, word for word.
const FORK_WHY: &str = "Quant's documentation lists reads of other accounts' state as filtered \
                        by account, so, by the documentation, a fork may not see every account it \
                        reads.";
/// The rule table's advice, word for word.
const FORK_INSTEAD: &str =
    "Test against data you own, or check each fork read against the documentation.";

/// `what` (the sentence that says what the setting does), then what a fork
/// needs from a node and what the documentation lists.
fn fork_message(what: &str) -> String {
    format!(
        "{what} A fork needs the node to return the code, balance and storage of every account \
         it touches, yours or not, and Quant's documentation does not list such reads in full: \
         {}",
        FORK_WHY.replacen("Quant's documentation lists", "it lists", 1)
    )
}

// --- cfg/evm-version ---

/// The EVM versions newer than paris that the rule flags, oldest first.
///
/// No page of Quant's documentation names the EVM version that Fusion
/// supports: the rule table gives `cfg/evm-version` the source `assumption`,
/// and paris as the base is this tool's assumption, not a fact of a page.
/// A version not in this list (paris, an older one, one this tool does not
/// know) gives no finding.
const NEWER_THAN_PARIS: [&str; 4] = ["shanghai", "cancun", "prague", "osaka"];

/// The rule table's reason, word for word.
const EVM_ASSUMPTION: &str = "Quant's documentation does not say which EVM version Fusion \
                              supports, so this rule rests on an assumption of this tool: that \
                              bytecode built for a newer version may use opcodes the target \
                              lacks.";
/// The rule table's advice, word for word.
const EVM_INSTEAD: &str = "Check the version against what the documentation lists, or build for \
                           paris.";

/// The listed name of `version` when it is newer than paris, compared
/// without regard to case.
fn newer_than_paris(version: &str) -> Option<&'static str> {
    NEWER_THAN_PARIS
        .iter()
        .copied()
        .find(|v| v.eq_ignore_ascii_case(version))
}

/// The message names the version by its listed name, never by the file's
/// text.
fn evm_message(setting: &str, version: &'static str) -> String {
    format!("{setting} is set to {version}, newer than paris. {EVM_ASSUMPTION}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{rules, Position, Severity, Source};
    use std::path::PathBuf;

    const SECRET: &str = "AbCdEfGh12345678";
    const KEY: &str = "fk_canary0000000000.AbCdEfGh12345678";

    fn all(_: &str) -> bool {
        true
    }

    fn path_of(rel: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(rel)
    }

    /// The source of a fixture and all findings in it.
    fn scan(rel: &str) -> (String, Vec<Finding>) {
        let path = path_of(rel);
        let src = std::fs::read_to_string(&path).unwrap();
        let found = if rel.ends_with("foundry.toml") {
            scan_foundry_toml(&path, &src, &all)
        } else {
            scan_hardhat_config(&path, &src, &all)
        };
        (src, found)
    }

    /// The text a finding covers, cut at the end of its first line.
    fn text_at<'s>(src: &'s str, f: &Finding) -> &'s str {
        let line = src.lines().nth(f.start.line as usize - 1).unwrap();
        let byte = |col: u32| {
            line.char_indices()
                .nth(col as usize - 1)
                .map_or(line.len(), |(b, _)| b)
        };
        let end = if f.end.line == f.start.line {
            byte(f.end.column)
        } else {
            line.len()
        };
        &line[byte(f.start.column)..end]
    }

    /// (rule, line, covered text) of each finding.
    fn summary<'s>(src: &'s str, found: &[Finding]) -> Vec<(&'static str, u32, &'s str)> {
        found
            .iter()
            .map(|f| (f.rule, f.start.line, text_at(src, f)))
            .collect()
    }

    fn no_secret_anywhere(found: &[Finding]) {
        for f in found {
            for text in [
                format!("{f:?}"),
                serde_json::to_string(f).unwrap(),
                f.message.clone(),
                f.instead.clone(),
            ] {
                for piece in SECRET.as_bytes().windows(8) {
                    let piece = std::str::from_utf8(piece).unwrap();
                    assert!(!text.contains(piece), "`{piece}` in {text}");
                }
            }
        }
    }

    // --- foundry.toml ---

    #[test]
    fn foundry_eth_rpc_url_in_a_profile_is_flagged_with_or_without_a_block() {
        let (src, found) = scan("cfg-foundry/flagged/fork/foundry.toml");
        assert_eq!(
            summary(&src, &found),
            [
                (FORK, 4, "eth_rpc_url = \"https://eth.example/rpc\""),
                (FORK, 8, "eth_rpc_url = \"mainnet\""),
                (FORK, 12, "eth_rpc_url = \"${FUSION_RPC_URL}\""),
            ],
            "{found:#?}"
        );
        for f in &found {
            assert_eq!(f.severity, Severity::Info);
            assert!(matches!(f.source, Source::Docs(_)));
            assert_eq!(f.message, fork_message(FOUNDRY_FORK));
            assert_eq!(f.instead, FORK_INSTEAD);
        }
    }

    #[test]
    fn foundry_eth_rpc_url_in_one_profile_only_is_flagged() {
        let (src, found) = scan("cfg-foundry/flagged/fork-ci/foundry.toml");
        assert_eq!(
            summary(&src, &found),
            [(FORK, 6, "eth_rpc_url = \"https://eth.example/rpc\"")],
            "{found:#?}"
        );
    }

    #[test]
    fn a_profile_with_sub_tables_keeps_its_own_settings() {
        let src = "[profile.default]\neth_rpc_url = \"mainnet\"\nevm_version = \"cancun\"\n\n\
                   [profile.default.fuzz]\nruns = 256\n\n[[profile.default.extra]]\nx = 1\n";
        let found = scan_foundry_toml(Path::new("foundry.toml"), src, &all);
        assert_eq!(
            summary(src, &found),
            [
                (FORK, 2, "eth_rpc_url = \"mainnet\""),
                (EVM_VERSION, 3, "evm_version = \"cancun\""),
            ],
            "{found:#?}"
        );
    }

    #[test]
    fn decoded_keys_are_searched_in_every_kind_of_value() {
        let src = "d = 1979-05-27T07:32:00Z\n\
                   [a.b]\nlist = [\"fk_canary0000000000.\\u0041bCdEfGh12345678\"]\n\
                   [[c]]\nt = { k = \"fk_canary0000000000.\\u0041bCdEfGh12345678\" }\n";
        let found = scan_foundry_toml(Path::new("foundry.toml"), src, &all);
        assert_eq!(
            found
                .iter()
                .map(|f| (f.rule, f.start.line))
                .collect::<Vec<_>>(),
            [(KEY_IN_CONFIG, 3), (KEY_IN_CONFIG, 5)],
            "{found:#?}"
        );
        no_secret_anywhere(&found);
    }

    #[test]
    fn an_escape_late_in_the_secret_gives_one_finding_at_the_value() {
        // The raw text shows `fk_canary0000000000.AbCdEfGh1`, a shorter key.
        let src = "x = \"fk_canary0000000000.AbCdEfGh1\\u0032345678\"\n\
                   y = \"fk_canary0000000000.AbCdEfGh12345678 fk_canary0000000000.AbCdEfGh1\\u0032345678\"\n";
        let found = scan_foundry_toml(Path::new("foundry.toml"), src, &all);
        assert_eq!(
            summary(src, &found),
            [
                (
                    KEY_IN_CONFIG,
                    1,
                    "\"fk_canary0000000000.AbCdEfGh1\\u0032345678\""
                ),
                // The escaped one, at the value; the plain one, at itself.
                (KEY_IN_CONFIG, 2, &src.lines().nth(1).unwrap()[4..]),
                (KEY_IN_CONFIG, 2, KEY),
            ],
            "{found:#?}"
        );
        no_secret_anywhere(&found);
    }

    #[test]
    fn keys_escaped_in_quoted_keys_and_headers_are_found() {
        let src = "\"fk_canary0000000000.\\u0041bCdEfGh12345678\" = \"x\"\n\
                   [s.\"fk_canary0000000000.\\u0041bCdEfGh12345678\"]\n\
                   a.\"fk_canary0000000000.\\u0041bCdEfGh12345678\" = 1\n\
                   t = { \"fk_canary0000000000.\\u0041bCdEfGh12345678\" = 2 }\n";
        let found = scan_foundry_toml(Path::new("foundry.toml"), src, &all);
        let quoted = "\"fk_canary0000000000.\\u0041bCdEfGh12345678\"";
        assert_eq!(
            summary(src, &found),
            [
                (KEY_IN_CONFIG, 1, quoted),
                (KEY_IN_CONFIG, 2, quoted),
                (KEY_IN_CONFIG, 3, quoted),
                (KEY_IN_CONFIG, 4, quoted),
            ],
            "{found:#?}"
        );
        no_secret_anywhere(&found);
    }

    #[test]
    fn a_plain_key_in_a_key_name_is_found_once() {
        let src = "[rpc_endpoints]\n\"fk_canary0000000000.AbCdEfGh12345678\" = \"x\"\n";
        let found = scan_foundry_toml(Path::new("foundry.toml"), src, &all);
        assert_eq!(
            summary(src, &found),
            [(KEY_IN_CONFIG, 2, KEY)],
            "{found:#?}"
        );
    }

    #[test]
    fn foundry_local_nodes_fork_url_and_tables_that_are_not_profiles_are_clean() {
        let (_, found) = scan("cfg-foundry/clean/fork/foundry.toml");
        assert!(found.is_empty(), "{found:#?}");
    }

    #[test]
    fn local_node_urls_are_told_by_their_host() {
        for url in [
            "http://localhost:8545",
            "http://LOCALHOST",
            "https://127.0.0.1:8545/path",
            "http://0.0.0.0",
            "http://[::1]:8545",
            "ws://host.docker.internal:8546",
            "http://localhost:8545?x=1#y",
        ] {
            assert!(is_local_node(url), "{url}");
        }
        for url in [
            "localhost",
            "mainnet",
            "${FUSION_RPC_URL}",
            "http://localhost.example.com",
            "http://127.0.0.2:8545",
            "https://eth.example/rpc?localhost",
            "http://evil.example/@localhost",
            // An authority with a character outside host, port and
            // bracketed IPv6: a browser-style parser may connect elsewhere.
            "http://remote.example\\@localhost:8545",
            "http://localhost\\@remote.example",
            "http://user@localhost:8545",
            "http://local%68ost:8545",
            "http://localhost :8545",
        ] {
            assert!(!is_local_node(url), "{url}");
        }
    }

    #[test]
    fn foundry_keys_written_with_an_escape_are_found_in_the_decoded_value() {
        let (src, found) = scan("cfg-foundry/flagged/key-escaped/foundry.toml");
        assert_eq!(
            summary(&src, &found),
            [
                (
                    KEY_IN_CONFIG,
                    6,
                    "\"https://gateway.example/rpc/fk_canary0000000000.\\u0041bCdEfGh12345678\""
                ),
                (KEY_IN_CONFIG, 8, KEY),
                (
                    KEY_IN_CONFIG,
                    10,
                    "\"\"\"https://gateway.example/rpc/fk_canary0000000000.AbCd\\"
                ),
            ],
            "{found:#?}"
        );
        for f in &found {
            assert!(f.message.contains("fk_canary0000000000.…"), "{}", f.message);
        }
        no_secret_anywhere(&found);
    }

    #[test]
    fn foundry_evm_versions_newer_than_paris_are_flagged_in_any_case() {
        let (src, found) = scan("cfg-foundry/flagged/evm-version/foundry.toml");
        assert_eq!(
            summary(&src, &found),
            [
                (EVM_VERSION, 1, "evm_version = \"osaka\""),
                (EVM_VERSION, 5, "evm_version = \"cancun\""),
                (EVM_VERSION, 8, "evm_version = \"Shanghai\""),
                (EVM_VERSION, 15, "evm_version = 'PRAGUE'"),
            ],
            "{found:#?}"
        );
        for (f, version) in found.iter().zip(["osaka", "cancun", "shanghai", "prague"]) {
            assert_eq!(f.severity, Severity::Info);
            assert_eq!(f.source, Source::Assumption);
            assert!(
                f.message
                    .starts_with(&format!("evm_version is set to {version}, ")),
                "{}",
                f.message
            );
            assert_eq!(f.instead, EVM_INSTEAD);
        }
    }

    #[test]
    fn foundry_keys_are_flagged_in_values_and_comments_alike() {
        let (src, found) = scan("cfg-foundry/flagged/key/foundry.toml");
        assert_eq!(
            summary(&src, &found),
            [
                (KEY_IN_CONFIG, 4, KEY),
                (KEY_IN_CONFIG, 7, KEY),
                (KEY_IN_CONFIG, 10, KEY),
            ],
            "{found:#?}"
        );
        for f in &found {
            assert_eq!(f.severity, Severity::Error);
            assert_eq!(
                f.message,
                "This configuration file holds a key-shaped text (fk_canary0000000000.…); if \
                 it is a key, its secret travels with the repository to everyone who can read \
                 it."
            );
            assert!(
                f.instead.ends_with(
                    "so that the file holds the name and never the key. If it is not a key, put \
                     # fusorlint-disable-next-line cfg/key-in-config on the line before it."
                ),
                "{}",
                f.instead
            );
            assert!(f.instead.contains("${FUSION_RPC_URL}"), "{}", f.instead);
        }
        no_secret_anywhere(&found);
    }

    #[test]
    fn the_key_rules_state_the_shape_they_take_for_a_key() {
        for id in [KEY_IN_CONFIG, "ts/key-in-url"] {
            let text = explain(id);
            assert!(
                text.contains(
                    "the ID and the secret each of at least 8 letters, digits, _ or -, and the \
                     secret holds a digit: an assumption of this tool"
                ),
                "{id}: {text}"
            );
            assert!(text.contains("disable comment"), "{id}: {text}");
        }
        let (_, found) = scan("cfg-hardhat/flagged/hardhat2/hardhat.config.ts");
        let key = found.iter().find(|f| f.rule == KEY_IN_CONFIG).unwrap();
        assert_eq!(
            key.instead,
            "Revoke this key, then read its replacement through process.env or one of Hardhat's \
             configuration variables; keep it out of the file. If it is not a key, put // \
             fusorlint-disable-next-line cfg/key-in-config on the line before it."
        );
    }

    #[test]
    fn a_foundry_file_that_does_not_parse_still_gets_its_keys() {
        let (src, found) = scan("cfg-foundry/flagged/broken/foundry.toml");
        assert_eq!(
            found
                .iter()
                .map(|f| (f.rule, f.start.line))
                .collect::<Vec<_>>(),
            [(KEY_IN_CONFIG, 2), (PARSE_ERROR, 3)],
            "{found:#?}"
        );
        assert_eq!(text_at(&src, &found[0]), KEY);
        assert_eq!(found[1].severity, Severity::Warning);
        assert!(!found[1].message.contains("cancun"), "{}", found[1].message);
        no_secret_anywhere(&found);
    }

    #[test]
    fn foundry_look_alikes_are_clean() {
        for rel in [
            "cfg-foundry/clean/settings/foundry.toml",
            "cfg-foundry/clean/default/foundry.toml",
        ] {
            let (_, found) = scan(rel);
            assert!(found.is_empty(), "{rel}: {found:#?}");
        }
    }

    #[test]
    fn foundry_settings_in_inline_tables_are_read() {
        let src =
            "[profile]\nci = { eth_rpc_url = \"https://eth.example\", evm_version = \"cancun\" }\n";
        let found = scan_foundry_toml(Path::new("foundry.toml"), src, &all);
        assert_eq!(
            summary(src, &found),
            [
                (FORK, 2, "eth_rpc_url = \"https://eth.example\""),
                (EVM_VERSION, 2, "evm_version = \"cancun\""),
            ],
            "{found:#?}"
        );
    }

    #[test]
    fn a_foundry_file_of_an_unexpected_shape_gives_no_setting_finding() {
        for src in [
            "profile = 1\n",
            "[profile]\ndefault = 1\n",
            "[profile.default]\nevm_version = 5\neth_rpc_url = true\n",
            "[profile.default]\nevm_version = [\"cancun\"]\n",
        ] {
            let found = scan_foundry_toml(Path::new("foundry.toml"), src, &all);
            assert!(found.is_empty(), "{src}: {found:#?}");
        }
    }

    #[test]
    fn a_profile_of_another_shape_leaves_the_others_read() {
        let src = "[profile]\nbad = 1\n\n[profile.default]\nevm_version = \"cancun\"\n";
        let found = scan_foundry_toml(Path::new("foundry.toml"), src, &all);
        assert_eq!(
            summary(src, &found),
            [(EVM_VERSION, 5, "evm_version = \"cancun\"")],
            "{found:#?}"
        );
    }

    #[test]
    fn foundry_rules_switched_off_give_nothing() {
        for rel in [
            "cfg-foundry/flagged/fork/foundry.toml",
            "cfg-foundry/flagged/evm-version/foundry.toml",
            "cfg-foundry/flagged/key/foundry.toml",
            "cfg-foundry/flagged/broken/foundry.toml",
        ] {
            let path = path_of(rel);
            let src = std::fs::read_to_string(&path).unwrap();
            assert!(
                scan_foundry_toml(&path, &src, &|_| false).is_empty(),
                "{rel}"
            );
            let only_fork = scan_foundry_toml(&path, &src, &|id| id == FORK);
            assert!(only_fork.iter().all(|f| f.rule == FORK), "{rel}");
        }
    }

    #[test]
    fn a_foundry_parse_error_has_its_place_and_quotes_nothing() {
        let src = "[profile.default]\nsrc = \"fk_canary0000000000.\\x41bCdEfGh12345678\"\n";
        let found = scan_foundry_toml(Path::new("foundry.toml"), src, &all);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(found[0].rule, PARSE_ERROR);
        assert_eq!(found[0].start.line, 2);
        assert!(
            !found[0].message.contains("bCdEfGh1"),
            "{}",
            found[0].message
        );
    }

    #[test]
    fn non_ascii_in_a_foundry_file_keeps_columns_in_characters() {
        let src = "[profile]\n\"çelës🚀\" = { src = \"ç🚀\", evm_version = \"cancun\" }\n";
        let found = scan_foundry_toml(Path::new("foundry.toml"), src, &all);
        assert_eq!(
            found[0].start,
            Position {
                line: 2,
                column: 26
            }
        );
        let src = "[profile.default]\nsrc = \"ç🚀\"   # fk_canary0000000000.AbCdEfGh12345678\n";
        let found = scan_foundry_toml(Path::new("foundry.toml"), src, &all);
        assert_eq!(
            found[0].start,
            Position {
                line: 2,
                column: 16
            }
        );
    }

    // --- hardhat.config ---

    #[test]
    fn hardhat_2_fork_evm_versions_and_keys_are_flagged() {
        let (src, found) = scan("cfg-hardhat/flagged/hardhat2/hardhat.config.ts");
        assert_eq!(
            summary(&src, &found),
            [
                (EVM_VERSION, 7, "evmVersion: \"cancun\""),
                (EVM_VERSION, 11, "evmVersion: \"shanghai\""),
                (FORK, 16, "forking: {"),
                (KEY_IN_CONFIG, 22, KEY),
                (KEY_IN_CONFIG, 25, KEY),
            ],
            "{found:#?}"
        );
        assert!(found[2].message.starts_with("networks.hardhat.forking "));
        no_secret_anywhere(&found);
    }

    #[test]
    fn hardhat_commonjs_config_is_read() {
        let (src, found) = scan("cfg-hardhat/flagged/commonjs/hardhat.config.js");
        assert_eq!(
            summary(&src, &found),
            [
                (EVM_VERSION, 6, "evmVersion: \"Cancun\""),
                (
                    FORK,
                    10,
                    "forking: { url: \"https://eth.example/rpc\", enabled: true }"
                ),
            ],
            "{found:#?}"
        );
        assert!(found[0]
            .message
            .starts_with("evmVersion is set to cancun, "));
    }

    #[test]
    fn hardhat_3_profiles_and_simulated_networks_are_read() {
        let (src, found) = scan("cfg-hardhat/flagged/hardhat3/hardhat.config.ts");
        assert_eq!(
            summary(&src, &found),
            [
                (EVM_VERSION, 11, "evmVersion: \"prague\""),
                (
                    FORK,
                    19,
                    "forking: { url: configVariable(\"MAINNET_RPC_URL\") }"
                ),
            ],
            "{found:#?}"
        );
        assert!(found[1]
            .message
            .starts_with("forking on an edr-simulated network "));
    }

    #[test]
    fn hardhat_look_alikes_and_values_that_are_not_literals_are_clean() {
        for rel in [
            "cfg-hardhat/clean/hardhat2/hardhat.config.ts",
            "cfg-hardhat/clean/hardhat3/hardhat.config.ts",
        ] {
            let (_, found) = scan(rel);
            assert!(found.is_empty(), "{rel}: {found:#?}");
        }
    }

    #[test]
    fn a_hardhat_config_that_does_not_parse_gives_one_parse_error() {
        let (_, found) = scan("cfg-hardhat/broken/hardhat.config.ts");
        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(found[0].rule, PARSE_ERROR);
    }

    #[test]
    fn a_key_in_a_hardhat_config_is_one_finding_of_the_config_rule() {
        let (_, found) = scan("cfg-hardhat/flagged/hardhat2/hardhat.config.ts");
        assert!(found.iter().all(|f| f.rule != "ts/key-in-url"));
        assert_eq!(found.iter().filter(|f| f.rule == KEY_IN_CONFIG).count(), 2);
    }

    #[test]
    fn hardhat_rules_switched_off_give_nothing() {
        for rel in [
            "cfg-hardhat/flagged/hardhat2/hardhat.config.ts",
            "cfg-hardhat/flagged/hardhat3/hardhat.config.ts",
            "cfg-hardhat/broken/hardhat.config.ts",
        ] {
            let path = path_of(rel);
            let src = std::fs::read_to_string(&path).unwrap();
            assert!(
                scan_hardhat_config(&path, &src, &|_| false).is_empty(),
                "{rel}"
            );
            let only = scan_hardhat_config(&path, &src, &|id| id == EVM_VERSION);
            assert!(only.iter().all(|f| f.rule == EVM_VERSION), "{rel}");
        }
    }

    #[test]
    fn hardhat_comment_offsets_are_given() {
        let src = "// fusorlint-disable-next-line cfg/fork\nexport default {};\n";
        let scan = analyse_hardhat_config(Path::new("hardhat.config.ts"), src, &all);
        assert_eq!(scan.comment_starts, [0]);
    }

    #[test]
    fn a_hardhat_config_that_does_not_parse_still_gets_its_keys() {
        let (src, found) = scan("cfg-hardhat/broken-key/hardhat.config.ts");
        assert_eq!(
            found
                .iter()
                .map(|f| (f.rule, f.start.line))
                .collect::<Vec<_>>(),
            [(KEY_IN_CONFIG, 5), (PARSE_ERROR, 7)],
            "{found:#?}"
        );
        assert_eq!(text_at(&src, &found[0]), KEY);
        assert!(
            found[0].instead.contains("process.env"),
            "{}",
            found[0].instead
        );
        no_secret_anywhere(&found);
        // With parse-error switched off, the key is still reported.
        let path = path_of("cfg-hardhat/broken-key/hardhat.config.ts");
        let only = scan_hardhat_config(&path, &src, &|id| id == KEY_IN_CONFIG);
        assert_eq!(only.len(), 1, "{only:#?}");
    }

    // --- disable comments in foundry.toml ---

    #[test]
    fn a_disable_comment_after_a_hash_silences_the_next_line_of_foundry_toml() {
        let src = "[profile.default]\n# fusorlint-disable-next-line cfg/fork\n\
                   eth_rpc_url = \"https://eth.example/rpc\"\n";
        let scan = analyse_foundry_toml(Path::new("foundry.toml"), src, &all);
        assert_eq!(scan.findings.len(), 1);
        assert_eq!(scan.comment_starts, [18]);
        let off = crate::suppress::disabled_lines(src, &scan.comment_starts);
        assert_eq!(off.get(&3), Some(&vec![FORK.to_string()]));
    }

    #[test]
    fn a_hash_inside_a_toml_string_is_not_a_comment() {
        let src = "a = \"# fusorlint-disable-next-line cfg/fork\"\n\
                   b = '# x'\n\
                   c = \"\"\"\n# not a comment\n\"\"\"\n\
                   d = '''\n# nor this\n'''\n\
                   e = \"q\\\"# still a string\" # a comment\n\
                   # a whole-line comment\n";
        let scan = analyse_foundry_toml(Path::new("foundry.toml"), src, &all);
        let comments: Vec<&str> = scan
            .comment_starts
            .iter()
            .map(|&s| src[s as usize..].lines().next().unwrap())
            .collect();
        assert_eq!(comments, ["# a comment", "# a whole-line comment"]);
        assert!(crate::suppress::disabled_lines(src, &scan.comment_starts).is_empty());
    }

    #[test]
    fn a_multi_line_string_closed_by_four_or_five_quotes_leaves_the_comment_after_it() {
        let src = "a = \"\"\"x\"\"\"\" # one\n\
                   b = \"\"\"x\"\"\"\"\" # two\n\
                   c = '''x'''' # three\n\
                   d = '''x''''' # four\n";
        assert!(toml::from_str::<toml::Table>(src).is_ok());
        let scan = analyse_foundry_toml(Path::new("foundry.toml"), src, &all);
        let comments: Vec<&str> = scan
            .comment_starts
            .iter()
            .map(|&s| src[s as usize..].lines().next().unwrap())
            .collect();
        assert_eq!(comments, ["# one", "# two", "# three", "# four"]);
    }

    #[test]
    fn a_broken_foundry_toml_still_gives_its_comments() {
        let src = "# fusorlint-disable-next-line cfg/key-in-config\n\
                   x = \"fk_canary0000000000.AbCdEfGh12345678\n";
        let scan = analyse_foundry_toml(Path::new("foundry.toml"), src, &all);
        assert_eq!(scan.comment_starts, [0]);
        assert!(scan.findings.iter().any(|f| f.rule == PARSE_ERROR));
    }

    // --- texts ---

    fn explain(id: &str) -> &'static str {
        rules().iter().find(|r| r.id == id).unwrap().explain
    }

    #[test]
    fn the_fork_rule_text_names_the_settings_that_exist() {
        let text = explain(FORK);
        assert!(!text.contains("fork_url"), "{text}");
        assert!(text.contains("eth_rpc_url"), "{text}");
        assert!(text.contains("forking"), "{text}");
        assert!(
            text.contains("forge test and forge script run against a fork of that endpoint"),
            "{text}"
        );
    }

    #[test]
    fn texts_that_repeat_the_rule_table_match_it_word_for_word() {
        for (id, text) in [
            (FORK, FORK_WHY),
            (FORK, FORK_INSTEAD),
            (EVM_VERSION, EVM_ASSUMPTION),
            (EVM_VERSION, EVM_INSTEAD),
            (KEY_IN_CONFIG, KEY_TABLE),
        ] {
            assert!(explain(id).contains(text), "{id}: {text}");
        }
    }

    #[test]
    fn findings_do_not_speak_of_what_the_service_does() {
        let mut seen = 0;
        for rel in [
            "cfg-foundry/flagged/fork/foundry.toml",
            "cfg-foundry/flagged/evm-version/foundry.toml",
            "cfg-foundry/flagged/key/foundry.toml",
            "cfg-hardhat/flagged/hardhat2/hardhat.config.ts",
            "cfg-hardhat/flagged/hardhat3/hardhat.config.ts",
        ] {
            for f in scan(rel).1 {
                seen += 1;
                for text in [&f.message, &f.instead] {
                    let lower = text.to_lowercase();
                    for b in crate::rules::SERVICE_CLAIMS {
                        assert!(!lower.contains(b), "{}: {b} in {text}", f.rule);
                    }
                }
            }
        }
        assert!(seen >= 14, "{seen}");
    }

    #[test]
    fn the_versions_newer_than_paris_are_the_four() {
        assert_eq!(NEWER_THAN_PARIS, ["shanghai", "cancun", "prague", "osaka"]);
        assert_eq!(newer_than_paris("CanCun"), Some("cancun"));
        for v in ["paris", "london", "berlin", "istanbul", "", "cancun2"] {
            assert_eq!(newer_than_paris(v), None, "{v}");
        }
    }

    #[test]
    fn the_fork_message_says_what_a_fork_needs_and_what_the_documentation_lists() {
        let m = fork_message(FOUNDRY_FORK);
        assert!(
            m.starts_with(
                "eth_rpc_url is set in this profile, so forge test and forge script run \
                 against a fork of that endpoint"
            ),
            "{m}"
        );
        assert!(m.contains("does not list such reads in full"), "{m}");
        assert!(
            m.ends_with(
                "it lists reads of other accounts' state as filtered by account, so, by the \
                 documentation, a fork may not see every account it reads."
            ),
            "{m}"
        );
    }
}
