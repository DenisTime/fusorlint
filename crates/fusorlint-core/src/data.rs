//! The facts the rules rest on, compiled in from `data/*.json`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use serde::Deserialize;

const RPC_METHODS: &str = include_str!("../data/rpcMethods.json");
const UNSERVED: &str = include_str!("../data/unservedMethods.json");
const VIEM_ACTIONS: &str = include_str!("../data/viemActions.json");
const GATEWAY: &str = include_str!("../data/gateway.json");
const ETHERS_CALLS: &str = include_str!("../data/ethersCalls.json");
const WELL_KNOWN: &str = include_str!("../data/wellKnownAddresses.json");

const PAGE_PREFIX: &str = "Quant documentation (docs.overledger.dev): ";

/// The part of an evidence source that names the documentation page.
fn page_of(source: &str) -> Option<&str> {
    source
        .find(PAGE_PREFIX)
        .map(|i| source[i + PAGE_PREFIX.len()..].trim())
}

#[derive(Deserialize)]
struct Evidence {
    source: String,
}

#[derive(Deserialize)]
struct RpcFile {
    methods: Vec<RpcMethod>,
}

#[derive(Deserialize)]
struct RpcMethod {
    name: String,
}

#[derive(Deserialize)]
struct ViemFile {
    actions: Vec<RawAction>,
}

#[derive(Deserialize)]
struct RawAction {
    action: String,
    needs: Vec<Vec<String>>,
    works: String,
    note: String,
    evidence: Evidence,
}

#[derive(Deserialize)]
struct EthersFile {
    calls: Vec<RawEthers>,
}

#[derive(Deserialize)]
struct RawEthers {
    receiver: String,
    name: String,
    needs: String,
    instead: String,
    #[serde(default)]
    events_only: bool,
}

#[derive(Deserialize)]
struct KnownFile {
    addresses: Vec<RawKnown>,
}

#[derive(Deserialize)]
struct RawKnown {
    address: String,
    name: String,
}

#[derive(Deserialize)]
struct GatewayFile {
    #[serde(rename = "keyFormat")]
    key_format: KeyFormat,
    #[serde(rename = "keyAlphabet")]
    key_alphabet: KeyAlphabet,
}

#[derive(Deserialize)]
struct KeyFormat {
    prefix: String,
    separator: String,
}

#[derive(Deserialize)]
struct KeyAlphabet {
    pattern: String,
}

fn parse<'a, T: Deserialize<'a>>(text: &'a str, name: &str) -> T {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("data file {name} is malformed: {e}"))
}

/// Rows that carry a qualifier in parentheses, for example `call (stateOverride)`,
/// describe a special case that other rules cover.
fn is_qualified(action: &str) -> bool {
    action.contains(" (")
}

/// Unqualified actions with the given verdict, duplicates removed.
fn actions_with(raw: &[RawAction], works: &str) -> Vec<ViemAction> {
    collect_actions(raw, |a| a.works == works && !is_qualified(&a.action))
}

/// Qualified rows that do not work or work in part, under their full name.
fn qualified_actions(raw: &[RawAction]) -> Vec<ViemAction> {
    collect_actions(raw, |a| {
        is_qualified(&a.action) && (a.works == "no" || a.works == "partly")
    })
}

fn collect_actions(raw: &[RawAction], keep: impl Fn(&RawAction) -> bool) -> Vec<ViemAction> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for a in raw.iter().filter(|a| keep(a)) {
        let name = a.action.trim();
        if !seen.insert(name.to_string()) {
            continue;
        }
        out.push(ViemAction {
            action: name.to_string(),
            needs: a.needs.clone(),
            note: a.note.clone(),
            page: page_of(&a.evidence.source).unwrap_or_default().to_string(),
        });
    }
    out
}

/// Shortest key ID and shortest secret that count as a key. An assumption of this tool:
/// the documentation gives the form `fk_<id>.<secret>` but no lengths.
pub(crate) const KEY_PART_MIN: usize = 8;

pub(crate) fn is_key_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// Byte ranges of the keys in `text`: `fk_<id>.<secret>` with an ID and a secret of at least
/// 8 characters each (an assumption of this tool, not a figure from the documentation),
/// not starting inside a longer word. `Facts::key_pattern` is the same match without the
/// left boundary, which a pattern without look-behind cannot express.
pub fn find_keys(text: &str) -> Vec<(usize, usize)> {
    // Key characters are ASCII, so the run ends at the first byte that is
    // not one; a byte of a longer character is never a key character.
    let bytes = text.as_bytes();
    let run = |from: usize| {
        let mut i = from;
        while i < bytes.len() && is_key_char(bytes[i] as char) {
            i += 1;
        }
        i
    };
    let mut found = Vec::new();
    let mut pos = 0;
    while let Some(i) = text[pos..].find("fk_") {
        let start = pos + i;
        pos = start + 3;
        if text[..start].chars().next_back().is_some_and(is_key_char) {
            continue;
        }
        let id_end = run(start + 3);
        // A later `fk_` inside this run of key characters starts inside a
        // word, so the search goes on from the end of the run: each
        // character is read a bounded number of times.
        pos = id_end.max(start + 3);
        if id_end - (start + 3) < KEY_PART_MIN || !text[id_end..].starts_with('.') {
            continue;
        }
        let end = run(id_end + 1);
        if end - (id_end + 1) >= KEY_PART_MIN {
            found.push((start, end));
            pos = end;
        }
    }
    found
}

fn regex_escape(s: &str) -> String {
    s.chars()
        .flat_map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                vec![c]
            } else {
                vec!['\\', c]
            }
        })
        .collect()
}

fn build() -> Facts {
    let rpc: RpcFile = parse(RPC_METHODS, "rpcMethods.json");
    let _: serde_json::Value = parse(UNSERVED, "unservedMethods.json");
    let viem: ViemFile = parse(VIEM_ACTIONS, "viemActions.json");
    let ethers: EthersFile = parse(ETHERS_CALLS, "ethersCalls.json");
    let known: KnownFile = parse(WELL_KNOWN, "wellKnownAddresses.json");
    let gateway: GatewayFile = parse(GATEWAY, "gateway.json");

    let class = gateway
        .key_alphabet
        .pattern
        .trim_start_matches('^')
        .trim_end_matches('$')
        .trim_end_matches('+')
        .to_string();
    let key_pattern = format!(
        "{}{}{{{KEY_PART_MIN},}}{}{}{{{KEY_PART_MIN},}}",
        gateway.key_format.prefix,
        class,
        regex_escape(&gateway.key_format.separator),
        class
    );

    Facts {
        served: rpc.methods.into_iter().map(|m| m.name).collect(),
        local_node_prefixes: ["anvil_", "hardhat_", "evm_"],
        viem_no: actions_with(&viem.actions, "no"),
        viem_partly: actions_with(&viem.actions, "partly"),
        viem_qualified: qualified_actions(&viem.actions),
        ethers_calls: ethers
            .calls
            .into_iter()
            .map(|c| EthersCall {
                receiver: c.receiver,
                name: c.name,
                needs: c.needs,
                instead: c.instead,
                events_only: c.events_only,
            })
            .collect(),
        well_known: known
            .addresses
            .into_iter()
            .map(|k| KnownAddress {
                address: k.address,
                name: k.name,
            })
            .collect(),
        key_pattern,
    }
}

/// The page named by the evidence of the fact at `pointer` (a JSON pointer) in a data file.
fn page_at(file: &str, text: &str, pointer: &str) -> String {
    let value: serde_json::Value = parse(text, file);
    value
        .pointer(&format!("{pointer}/evidence/source"))
        .and_then(|s| s.as_str())
        .and_then(page_of)
        .unwrap_or_default()
        .to_string()
}

#[derive(Debug, Clone)]
pub struct ViemAction {
    pub action: String,
    pub needs: Vec<Vec<String>>,
    pub note: String,
    pub page: String,
}

#[derive(Debug, Clone)]
pub struct EthersCall {
    pub receiver: String,
    pub name: String,
    pub needs: String,
    pub instead: String,
    /// The rule fires only when the first argument is not the string "block", "error",
    /// "network" or "debug", the event names that need no log query or filter.
    pub events_only: bool,
}

#[derive(Debug, Clone)]
pub struct KnownAddress {
    pub address: String,
    pub name: String,
}

#[derive(Debug)]
pub struct Facts {
    pub served: BTreeSet<String>,
    pub local_node_prefixes: [&'static str; 3],
    pub viem_no: Vec<ViemAction>,
    pub viem_partly: Vec<ViemAction>,
    /// Special-case rows such as `call (stateOverride)`, under their full name.
    pub viem_qualified: Vec<ViemAction>,
    pub ethers_calls: Vec<EthersCall>,
    pub well_known: Vec<KnownAddress>,
    pub key_pattern: String,
}

pub fn facts() -> &'static Facts {
    static FACTS: OnceLock<Facts> = OnceLock::new();
    FACTS.get_or_init(build)
}

/// Title of the documentation page behind a data file (for example `"rpcMethods.json"`),
/// or the empty string for a file that names none.
pub fn doc_page(file: &str) -> &'static str {
    static PAGES: OnceLock<BTreeMap<&'static str, String>> = OnceLock::new();
    let pages = PAGES.get_or_init(|| {
        [
            ("rpcMethods.json", RPC_METHODS, "/methods/0"),
            ("unservedMethods.json", UNSERVED, "/categories/filters"),
            ("viemActions.json", VIEM_ACTIONS, "/actions/0"),
            ("gateway.json", GATEWAY, "/keyFormat"),
        ]
        .into_iter()
        .map(|(name, text, pointer)| (name, page_at(name, text, pointer)))
        .collect()
    });
    pages.get(file).map(String::as_str).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn served_has_23_methods() {
        let f = facts();
        assert_eq!(f.served.len(), 23);
        assert!(f.served.contains("eth_call"));
        assert!(!f.served.contains("eth_getLogs"));
    }

    #[test]
    fn viem_no_has_needs_and_right_members() {
        let f = facts();
        assert!(f.viem_no.iter().all(|a| !a.needs.is_empty()));
        let names: Vec<&str> = f.viem_no.iter().map(|a| a.action.as_str()).collect();
        assert!(names.contains(&"getLogs"));
        assert!(names.contains(&"createAccessList"));
        assert!(!names.contains(&"getBalance"));
    }

    #[test]
    fn qualifiers_dropped_and_deduplicated() {
        let f = facts();
        for list in [&f.viem_no, &f.viem_partly] {
            assert!(list.iter().all(|a| !a.action.contains('(')));
            let set: BTreeSet<&str> = list.iter().map(|a| a.action.as_str()).collect();
            assert_eq!(set.len(), list.len());
        }
        for name in [
            "call",
            "sendTransaction",
            "signMessage",
            "signTypedData",
            "getAddresses",
            "getTransaction",
        ] {
            assert!(!f.viem_no.iter().any(|a| a.action == name), "{name}");
        }
        let no: BTreeSet<&str> = f.viem_no.iter().map(|a| a.action.as_str()).collect();
        assert!(f
            .viem_partly
            .iter()
            .all(|a| !no.contains(a.action.as_str())));
        assert!(!no.contains("multicall"));
        let q: Vec<&str> = f.viem_qualified.iter().map(|a| a.action.as_str()).collect();
        assert!(q.contains(&"call (stateOverride)"));
        assert!(q.contains(&"getTransaction (sender and nonce)"));
    }

    #[test]
    fn unknown_rows_are_in_neither_list() {
        let f = facts();
        for name in [
            "multicall",
            "verifyMessage",
            "verifyTypedData",
            "getEnsAddress",
        ] {
            assert!(!f.viem_no.iter().any(|a| a.action == name));
            assert!(!f.viem_partly.iter().any(|a| a.action == name));
        }
        assert!(f.viem_partly.iter().any(|a| a.action == "getBlock"));
    }

    #[test]
    fn well_known_addresses_are_well_formed() {
        let f = facts();
        assert_eq!(f.well_known.len(), 5);
        for k in &f.well_known {
            assert_eq!(k.address.len(), 42);
            assert!(k.address.starts_with("0x"));
            assert!(k.address[2..].chars().all(|c| c.is_ascii_hexdigit()));
        }
    }

    #[test]
    fn ethers_calls_load() {
        let f = facts();
        assert_eq!(f.ethers_calls.len(), 6);
        assert!(f
            .ethers_calls
            .iter()
            .any(|c| c.name == "getLogs" && c.receiver == "provider"));
    }

    #[test]
    fn pages_are_titles() {
        assert_eq!(doc_page("rpcMethods.json"), "Fusion Rollup");
        assert_eq!(doc_page("gateway.json"), "Authentication");
        assert_eq!(facts().viem_no[0].page, "Fusion Rollup");
    }

    #[test]
    fn ordinary_text_is_not_a_key() {
        for text in [
            "fk_user.id",
            "fk_order.name",
            "bfk_abcdefgh.abcdefgh",
            "fk_table.column",
        ] {
            assert!(find_keys(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn keys_are_found() {
        let key = "fk_canary0000000000.AbCdEfGh12345678";
        assert_eq!(find_keys(key), vec![(0, key.len())]);
        let url = format!("https://host/rpc/{key}");
        assert_eq!(find_keys(&url), vec![(17, 17 + key.len())]);
    }

    #[test]
    fn events_only_flags() {
        let f = facts();
        for name in ["on", "once"] {
            let c = f.ethers_calls.iter().find(|c| c.name == name).unwrap();
            assert!(c.events_only);
            assert!(!c.needs.contains("eth_newFilter"));
        }
        assert!(f
            .ethers_calls
            .iter()
            .filter(|c| c.name != "on" && c.name != "once")
            .all(|c| !c.events_only));
    }

    #[test]
    #[should_panic(expected = "broken.json")]
    fn broken_file_is_named() {
        let _: serde_json::Value = parse("{", "broken.json");
    }

    #[test]
    fn key_pattern_shape() {
        let p = &facts().key_pattern;
        assert!(p.starts_with("fk_"));
        assert!(p.contains("[A-Za-z0-9_-]{8,}"));
    }

    #[test]
    fn finding_keys_in_long_key_shaped_text_is_quick() {
        for text in crate::redact::tests::long_key_shaped_texts() {
            let started = std::time::Instant::now();
            let found = find_keys(&text);
            let took = started.elapsed();
            assert!(
                took < std::time::Duration::from_secs(5),
                "{}…: {took:?}",
                &text[..30]
            );
            if text.starts_with("fk_canary0000000000.A") {
                assert_eq!(found, [(0, text.len())]);
            }
        }
    }
}
