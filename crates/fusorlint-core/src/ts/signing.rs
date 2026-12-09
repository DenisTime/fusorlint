//! Rules about signing by the node, multicall, WebSocket transports and
//! reads that the documentation lists as served in part.

use super::signal::strip;
use super::{Origin, RuleCx, SERVED_METHODS};
use crate::data::facts;
use crate::Finding;
use oxc_ast::ast::{
    Argument, CallExpression, Expression, NewExpression, ObjectExpression, ObjectProperty,
    ObjectPropertyKind, Program, TemplateLiteral,
};
use oxc_ast_visit::{walk, Visit};
use oxc_span::{GetSpan, Span};

const NODE_SIGNING: &str = "ts/node-signing";
const MULTICALL: &str = "ts/multicall";
const WEBSOCKET: &str = "ts/websocket";
const FILTERED_READ: &str = "ts/filtered-read";

/// The argument at `i`, if it is an object literal.
fn object_at<'c, 'a>(args: &'c [Argument<'a>], i: usize) -> Option<&'c ObjectExpression<'a>> {
    match args.get(i)?.as_expression().map(strip)? {
        Expression::ObjectExpression(o) => Some(o),
        _ => None,
    }
}

/// The first argument of a call, if it is an object literal.
fn first_object<'c, 'a>(args: &'c [Argument<'a>]) -> Option<&'c ObjectExpression<'a>> {
    object_at(args, 0)
}

/// The property `key` of an object literal, if it is given once and no later
/// spread or computed key may replace it.
pub(crate) fn sole_property<'o, 'a>(
    obj: &'o ObjectExpression<'a>,
    key: &str,
) -> Option<&'o ObjectProperty<'a>> {
    let mut found = None;
    let mut count = 0;
    let mut overridable = false;
    for p in &obj.properties {
        match p {
            ObjectPropertyKind::ObjectProperty(p)
                if !p.computed && p.key.static_name().as_deref() == Some(key) =>
            {
                count += 1;
                found = Some(&**p);
            }
            ObjectPropertyKind::ObjectProperty(p) if p.computed => {
                overridable |= found.is_some();
            }
            ObjectPropertyKind::SpreadProperty(_) => overridable |= found.is_some(),
            ObjectPropertyKind::ObjectProperty(_) => {}
        }
    }
    (count == 1 && !overridable).then_some(found).flatten()
}

fn has_key(obj: &ObjectExpression<'_>, key: &str) -> bool {
    obj.properties.iter().any(|p| {
        matches!(p, ObjectPropertyKind::ObjectProperty(p)
            if !p.computed && p.key.static_name().as_deref() == Some(key))
    })
}

/// Whether the object literal sets `key` to the literal `true`.
fn is_true(obj: &ObjectExpression<'_>, key: &str) -> bool {
    sole_property(obj, key)
        .is_some_and(|p| matches!(strip(&p.value), Expression::BooleanLiteral(b) if b.value))
}

/// The text of a string literal, or of a template literal without
/// expressions (and so of one piece), with its span.
pub(crate) fn literal_text<'e>(e: &'e Expression<'_>) -> Option<(&'e str, Span)> {
    match strip(e) {
        Expression::StringLiteral(s) => Some((s.value.as_str(), s.span)),
        Expression::TemplateLiteral(t) if t.expressions.is_empty() && t.quasis.len() == 1 => {
            let text = t.quasis[0].value.cooked.as_ref()?;
            Some((text.as_str(), t.span))
        }
        _ => None,
    }
}

// --- ts/node-signing ---

/// The rule table's advice, word for word.
const SIGN_LOCALLY_TABLE: &str =
    "Sign in your own code with a local account, then send the raw transaction.";

const LOCAL_ACCOUNT: &str = "Give the client a local account, for example \
     privateKeyToAccount(process.env.PRIVATE_KEY), so that viem signs in your code and sends the \
     raw transaction.";

/// Whether a raw method asks the node to sign or to give out its accounts,
/// or is a wallet method. These belong to `ts/node-signing` alone:
/// `ts/unlisted-method` leaves them out.
pub(super) fn is_node_signing_method(m: &str) -> bool {
    matches!(
        m,
        "eth_sendTransaction" | "eth_accounts" | "eth_requestAccounts" | "personal_sign"
    ) || m.starts_with("eth_sign")
        || m.starts_with("wallet_")
}

fn what_it_asks(m: &str) -> &'static str {
    if m.starts_with("wallet_") {
        "is a wallet method, meant for a wallet in the browser and not for a node reached over HTTP"
    } else if m == "eth_accounts" || m == "eth_requestAccounts" {
        "asks the node for the accounts whose keys it holds"
    } else {
        "asks the node to sign with a key it holds"
    }
}

/// The method named by a raw request: `x.request({ method: "..." })` or
/// `x.send("...", params)`, as a string literal or a template literal
/// without expressions.
fn raw_method<'c>(prop: &str, call: &'c CallExpression<'_>) -> Option<(&'c str, Span)> {
    let value = match prop {
        "request" => &sole_property(first_object(&call.arguments)?, "method")?.value,
        "send" => call.arguments.first()?.as_expression()?,
        _ => return None,
    };
    literal_text(value)
}

/// Raw signing methods and ethers `getSigner()` on a client or provider built
/// in this file over HTTP. A browser wallet, Hardhat, or a client received
/// from elsewhere is left alone.
pub(crate) fn node_signing_call(
    call: &CallExpression<'_>,
    cx: &RuleCx<'_>,
    out: &mut Vec<Finding>,
) {
    if !(cx.signal.viem || cx.signal.ethers) {
        return;
    }
    let Expression::StaticMemberExpression(m) = strip(&call.callee) else {
        return;
    };
    let prop = m.property.name.as_str();
    if !matches!(prop, "request" | "send" | "getSigner") {
        return;
    }
    if cx.scope.origin_of_expr(&m.object) != Origin::Http {
        return;
    }
    if prop == "getSigner" {
        let Some(data) = facts().ethers_calls.iter().find(|c| c.name == "getSigner") else {
            return;
        };
        let needs = &data.needs;
        out.extend(cx.finding(
            NODE_SIGNING,
            Span::new(m.property.span.start, call.span.end),
            format!(
                "`getSigner()` on a provider built over HTTP asks the node for its accounts \
                 (`{needs}`) and leaves the signing to the node; `{needs}` is not among {SERVED_METHODS}."
            ),
            data.instead.clone(),
        ));
        return;
    }
    let Some((method, span)) = raw_method(prop, call) else {
        return;
    };
    if !is_node_signing_method(method) || facts().served.contains(method) {
        return;
    }
    out.extend(cx.finding(
        NODE_SIGNING,
        span,
        format!(
            "`{method}` {}, and it is not among {SERVED_METHODS}.",
            what_it_asks(method)
        ),
        format!("{SIGN_LOCALLY_TABLE} Leave wallet methods to a wallet in the browser."),
    ));
}

/// Whether a template literal is an address: its text starts with `0x`.
fn template_is_address(t: &TemplateLiteral<'_>) -> bool {
    t.quasis
        .first()
        .is_some_and(|q| q.value.raw.as_str().to_ascii_lowercase().starts_with("0x"))
}

/// A viem wallet client over HTTP whose `account` is an address written as a
/// string or an address template: viem then asks the node to sign. Run over
/// the whole file, since the client's origin is read from the call as an
/// expression.
pub(crate) fn wallet_account_file(program: &Program<'_>, cx: &RuleCx<'_>, out: &mut Vec<Finding>) {
    if !cx.signal.viem || !(cx.enabled)(NODE_SIGNING) {
        return;
    }
    let mut v = WalletAccounts {
        cx,
        spans: Vec::new(),
    };
    v.visit_program(program);
    for span in v.spans {
        out.extend(cx.finding(
            NODE_SIGNING,
            span,
            format!(
                "This wallet client has an address as its account and an HTTP transport, so \
                 viem asks the node to sign (eth_sendTransaction, eth_signTypedData_v4, \
                 personal_sign); these are not among {SERVED_METHODS}."
            ),
            LOCAL_ACCOUNT.to_string(),
        ));
    }
}

struct WalletAccounts<'c, 's> {
    cx: &'c RuleCx<'s>,
    spans: Vec<Span>,
}

impl<'a> Visit<'a> for WalletAccounts<'_, '_> {
    fn visit_expression(&mut self, e: &Expression<'a>) {
        if let Expression::CallExpression(c) = e {
            if self.cx.scope.library_callee(&c.callee) == Some("createWalletClient")
                && self.cx.scope.origin_of_expr(e) == Origin::Http
            {
                let account = first_object(&c.arguments)
                    .and_then(|o| sole_property(o, "account"))
                    .map(|p| &p.value);
                if let Some(account) = account {
                    let is_address = match strip(account) {
                        Expression::StringLiteral(_) => true,
                        Expression::TemplateLiteral(t) => template_is_address(t),
                        _ => false,
                    };
                    if is_address {
                        self.spans.push(account.span());
                    }
                }
            }
        }
        walk::walk_expression(self, e);
    }
}

// --- ts/multicall ---

/// The rule table's reason, word for word.
const MULTICALL_ASSUMPTION: &str = "rests on an assumption of this tool, not on a page of \
     Quant's documentation: a multicall goes through a helper contract, and the tool does not \
     assume that contract is deployed on the target.";

/// The rule table's advice, word for word.
const MULTICALL_INSTEAD: &str =
    "Send the reads one by one, or check the helper contract is deployed.";

/// viem `multicall`: the action imported from viem, a viem client's
/// `multicall({ contracts })`, and `batch: { multicall }` in the options of
/// a client or of wagmi's `createConfig`. A multicall marked
/// `deployless: true` needs no helper contract and is left alone.
pub(crate) fn multicall_call(call: &CallExpression<'_>, cx: &RuleCx<'_>, out: &mut Vec<Finding>) {
    if !cx.viem() {
        return;
    }
    let mut flag = |span: Span, what: &str| {
        out.extend(cx.finding(
            MULTICALL,
            span,
            format!("{what} This finding {MULTICALL_ASSUMPTION}"),
            format!(
                "{MULTICALL_INSTEAD} viem can also run the batch without the helper contract, \
                 with `deployless: true`."
            ),
        ));
    };
    if cx.scope.imported_callee(&call.callee) == Some("multicall") {
        if !object_at(&call.arguments, 1).is_some_and(|o| is_true(o, "deployless")) {
            flag(
                call.callee.span(),
                "viem `multicall` batches reads into one call to a helper contract.",
            );
        }
        return;
    }
    if matches!(
        cx.scope.library_callee(&call.callee),
        Some("createPublicClient" | "createClient" | "createWalletClient" | "createConfig")
    ) {
        let batch = first_object(&call.arguments)
            .and_then(|o| sole_property(o, "batch"))
            .map(|p| strip(&p.value));
        let Some(Expression::ObjectExpression(batch)) = batch else {
            return;
        };
        let Some(p) = sole_property(batch, "multicall") else {
            return;
        };
        let on = match strip(&p.value) {
            Expression::BooleanLiteral(b) => b.value,
            Expression::ObjectExpression(o) => !is_true(o, "deployless"),
            _ => false,
        };
        if on {
            flag(
                p.span,
                "`batch: { multicall }` makes viem group reads into calls to a helper contract.",
            );
        }
        return;
    }
    // A client's `multicall`: the receiver must be a client built in this
    // file, and the argument must have viem's shape. An ethers provider has
    // no such method, so one that is wrapped by a package of its own does
    // not take `{ contracts }`.
    let Expression::StaticMemberExpression(m) = strip(&call.callee) else {
        return;
    };
    if m.property.name != "multicall" || cx.scope.origin_of_expr(&m.object) == Origin::Unknown {
        return;
    }
    let Some(options) = first_object(&call.arguments) else {
        return;
    };
    if has_key(options, "contracts") && !is_true(options, "deployless") {
        flag(
            m.property.span,
            "`multicall` batches reads into one call to a helper contract.",
        );
    }
}

// --- ts/websocket ---

/// The rule table's reason, word for word.
const WEBSOCKET_WHY: &str = "This rests on an assumption of this tool: Quant's documentation \
     gives an HTTPS address and names subscriptions as a rejected category, but it does not \
     mention a WebSocket address.";

/// The rule table's advice, word for word.
const WEBSOCKET_INSTEAD: &str = "Use an HTTP transport and poll.";

/// viem `webSocket(...)`, imported from viem or from wagmi.
pub(crate) fn websocket_call(call: &CallExpression<'_>, cx: &RuleCx<'_>, out: &mut Vec<Finding>) {
    if cx.viem() && cx.scope.imported_callee(&call.callee) == Some("webSocket") {
        out.extend(cx.finding(
            WEBSOCKET,
            call.span,
            format!("A viem `webSocket()` transport is used. {WEBSOCKET_WHY}"),
            WEBSOCKET_INSTEAD.to_string(),
        ));
    }
}

/// ethers `new WebSocketProvider(...)`.
pub(crate) fn websocket_new(n: &NewExpression<'_>, cx: &RuleCx<'_>, out: &mut Vec<Finding>) {
    if cx.signal.ethers && cx.scope.library_callee(&n.callee) == Some("WebSocketProvider") {
        out.extend(cx.finding(
            WEBSOCKET,
            n.span,
            format!("An ethers `WebSocketProvider` is used. {WEBSOCKET_WHY}"),
            WEBSOCKET_INSTEAD.to_string(),
        ));
    }
}

// --- ts/filtered-read ---

/// The reads that the data marks as served in part.
pub(super) const FILTERED_READS: [&str; 6] = [
    "getBlock",
    "getTransaction",
    "getTransactionReceipt",
    "getCode",
    "getStorageAt",
    "getProof",
];

/// ethers' names for the same reads, where they differ from viem's.
pub(super) const ETHERS_FILTERED_READS: [&str; 1] = ["getStorage"];

/// The rule table's advice, word for word.
const FILTERED_INSTEAD: &str = "By the documentation, a result may be left out when the key \
                                cannot see it: do not take a missing result as proof that it does \
                                not exist.";

/// Off by default: once for each file, at the first read that the
/// documentation lists as served in part, on a client of a known origin if
/// the file has one, else on any receiver.
pub(crate) fn filtered_read_file(program: &Program<'_>, cx: &RuleCx<'_>, out: &mut Vec<Finding>) {
    if !(cx.signal.viem || cx.signal.ethers) || !(cx.enabled)(FILTERED_READ) {
        return;
    }
    let mut v = FirstRead {
        cx,
        known: None,
        any: None,
    };
    v.visit_program(program);
    let Some((name, span)) = v.known.or(v.any) else {
        return;
    };
    out.extend(cx.finding(
        FILTERED_READ,
        span,
        format!(
            "`{name}` is among the reads that Quant's documentation lists as served only in \
             part: a result that belongs to an account the key cannot see may be left out. This \
             finding comes once for each file, at the first such read."
        ),
        FILTERED_INSTEAD.to_string(),
    ));
}

type Read = Option<(&'static str, Span)>;

struct FirstRead<'c, 's> {
    cx: &'c RuleCx<'s>,
    /// The first read on a client or provider of a known origin.
    known: Read,
    /// The first read on any receiver.
    any: Read,
}

fn keep_first(slot: &mut Read, read: (&'static str, Span)) {
    if slot.is_none_or(|(_, s)| read.1.start < s.start) {
        *slot = Some(read);
    }
}

impl<'a> Visit<'a> for FirstRead<'_, '_> {
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        // The read's name, where it is, and its receiver: the object of a
        // member call, or the client passed first to an action.
        let found = match strip(&it.callee) {
            Expression::StaticMemberExpression(m) => {
                Some((m.property.name.as_str(), m.property.span, Some(&m.object)))
            }
            _ => None,
        }
        .or_else(|| {
            let name = self.cx.scope.library_callee(&it.callee)?;
            let client = it.arguments.first().and_then(|a| a.as_expression());
            Some((name, it.callee.span(), client))
        });
        if let Some((name, span, receiver)) = found {
            let read = FILTERED_READS
                .iter()
                .chain(ETHERS_FILTERED_READS.iter())
                .find(|r| **r == name);
            if let Some(read) = read {
                keep_first(&mut self.any, (read, span));
                if receiver.is_some_and(|r| self.cx.scope.origin_of_expr(r) != Origin::Unknown) {
                    keep_first(&mut self.known, (read, span));
                }
            }
        }
        walk::walk_call_expression(self, it);
    }
}

#[cfg(test)]
mod tests {
    use crate::rules::rules;
    use crate::ts::{file_signal, scan_script};
    use crate::{Finding, Severity, Source};
    use std::path::{Path, PathBuf};

    fn path_of(dir: &str, file: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(dir)
            .join(file)
    }

    /// Scans a fixture with its real signal, keeping the findings of `rule`.
    fn scan_with(dir: &str, file: &str, enabled: &dyn Fn(&str) -> bool) -> (String, Vec<Finding>) {
        let path = path_of(dir, file);
        let src = std::fs::read_to_string(&path).unwrap();
        let signal = file_signal(&path, &src, &|p: &Path| std::fs::read_to_string(p).ok());
        // A clean result must not come from a file that does not parse, nor
        // from a look-alike that lost its signal by mistake.
        let parsed = scan_script(&path, &src, &signal, &|id| id == "parse-error");
        assert!(parsed.is_empty(), "{file}: {parsed:#?}");
        assert_eq!(
            signal.viem || signal.ethers,
            !file.contains("no-signal"),
            "{dir}/{file}: {signal:?}"
        );
        let out = scan_script(&path, &src, &signal, enabled);
        (src, out)
    }

    fn scan(dir: &str, file: &str, rule: &'static str) -> (String, Vec<Finding>) {
        scan_with(dir, file, &move |id: &str| id == rule)
    }

    /// The lines marked `// flagged` in a fixture.
    fn marked(src: &str) -> Vec<u32> {
        src.lines()
            .enumerate()
            .filter(|(_, l)| l.contains("// flagged"))
            .map(|(i, _)| i as u32 + 1)
            .collect()
    }

    fn lines(out: &[Finding]) -> Vec<u32> {
        let mut l: Vec<u32> = out.iter().map(|f| f.start.line).collect();
        l.sort_unstable();
        l
    }

    /// Every finding is of `rule` with `severity`, on exactly the marked lines.
    fn assert_flagged(
        dir: &str,
        file: &str,
        rule: &'static str,
        severity: Severity,
    ) -> Vec<Finding> {
        let (src, out) = scan(dir, file, rule);
        for f in &out {
            assert_eq!(f.rule, rule, "{f:?}");
            assert_eq!(f.severity, severity, "{f:?}");
            assert!(!f.message.is_empty() && !f.instead.is_empty(), "{f:?}");
        }
        assert_eq!(lines(&out), marked(&src), "{file}: {out:#?}");
        out
    }

    fn assert_clean(dir: &str, file: &str, rule: &'static str) {
        let (_, out) = scan(dir, file, rule);
        assert!(out.is_empty(), "{dir}/{file}: {out:#?}");
    }

    fn by_default(id: &str) -> bool {
        rules().iter().any(|r| r.id == id && r.default_on)
    }

    // --- ts/node-signing ---

    #[test]
    fn node_signing_flags_raw_signing_wallet_accounts_and_get_signer_over_http() {
        let out = assert_flagged(
            "ts-node-signing",
            "flagged.ts",
            "ts/node-signing",
            Severity::Error,
        );
        assert!(out.iter().all(|f| matches!(f.source, Source::Docs(_))));
        assert!(
            out[0].message.contains("`eth_sendTransaction`"),
            "{}",
            out[0].message
        );
        assert!(out[0].message.contains("Quant's documentation"));
    }

    #[test]
    fn node_signing_leaves_wallet_hardhat_unknown_and_local_accounts_alone() {
        for file in [
            "clean.ts",
            "clean-dapp-viem.ts",
            "clean-dapp-ethers.ts",
            "clean-hardhat.ts",
        ] {
            assert_clean("ts-node-signing", file, "ts/node-signing");
        }
    }

    #[test]
    fn node_signing_is_silent_on_a_node_written_out_as_local() {
        let head = "import { createWalletClient, http } from \"viem\";\n\
                    import { ethers } from \"ethers\";\n";
        let signing = |body: &str| {
            let src = format!("{head}{body}");
            let path = Path::new("a.ts");
            let signal = file_signal(path, &src, &|_| None);
            scan_script(path, &src, &signal, &|id| id == "ts/node-signing").len()
        };
        for url in [
            "http://127.0.0.1:8545",
            "http://localhost:8545/",
            "http://[::1]:8545",
            "ws://0.0.0.0:8546",
        ] {
            for body in [
                format!("const p = new ethers.JsonRpcProvider(\"{url}\");\nawait p.getSigner(0);\n"),
                format!(
                    "const p = new ethers.JsonRpcProvider(`{url}`);\n\
                     await p.send(\"eth_accounts\", []);\n"
                ),
                format!(
                    "const w = createWalletClient({{ account: \"0x1\", transport: http(\"{url}\") }});\n\
                     await w.request({{ method: \"eth_sendTransaction\" }});\n"
                ),
            ] {
                assert_eq!(signing(&body), 0, "{body}");
            }
        }
        // A URL of another host, a URL from a variable, or none: as before.
        for body in [
            "const p = new ethers.JsonRpcProvider(\"https://rpc.example\");\nawait p.getSigner(0);\n",
            "const u = \"http://127.0.0.1:8545\";\n\
             const p = new ethers.JsonRpcProvider(u);\nawait p.getSigner(0);\n",
            "const p = new ethers.JsonRpcProvider();\nawait p.getSigner(0);\n",
            "const p = new ethers.JsonRpcProvider(`http://${host}:8545`);\nawait p.getSigner(0);\n",
            "const w = createWalletClient({ account: \"0x1\", transport: http() });\n",
        ] {
            assert_eq!(signing(body), 1, "{body}");
        }
    }

    #[test]
    fn node_signing_is_silent_without_the_signal() {
        let src = "const c = createPublicClient({ transport: http(u) });\n\
                   await c.request({ method: \"eth_sendTransaction\" });\n\
                   const w = createWalletClient({ account: \"0x1\", transport: http(u) });\n\
                   new JsonRpcProvider(u).getSigner();\n";
        let out = scan_script(
            Path::new("a.ts"),
            src,
            &crate::ts::Signal::default(),
            &|id| id == "ts/node-signing",
        );
        assert!(out.is_empty(), "{out:#?}");
    }

    // --- ts/multicall ---

    #[test]
    fn multicall_flags_calls_and_the_batch_option_as_an_assumption() {
        let out = assert_flagged(
            "ts-multicall",
            "flagged.ts",
            "ts/multicall",
            Severity::Warning,
        );
        for f in &out {
            assert_eq!(f.source, Source::Assumption);
            assert!(
                f.message.contains("assumption of this tool"),
                "{}",
                f.message
            );
        }
    }

    #[test]
    fn multicall_leaves_look_alikes_alone() {
        for file in [
            "clean.ts",
            "clean-no-signal.ts",
            "clean-ethers-router.ts",
            "clean-global.ts",
        ] {
            assert_clean("ts-multicall", file, "ts/multicall");
        }
    }

    // --- ts/websocket ---

    #[test]
    fn websocket_flags_viem_and_ethers_sockets_as_an_assumption() {
        let out = assert_flagged(
            "ts-websocket",
            "flagged.ts",
            "ts/websocket",
            Severity::Warning,
        );
        for f in &out {
            assert_eq!(f.source, Source::Assumption);
            assert!(
                f.message.contains("assumption of this tool"),
                "{}",
                f.message
            );
            assert!(f.message.contains("WebSocket address"), "{}", f.message);
        }
    }

    #[test]
    fn websocket_leaves_look_alikes_alone() {
        for file in ["clean.ts", "clean-no-signal.ts", "clean-global.ts"] {
            assert_clean("ts-websocket", file, "ts/websocket");
        }
    }

    // --- ts/filtered-read ---

    const FILTERED_FLAGGED: [&str; 6] = [
        "flagged.ts",
        "flagged-ethers.ts",
        "flagged-action.ts",
        "flagged-known-receiver.ts",
        "flagged-received.ts",
        "flagged-ethers-storage.ts",
    ];

    #[test]
    fn filtered_read_is_off_by_default() {
        for file in FILTERED_FLAGGED {
            let (_, out) = scan_with("ts-filtered-read", file, &by_default);
            assert!(
                out.iter().all(|f| f.rule != "ts/filtered-read"),
                "{file}: {out:#?}"
            );
        }
    }

    #[test]
    fn filtered_read_switched_on_gives_one_info_per_file_at_the_first_read() {
        for file in FILTERED_FLAGGED {
            let out = assert_flagged("ts-filtered-read", file, "ts/filtered-read", Severity::Info);
            assert_eq!(out.len(), 1, "{file}");
            assert!(matches!(out[0].source, Source::Docs(_)));
        }
        let (_, out) = scan("ts-filtered-read", "flagged.ts", "ts/filtered-read");
        assert!(out[0].message.contains("`getBlock`"), "{}", out[0].message);
        let (_, out) = scan(
            "ts-filtered-read",
            "flagged-ethers-storage.ts",
            "ts/filtered-read",
        );
        assert!(
            out[0].message.contains("`getStorage`"),
            "{}",
            out[0].message
        );
    }

    #[test]
    fn filtered_read_leaves_look_alikes_alone() {
        for file in ["clean.ts", "clean-no-signal.ts"] {
            assert_clean("ts-filtered-read", file, "ts/filtered-read");
        }
    }

    #[test]
    fn filtered_reads_are_the_partly_rows_of_the_data() {
        let partly: Vec<&str> = crate::data::facts()
            .viem_partly
            .iter()
            .map(|a| a.action.as_str())
            .collect();
        for name in super::FILTERED_READS {
            assert!(partly.contains(&name), "{name}");
        }
    }

    #[test]
    fn get_signer_needs_come_from_the_data() {
        let c = crate::data::facts()
            .ethers_calls
            .iter()
            .find(|c| c.name == "getSigner")
            .unwrap();
        let (_, out) = scan("ts-node-signing", "flagged.ts", "ts/node-signing");
        let f = out
            .iter()
            .find(|f| f.message.contains("getSigner"))
            .expect("a getSigner finding");
        assert!(f.message.contains(&c.needs), "{}", f.message);
        assert_eq!(f.instead, c.instead);
    }

    // --- texts ---

    fn explain(id: &str) -> &'static str {
        rules().iter().find(|r| r.id == id).unwrap().explain
    }

    #[test]
    fn texts_that_repeat_the_rule_table_match_it_word_for_word() {
        for (id, text) in [
            ("ts/node-signing", super::SIGN_LOCALLY_TABLE),
            ("ts/multicall", super::MULTICALL_ASSUMPTION),
            ("ts/multicall", super::MULTICALL_INSTEAD),
            ("ts/websocket", super::WEBSOCKET_WHY),
            ("ts/websocket", super::WEBSOCKET_INSTEAD),
            ("ts/filtered-read", super::FILTERED_INSTEAD),
        ] {
            assert!(explain(id).contains(text), "{id}: {text}");
        }
    }

    #[test]
    fn findings_do_not_speak_of_what_the_service_does() {
        let all = |_: &str| true;
        let mut seen = 0;
        for (dir, files) in [
            ("ts-node-signing", &["flagged.ts"][..]),
            ("ts-multicall", &["flagged.ts"][..]),
            ("ts-websocket", &["flagged.ts"][..]),
            ("ts-filtered-read", &FILTERED_FLAGGED[..]),
        ] {
            for file in files {
                let (_, out) = scan_with(dir, file, &all);
                for f in out {
                    seen += 1;
                    for text in [&f.message, &f.instead] {
                        let lower = text.to_lowercase();
                        for b in crate::rules::SERVICE_CLAIMS {
                            assert!(!lower.contains(b), "{}: {b} in {text}", f.rule);
                        }
                    }
                }
            }
        }
        assert!(seen > 20, "{seen}");
    }
}
