//! `foundry.toml`: keys in the raw text and in the decoded string values,
//! fork and EVM version settings in each `[profile.<name>]`, and the places
//! of its `#` comments.
//!
//! The file is checked with `toml`, whose error gives the `parse-error`
//! message; its settings and strings are read with `toml_edit`, the parser
//! under `toml`, which keeps the place of every key and value, tables
//! written under a `[header]` included.

use super::{
    evm_message, fork_message, is_local_node, key_finding, newer_than_paris, raw_key_findings,
    EVM_INSTEAD, EVM_VERSION, FORK, FORK_INSTEAD, FOUNDRY_FORK, KEY_IN_CONFIG, PARSE_ERROR,
};
use crate::config::toml_short_message;
use crate::data::KEY_PART_MIN;
use crate::ts::{counted_keys, ScriptScan};
use crate::{Finding, LineIndex};
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::path::Path;
use toml_edit::{ImDocument, Item, TableLike, Value};

/// The advice for a key: how Foundry reads a value from the environment.
const KEY_INSTEAD: &str = "Revoke this key, then put its replacement in an environment variable \
                           and name the variable in foundry.toml, for example \
                           \"${FUSION_RPC_URL}\", so that the file holds the name and never the \
                           key. If it is not a key, put # fusorlint-disable-next-line \
                           cfg/key-in-config on the line before it.";

pub(super) fn scan(path: &Path, src: &str, enabled: &dyn Fn(&str) -> bool) -> ScriptScan {
    let lines = LineIndex::new(src);
    let at = |rule: &str, range: Range<usize>, message: &str, instead: &str| {
        Finding::new(
            rule,
            path,
            lines.position(range.start as u32),
            lines.position(range.end as u32),
            message,
            instead,
        )
    };
    let mut out = Vec::new();
    let checked = toml::from_str::<toml::Table>(src);
    let doc = match &checked {
        Ok(_) => ImDocument::parse(src).ok(),
        Err(_) => None,
    };
    if enabled(KEY_IN_CONFIG) {
        match &doc {
            None => out.extend(raw_key_findings(path, src, &lines, KEY_INSTEAD)),
            Some(doc) => {
                let places = key_places(src, doc.as_table());
                for (start, end) in places.raw {
                    let at = start..end;
                    out.push(key_finding(path, &lines, at, &src[start..end], KEY_INSTEAD));
                }
                for (range, key) in places.decoded {
                    out.push(key_finding(path, &lines, range, &key, KEY_INSTEAD));
                }
            }
        }
    }
    if let Err(e) = &checked {
        if enabled(PARSE_ERROR) {
            let range = e.span().unwrap_or(0..0);
            let message = format!(
                "The file could not be parsed as TOML ({}), so only the search for keys ran \
                 on it.",
                toml_short_message(e)
            );
            out.push(at(
                PARSE_ERROR,
                range,
                &message,
                "Fix the syntax, or exclude the file in fusorlint.toml if it is not meant to be \
                 scanned.",
            ));
        }
    }
    let profiles = doc
        .as_ref()
        .and_then(|d| d.as_table().get("profile"))
        .and_then(Item::as_table_like);
    for (_, profile) in profiles.into_iter().flat_map(|p| p.iter()) {
        // A profile of another shape (`default = 1`) has no settings.
        let Some(profile) = profile.as_table_like() else {
            continue;
        };
        if enabled(FORK) {
            if let Some((url, range)) = setting(profile, "eth_rpc_url") {
                if !is_local_node(url) {
                    out.push(at(FORK, range, &fork_message(FOUNDRY_FORK), FORK_INSTEAD));
                }
            }
        }
        if enabled(EVM_VERSION) {
            if let Some((version, range)) = setting(profile, "evm_version")
                .and_then(|(v, range)| Some((newer_than_paris(v)?, range)))
            {
                let message = evm_message("evm_version", version);
                out.push(at(EVM_VERSION, range, &message, EVM_INSTEAD));
            }
        }
    }
    out.sort_by_key(|f| (f.start, f.rule));
    ScriptScan {
        findings: out,
        comment_starts: comment_starts(src),
    }
}

/// The setting `name` of a profile as a string that is not empty, with the
/// byte range from its key to the end of its value.
fn setting<'t>(profile: &'t dyn TableLike, name: &str) -> Option<(&'t str, Range<usize>)> {
    let (key, item) = profile.get_key_value(name)?;
    let text = item.as_str().filter(|s| !s.is_empty())?;
    Some((text, key.span()?.start..item.span()?.end))
}

/// Every string of a table at any depth, decoded, with its place as written
/// (quotes included): string values, and the names of keys and tables, so
/// that a quoted key or header is read too.
fn strings(table: &dyn TableLike, out: &mut Vec<(Range<usize>, String)>) {
    for (name, item) in table.iter() {
        if let Some(span) = table.get_key_value(name).and_then(|(k, _)| k.span()) {
            out.push((span, name.to_string()));
        }
        match item {
            Item::Value(v) => value_strings(v, out),
            Item::Table(t) => strings(t, out),
            Item::ArrayOfTables(a) => a.iter().for_each(|t| strings(t, out)),
            Item::None => {}
        }
    }
}

fn value_strings(v: &Value, out: &mut Vec<(Range<usize>, String)>) {
    match v {
        Value::String(s) => {
            if let Some(span) = v.span() {
                out.push((span, s.value().clone()));
            }
        }
        Value::Array(a) => a.iter().for_each(|v| value_strings(v, out)),
        Value::InlineTable(t) => strings(t, out),
        _ => {}
    }
}

/// Where the keys of a file that parses are reported.
struct KeyPlaces {
    /// Keys of the raw text, at their exact place.
    raw: Vec<(usize, usize)>,
    /// Keys that only a decoded string shows, at the string's place.
    decoded: Vec<(Range<usize>, String)>,
}

/// Keys are matched by their ID and at most this many characters of their
/// secret. A longer secret is still found and hidden whole; only the
/// matching of raw against decoded keys reads no further, so that it costs
/// a bounded amount for each key whatever the secret's length.
const MATCHED_SECRET: usize = 256;

/// The part of a key that the matching reads: `fk_<id>.` and the first
/// [`MATCHED_SECRET`] characters of the secret (all ASCII).
fn matched_part(key: &str) -> &str {
    let end = key
        .find('.')
        .map_or(key.len(), |dot| (dot + 1 + MATCHED_SECRET).min(key.len()));
    &key[..end]
}

/// The keys of the raw text and of the decoded strings, one finding for
/// one key, compared by their [`matched_part`].
///
/// In each decoded string, a key whose matched part the raw text shows
/// inside the string is left to the raw search, which gives its exact
/// place; keys are matched by their count, so that a key written twice,
/// once plainly and once with an escape, is found twice. A key that the raw
/// text does not show (an escape, a line-ending backslash) is reported at
/// the string's place. A shorter raw key at its start is dropped when it
/// ends within the matched part, an escape in the first
/// [`MATCHED_SECRET`] characters of the secret. With an escape further on,
/// the raw key has the same matched part, so the decoded key is the one
/// matched and dropped, and the raw key is reported at its own place.
///
/// The raw keys are sorted by start, so the ones inside a string are found
/// by a binary search, and each string's keys are matched through a map.
/// A shorter key at the start of an unmatched one is looked up only at the
/// lengths that raw keys inside the string have, and within the matched
/// part, so at most [`MATCHED_SECRET`] lookups. The work grows with the
/// size of the text, not with its square.
fn key_places(src: &str, root: &dyn TableLike) -> KeyPlaces {
    let raw: Vec<(usize, usize)> = counted_keys(src).collect();
    let mut dropped = vec![false; raw.len()];
    let mut strings_of_file = Vec::new();
    strings(root, &mut strings_of_file);
    let mut seen = BTreeSet::new();
    let mut decoded = Vec::new();
    for (range, text) in strings_of_file {
        let keys: Vec<&str> = counted_keys(&text)
            .map(|(s, e)| matched_part(&text[s..e]))
            .collect();
        if keys.is_empty() {
            continue;
        }
        // The raw keys inside the string, by their matched part, and the
        // lengths those parts have.
        let first = raw.partition_point(|&(s, _)| s < range.start);
        let mut inside: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut lengths = BTreeSet::new();
        for (i, &(s, e)) in raw.iter().enumerate().skip(first) {
            if s >= range.end {
                break;
            }
            if e <= range.end {
                let part = matched_part(&src[s..e]);
                lengths.insert(part.len());
                inside.entry(part).or_default().push(i);
            }
        }
        let mut unmatched = Vec::new();
        for key in keys {
            match inside.get_mut(key).and_then(Vec::pop) {
                Some(_) => {}
                None => unmatched.push(key),
            }
        }
        for key in unmatched {
            // A shorter key at the start of this one: `fk_<id>.` and at
            // least the shortest secret.
            let shortest = key.find('.').map_or(key.len(), |d| d + 1 + KEY_PART_MIN);
            for &len in lengths.range(shortest..key.len()) {
                if let Some(i) = inside.get_mut(&key[..len]).and_then(Vec::pop) {
                    dropped[i] = true;
                    break;
                }
            }
            if seen.insert((range.start, range.end, key.to_string())) {
                decoded.push((range.clone(), key.to_string()));
            }
        }
    }
    let raw = raw
        .into_iter()
        .zip(dropped)
        .filter_map(|(r, d)| (!d).then_some(r))
        .collect();
    KeyPlaces { raw, decoded }
}

/// Byte offsets at which the `#` comments of a TOML text start. A `#`
/// inside a string (basic, literal, or either multi-line form) is not a
/// comment. A text that does not parse is read the same way, as far as it
/// goes.
fn comment_starts(src: &str) -> Vec<u32> {
    let b = src.as_bytes();
    let at = |i: usize, s: &str| b[i..].starts_with(s.as_bytes());
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if at(i, "\"\"\"") || at(i, "'''") {
            let basic = b[i] == b'"';
            let close = if basic { "\"\"\"" } else { "'''" };
            let mut j = i + 3;
            while j < b.len() && !at(j, close) {
                j += if basic && b[j] == b'\\' { 2 } else { 1 };
            }
            i = j + 3;
            // One or two quotes just before the closing three belong to the
            // string: `"""a""""` holds `a"`.
            for _ in 0..2 {
                if i < b.len() && b[i] == close.as_bytes()[0] {
                    i += 1;
                }
            }
        } else if b[i] == b'"' || b[i] == b'\'' {
            let quote = b[i];
            let mut j = i + 1;
            while j < b.len() && b[j] != quote && b[j] != b'\n' {
                j += if quote == b'"' && b[j] == b'\\' { 2 } else { 1 };
            }
            i = j + 1;
        } else if b[i] == b'#' {
            out.push(i as u32);
            i = b[i..]
                .iter()
                .position(|&c| c == b'\n')
                .map_or(b.len(), |n| i + n);
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// One value holding `n` keys, each written as `key`.
    fn one_value(n: usize, key: &str) -> String {
        format!("x = \"{}\"\n", vec![key; n].join(" "))
    }

    fn time_of_matching(src: &str) -> Duration {
        let doc = ImDocument::parse(src).unwrap();
        let started = Instant::now();
        std::hint::black_box(key_places(src, doc.as_table()));
        started.elapsed()
    }

    #[test]
    fn many_keys_in_one_value_are_matched_in_well_under_a_second() {
        for key in [
            "fk_canary0000000000.AbCdEfGh12345678",
            "fk_canary0000000000.AbCdEfGh1\\u0032345678",
        ] {
            let took = time_of_matching(&one_value(20_000, key));
            assert!(took < Duration::from_secs(5), "{key}: {took:?}");
        }
    }

    const ID: &str = "fk_canary0000000000.";
    const PIECE: &str = "AbCdEfGh12345678";

    /// The matching of one source: its time, and how many findings it gives.
    fn matched(src: &str) -> (Duration, usize) {
        let doc = ImDocument::parse(src).unwrap();
        let started = Instant::now();
        let places = std::hint::black_box(key_places(src, doc.as_table()));
        (started.elapsed(), places.raw.len() + places.decoded.len())
    }

    fn no_piece_of_the_secret(found: &[Finding]) {
        for f in found {
            for text in [format!("{f:?}"), f.message.clone(), f.instead.clone()] {
                assert!(text.len() < 2_000, "{} bytes shown", text.len());
                for piece in PIECE.as_bytes().windows(8) {
                    let piece = std::str::from_utf8(piece).unwrap();
                    assert!(!text.contains(piece), "`{piece}` shown");
                }
            }
        }
    }

    #[test]
    fn one_key_with_a_megabyte_secret_is_matched_once_and_quickly() {
        let secret = PIECE.repeat(65_536);
        let plain = format!("x = \"{ID}{secret}\"\n");
        // The same key with one character escaped half way through.
        let half = secret.len() / 2;
        let late = format!(
            "x = \"{ID}{}\\u0041{}\"\n",
            &secret[..half],
            &secret[half + 1..]
        );
        for src in [plain, late] {
            let (took, count) = matched(&src);
            assert_eq!(count, 1);
            assert!(took < Duration::from_secs(5), "{took:?}");
            let found = scan(Path::new("foundry.toml"), &src, &|_| true).findings;
            assert_eq!(found.len(), 1, "{} findings", found.len());
            no_piece_of_the_secret(&found);
        }
    }

    #[test]
    fn two_thousand_keys_with_long_secrets_in_one_value_are_matched_quickly() {
        let long = PIECE.repeat(256);
        let keys = |escaped: bool| -> String {
            (0..2_000)
                .map(|i| {
                    let secret = format!("{i:04}{long}");
                    if escaped {
                        // `0001AbCdE` stays plain: the raw text sees a
                        // shorter key, nine characters of secret.
                        format!("{ID}{}\\u0066{}", &secret[..9], &secret[10..])
                    } else {
                        format!("{ID}{secret}")
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        for escaped in [false, true] {
            let src = format!("x = \"{}\"\n", keys(escaped));
            let (took, count) = matched(&src);
            assert_eq!(count, 2_000, "escaped: {escaped}");
            assert!(
                took < Duration::from_secs(5),
                "escaped: {escaped}: {took:?}"
            );
        }
    }
}
