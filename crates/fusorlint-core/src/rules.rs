use crate::{Severity, Source};

/// One rule of the table: what it is called, how serious it is by default,
/// where its fact comes from and the texts shown by `fusorlint explain`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuleMeta {
    pub id: &'static str,
    pub default: Severity,
    pub source: Source,
    pub summary: &'static str,
    pub explain: &'static str,
    pub default_on: bool,
    /// For a rule about a call on a receiver: the severity of a finding
    /// whose receiver the tool cannot place, below `default`, which only a
    /// receiver it identifies as a library client gets.
    pub unplaced: Option<Severity>,
}

impl RuleMeta {
    /// The rule's severity in words: `error`, or `error; warning when the
    /// receiver cannot be placed` for a rule with an [`RuleMeta::unplaced`]
    /// severity.
    pub fn severity_text(&self) -> String {
        let word = |s: Severity| match s {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        };
        match self.unplaced {
            Some(lower) => format!(
                "{}; {} when the receiver cannot be placed",
                word(self.default),
                word(lower)
            ),
            None => word(self.default).to_string(),
        }
    }
}

const FUSION: Source = Source::Docs("Fusion Rollup");
const AUTH: Source = Source::Docs("Authentication");

/// All rules, sorted by ID.
pub fn rules() -> &'static [RuleMeta] {
    &RULES
}

static RULES: [RuleMeta; 16] = [
    RuleMeta {
        id: "cfg/evm-version",
        default: Severity::Info,
        source: Source::Assumption,
        summary: "The configured EVM version is newer than paris.",
        explain:
            "A compiler setting (evm_version or evmVersion) names a version newer than paris. \
Quant's documentation does not say which EVM version Fusion supports, so this rule rests on an \
assumption of this tool: that bytecode built for a newer version may use opcodes the target lacks. \
Check the version against what the documentation lists, or build for paris.",
        default_on: true,
        unplaced: None,
    },
    RuleMeta {
        id: "cfg/fork",
        default: Severity::Info,
        source: FUSION,
        summary: "The configuration forks a network.",
        explain: "Fork settings make a test run read the state of accounts and contracts that are \
not yours: eth_rpc_url in a Foundry profile, with which forge test and forge script run against a \
fork of that endpoint, and forking in a Hardhat network. Quant's documentation lists reads of \
other accounts' state as filtered by account, so, by the documentation, a fork may not see every \
account it reads. Test against data you own, or check each fork read against the documentation.",
        default_on: true,
        unplaced: None,
    },
    RuleMeta {
        id: "cfg/key-in-config",
        default: Severity::Error,
        source: AUTH,
        summary: "A key-shaped string is written in a configuration file.",
        explain: "A key-shaped text sits in foundry.toml or a Hardhat configuration. A secret in \
a file that is committed is exposed wherever the repository goes. Quant's documentation describes \
the key's form and says how to pass it; read it from the environment instead and keep it out of \
the file. The tool takes a text for a key when it is fk_, an ID, a dot and a secret, the ID and the \
secret each of at least 8 letters, digits, _ or -, and the secret holds a digit: an assumption of \
this tool. A text of that shape that is not a key, such as a column name, is silenced with a \
disable comment on the line before it. The finding shows the key's ID only, never the secret.",
        default_on: true,
        unplaced: None,
    },
    RuleMeta {
        id: "parse-error",
        default: Severity::Warning,
        source: Source::Assumption,
        summary: "A file could not be parsed.",
        explain:
            "The file has a syntax error or uses syntax the parser does not know, so no other \
rule ran on it. The other files are still checked. Fix the syntax, or exclude the file in \
fusorlint.toml if it is not meant to be scanned. A disable comment does not silence this rule; \
only \"off\" in [rules] or --no-rule parse-error does.",
        default_on: true,
        unplaced: None,
    },
    RuleMeta {
        id: "sol/event-without-view",
        default: Severity::Info,
        source: Source::Assumption,
        summary: "An event carries data that no view function could return.",
        explain: "A contract emits an event whose data is not also kept in storage that a view \
function or public variable can read. This is design advice resting on an assumption of this tool: \
log queries are not among the methods that Quant's documentation lists as served, so a client may \
have no way to read the event back. Keep the data in storage too, or expose a getter.",
        default_on: true,
        unplaced: None,
    },
    RuleMeta {
        id: "sol/well-known-address",
        default: Severity::Warning,
        source: Source::Assumption,
        summary: "The code uses the address of a well-known helper contract.",
        explain: "An address literal matches a helper contract that is deployed at the same \
address on many chains (Multicall3, Permit2, the deterministic deployment proxy, an ERC-4337 entry \
point). Quant's documentation does not list these, and this tool does not assume they are \
deployed. Check that the contract exists on the target before relying on it.",
        default_on: true,
        unplaced: None,
    },
    RuleMeta {
        id: "ts/filtered-read",
        default: Severity::Info,
        source: FUSION,
        summary: "A read that Quant's documentation lists as partly filtered.",
        explain: "Reads such as getBlock, getTransaction, getTransactionReceipt, getCode, \
getStorageAt and getProof are listed in Quant's documentation as served only partly. By the \
documentation, a result may be left out when the key cannot see it: do not take a missing result as \
proof that it does not exist. Off by default, because nearly every project uses these reads; the \
finding comes once for each file.",
        default_on: false,
        unplaced: None,
    },
    RuleMeta {
        id: "ts/key-in-url",
        default: Severity::Error,
        source: AUTH,
        summary: "A key-shaped text is written inside a URL or string literal.",
        explain: "A string or template literal holds a key-shaped text. Quant's documentation \
describes the key's form and how to send it; a secret written in source is wrong wherever it is \
used, because it travels with the code. Read it from the environment and pass it as the \
documentation describes. The tool takes a text for a key when it is fk_, an ID, a dot and a \
secret, the ID and the secret each of at least 8 letters, digits, _ or -, and the secret holds a \
digit: an assumption of this tool. A text of that shape that is not a key, such as a column name, \
is silenced with a disable comment on the line before it. The finding shows the key's ID only.",
        default_on: true,
        unplaced: None,
    },
    RuleMeta {
        id: "ts/multicall",
        default: Severity::Warning,
        source: Source::Assumption,
        summary: "Multicall batching is used.",
        explain: "viem multicall, the batch: { multicall: true } option and the ethers Multicall \
providers send batched reads through a helper contract. This rule rests on an assumption of this \
tool, not on a page of Quant's documentation: a multicall goes through a helper contract, and the \
tool does not assume that contract is deployed on the target. Send the reads one by one, or check \
the helper contract is deployed.",
        default_on: true,
        unplaced: None,
    },
    RuleMeta {
        id: "ts/node-signing",
        default: Severity::Error,
        source: FUSION,
        summary: "Signing is asked of the node.",
        explain: "eth_sendTransaction, the eth_sign family and eth_accounts need the node to hold \
your keys, and a viem wallet client with an address string as its account, or ethers \
provider.getSigner(), relies on that. Quant's documentation does not list these among the served \
methods. Sign in your own code with a local account, then send the raw transaction. Wallets in a \
browser (custom(window.ethereum), BrowserProvider) are left alone, and so is a client whose URL is \
written out as a node on this machine, such as http://127.0.0.1:8545.",
        default_on: true,
        unplaced: None,
    },
    RuleMeta {
        id: "ts/override",
        default: Severity::Error,
        source: FUSION,
        summary: "A state or block override is passed to a call.",
        explain: "The code passes stateOverride or blockOverrides to call, simulateContract, \
estimateGas or readContract. Quant's documentation says that eth_call accepts no state override \
and no block override, and eth_estimateGas no state override, so the documentation lists no \
override for these calls when they go to eth_call or eth_estimateGas. Deploy what you need to \
test, or run that test against a local node.",
        default_on: true,
        unplaced: Some(Severity::Warning),
    },
    RuleMeta {
        id: "ts/plain-http-transport",
        default: Severity::Info,
        source: AUTH,
        summary: "The URL that holds the key is passed straight to the transport.",
        explain: "A viem http() transport or an ethers JsonRpcProvider receives a URL built from \
an environment variable whose name suggests it holds the endpoint with the key in it, or a URL \
into which a template or a concatenation puts a variable named as a key; a name with a part KEY, \
KEYS, APIKEY, SECRET or TOKEN counts as a key, not as the endpoint. A key variable given as the \
whole URL is not reported, and one with a public prefix is left to ts/public-env-key. The key then \
sits in the URL, and viem prints the URL in its error messages. Quant's documentation prefers the \
X-API-Key header over a key in the URL path for servers. The rule is silent in a file that imports \
the fusorkit package, directly or through a file it imports.",
        default_on: true,
        unplaced: None,
    },
    RuleMeta {
        id: "ts/public-env-key",
        default: Severity::Warning,
        source: AUTH,
        summary: "A key is read from a variable that is shipped to the browser.",
        explain: "An environment variable with the prefix NEXT_PUBLIC_, VITE_, PUBLIC_ or \
REACT_APP_ and a name that holds KEY reaches a transport or provider. Such variables are copied \
into the bundle that every visitor downloads. Quant's documentation describes the key as a secret; \
keep it on a server and let the browser talk to your server.",
        default_on: true,
        unplaced: None,
    },
    RuleMeta {
        id: "ts/unlisted-action",
        default: Severity::Error,
        source: FUSION,
        summary: "A library call needs a method that Quant's documentation does not list.",
        explain: "The call (for example viem getLogs, watchEvent, the create*Filter family, \
getFilterChanges, createAccessList, simulateCalls, or ethers getLogs, queryFilter, contract.on) \
needs an RPC method that is not among the methods Quant's documentation lists as served. The rule \
fires only when the file imports viem, ethers, Hardhat or wagmi; viem, ethers and Hardhat count \
one relative import away as well. Read the state another way, for example by calling a view \
function.",
        default_on: true,
        unplaced: Some(Severity::Warning),
    },
    RuleMeta {
        id: "ts/unlisted-method",
        default: Severity::Error,
        source: FUSION,
        summary: "A raw request names a method that Quant's documentation does not list.",
        explain:
            "A raw request (client.request({ method }), provider.send(method)) names a method \
as a string literal, and that method is not among the methods Quant's documentation lists as \
served. Methods with the prefixes anvil_, hardhat_ and evm_ are never flagged, and the methods that \
ask the node to sign or to give out its accounts, and wallet methods, are left to \
ts/node-signing. Use a listed method.",
        default_on: true,
        unplaced: Some(Severity::Warning),
    },
    RuleMeta {
        id: "ts/websocket",
        default: Severity::Warning,
        source: Source::Assumption,
        summary: "A WebSocket transport is used.",
        explain: "A viem webSocket() transport or an ethers WebSocketProvider is used. This rests \
on an assumption of this tool: Quant's documentation gives an HTTPS address and names \
subscriptions as a rejected category, but it does not mention a WebSocket address. Use an HTTP \
transport and poll.",
        default_on: true,
        unplaced: None,
    },
];

/// Phrases that would state what the service does rather than what the
/// documentation says; no rule text and no finding may hold them.
#[cfg(test)]
pub(crate) const SERVICE_CLAIMS: [&str; 7] = [
    "serves",
    "rejects",
    "does not serve",
    "doesn't serve",
    "is rejected by",
    "accepted",
    "not accepted",
];

#[cfg(test)]
mod tests {
    use super::*;

    const IDS: [&str; 16] = [
        "cfg/evm-version",
        "cfg/fork",
        "cfg/key-in-config",
        "parse-error",
        "sol/event-without-view",
        "sol/well-known-address",
        "ts/filtered-read",
        "ts/key-in-url",
        "ts/multicall",
        "ts/node-signing",
        "ts/override",
        "ts/plain-http-transport",
        "ts/public-env-key",
        "ts/unlisted-action",
        "ts/unlisted-method",
        "ts/websocket",
    ];

    #[test]
    fn holds_exactly_the_sixteen_ids_sorted() {
        let ids: Vec<&str> = rules().iter().map(|r| r.id).collect();
        assert_eq!(ids, IDS);
    }

    #[test]
    fn assumptions_are_never_errors() {
        for r in rules() {
            if r.source == Source::Assumption {
                assert_ne!(r.default, Severity::Error, "{}", r.id);
            }
        }
    }

    #[test]
    fn solidity_rules_are_never_errors() {
        for r in rules().iter().filter(|r| r.id.starts_with("sol/")) {
            assert_ne!(r.default, Severity::Error, "{}", r.id);
        }
    }

    #[test]
    fn only_filtered_read_is_off_by_default() {
        let off: Vec<&str> = rules()
            .iter()
            .filter(|r| !r.default_on)
            .map(|r| r.id)
            .collect();
        assert_eq!(off, ["ts/filtered-read"]);
    }

    #[test]
    fn severity_and_source_kind_of_every_rule_are_pinned() {
        use Severity::*;
        // (id, default severity, documentation is the source)
        let table = [
            ("cfg/evm-version", Info, false),
            ("cfg/fork", Info, true),
            ("cfg/key-in-config", Error, true),
            ("parse-error", Warning, false),
            ("sol/event-without-view", Info, false),
            ("sol/well-known-address", Warning, false),
            ("ts/filtered-read", Info, true),
            ("ts/key-in-url", Error, true),
            ("ts/multicall", Warning, false),
            ("ts/node-signing", Error, true),
            ("ts/override", Error, true),
            ("ts/plain-http-transport", Info, true),
            ("ts/public-env-key", Warning, true),
            ("ts/unlisted-action", Error, true),
            ("ts/unlisted-method", Error, true),
            ("ts/websocket", Warning, false),
        ];
        assert_eq!(table.len(), rules().len());
        for (r, (id, sev, docs)) in rules().iter().zip(table) {
            assert_eq!(r.id, id);
            assert_eq!(r.default, sev, "{id}");
            assert_eq!(matches!(r.source, Source::Docs(_)), docs, "{id}");
        }
    }

    #[test]
    fn texts_do_not_speak_of_what_the_service_does() {
        for r in rules() {
            for text in [r.summary, r.explain] {
                let lower = text.to_lowercase();
                for b in SERVICE_CLAIMS {
                    assert!(!lower.contains(b), "{}: {b}", r.id);
                }
            }
        }
    }

    #[test]
    fn multicall_is_an_assumption() {
        let r = rules().iter().find(|r| r.id == "ts/multicall").unwrap();
        assert_eq!(r.source, Source::Assumption);
        assert!(r.explain.contains("assumption"));
    }

    #[test]
    fn only_the_rules_about_calls_on_a_receiver_warn_when_it_cannot_be_placed() {
        let lowered: Vec<(&str, Option<Severity>)> = rules()
            .iter()
            .filter(|r| r.unplaced.is_some())
            .map(|r| (r.id, r.unplaced))
            .collect();
        assert_eq!(
            lowered,
            [
                ("ts/override", Some(Severity::Warning)),
                ("ts/unlisted-action", Some(Severity::Warning)),
                ("ts/unlisted-method", Some(Severity::Warning)),
            ]
        );
        for r in rules() {
            let text = r.severity_text();
            if r.unplaced.is_some() {
                assert_eq!(text, "error; warning when the receiver cannot be placed");
            } else {
                assert!(!text.contains("receiver"), "{}: {text}", r.id);
            }
        }
    }

    fn explain_of(id: &str) -> &'static str {
        rules().iter().find(|r| r.id == id).unwrap().explain
    }

    #[test]
    fn wallet_and_signing_methods_are_left_to_node_signing_by_the_text_too() {
        let text = explain_of("ts/unlisted-method");
        assert!(text.contains("are left to ts/node-signing"), "{text}");
        assert!(!text.contains("HTTP transport"), "{text}");
    }

    #[test]
    fn no_rule_text_says_a_sentence_twice() {
        for r in rules() {
            let sentences: Vec<&str> = r
                .explain
                .split(". ")
                .map(|s| s.trim_end_matches('.'))
                .collect();
            for (i, s) in sentences.iter().enumerate() {
                assert!(!sentences[i + 1..].contains(s), "{}: {s}", r.id);
            }
        }
        let text = explain_of("ts/filtered-read");
        assert_eq!(text.matches("cannot see").count(), 1, "{text}");
    }

    #[test]
    fn the_parse_error_text_says_a_disable_comment_does_not_silence_it() {
        let r = rules().iter().find(|r| r.id == "parse-error").unwrap();
        assert!(
            r.explain
                .contains("A disable comment does not silence this rule"),
            "{}",
            r.explain
        );
    }

    #[test]
    fn every_rule_has_texts() {
        for r in rules() {
            assert!(!r.summary.is_empty() && !r.explain.is_empty(), "{}", r.id);
        }
    }
}
