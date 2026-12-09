//! `hardhat.config.*`, parsed with the script front end: keys in string and
//! template literals, fork settings under `networks`, EVM versions under
//! `solidity`. A file that does not parse has its raw text searched for keys.
//!
//! The settings are read from every object literal of the file that has a
//! `networks` or a `solidity` property, so that `module.exports = {...}`,
//! `export default {...}`, `const config = {...}` and
//! `defineConfig({...})` are all read. Only literals count: a setting held
//! in a variable or built by a call gives no finding.

use super::{
    evm_message, fork_message, key_instead, key_message, newer_than_paris, raw_key_findings,
    EVM_INSTEAD, EVM_VERSION, FORK, FORK_INSTEAD, KEY_IN_CONFIG,
};
use crate::ts::{
    counted_keys, literal_text, scan_with, sole_property, strip, FileRule, RawSearch, RuleCx,
    Rules, ScriptScan, Signal, StringRule, TemplateRule,
};
use crate::{Finding, LineIndex};
use oxc_ast::ast::{
    Expression, ObjectExpression, ObjectProperty, ObjectPropertyKind, Program, StringLiteral,
    TemplateLiteral,
};
use oxc_ast_visit::{walk, Visit};
use oxc_span::Span;
use std::path::Path;

/// How Hardhat reads a value from the environment, for the key's advice.
const KEY_HOW: &str =
    "read its replacement through process.env or one of Hardhat's configuration variables";

/// The rules of a Hardhat configuration; no rule of the script scan.
const RULES: Rules<'static> = Rules {
    calls: &[],
    news: &[],
    strings: &[key_in_string as StringRule],
    templates: &[key_in_template as TemplateRule],
    files: &[settings as FileRule],
};

pub(super) fn scan(path: &Path, src: &str, enabled: &dyn Fn(&str) -> bool) -> ScriptScan {
    let keys = |lines: &LineIndex<'_>| {
        if enabled(KEY_IN_CONFIG) {
            raw_key_findings(path, src, lines, &key_instead(KEY_HOW))
        } else {
            Vec::new()
        }
    };
    let raw = RawSearch {
        run: &keys,
        note: "only the search for keys ran on it",
    };
    let mut scan = scan_with(path, src, &Signal::default(), enabled, &RULES, Some(raw));
    scan.findings.sort_by_key(|f| (f.start, f.rule));
    scan
}

/// A key in a string literal, read as written in the source.
fn key_in_string(s: &StringLiteral<'_>, cx: &RuleCx<'_>, out: &mut Vec<Finding>) {
    if let Some(raw) = s.raw.as_ref() {
        keys_in(raw.as_str(), s.span.start, cx, out);
    }
}

/// A key in a piece of a template literal; each piece between
/// interpolations is read alone.
fn key_in_template(t: &TemplateLiteral<'_>, cx: &RuleCx<'_>, out: &mut Vec<Finding>) {
    for q in &t.quasis {
        keys_in(q.value.raw.as_str(), q.span.start, cx, out);
    }
}

fn keys_in(text: &str, base: u32, cx: &RuleCx<'_>, out: &mut Vec<Finding>) {
    for (start, end) in counted_keys(text) {
        let span = Span::new(base + start as u32, base + end as u32);
        let message = key_message(&text[start..end]);
        out.extend(cx.finding(KEY_IN_CONFIG, span, message, key_instead(KEY_HOW)));
    }
}

/// `cfg/fork` and `cfg/evm-version` in every object literal that holds the
/// configuration's `networks` or `solidity`.
fn settings(p: &Program<'_>, cx: &RuleCx<'_>, out: &mut Vec<Finding>) {
    let mut walker = Settings { cx, out };
    walker.visit_program(p);
}

struct Settings<'w, 's> {
    cx: &'w RuleCx<'s>,
    out: &'w mut Vec<Finding>,
}

impl<'a> Visit<'a> for Settings<'_, '_> {
    fn visit_object_expression(&mut self, it: &ObjectExpression<'a>) {
        if let Some(networks) = object_of(it, "networks") {
            self.networks(networks);
        }
        if let Some(solidity) = object_of(it, "solidity") {
            self.solidity(solidity);
        }
        walk::walk_object_expression(self, it);
    }
}

impl Settings<'_, '_> {
    /// `networks.hardhat.forking` (Hardhat 2), and `forking` in a network of
    /// the literal type `edr-simulated` (Hardhat 3).
    fn networks(&mut self, networks: &ObjectExpression<'_>) {
        if !(self.cx.enabled)(FORK) {
            return;
        }
        for (name, network) in entries(networks) {
            let Some(network) = as_object(&network.value) else {
                continue;
            };
            let setting = if name == "hardhat" {
                "networks.hardhat.forking"
            } else if sole_property(network, "type")
                .and_then(|t| literal_text(&t.value))
                .is_some_and(|(t, _)| t == "edr-simulated")
            {
                "forking on an edr-simulated network"
            } else {
                continue;
            };
            let Some(forking) = sole_property(network, "forking") else {
                continue;
            };
            let Some(options) = as_object(&forking.value) else {
                continue;
            };
            // `enabled` defaults to true; a value that is not a literal is
            // not certain.
            let on = match sole_property(options, "enabled").map(|e| strip(&e.value)) {
                None => true,
                Some(Expression::BooleanLiteral(b)) => b.value,
                Some(_) => false,
            };
            if on {
                self.out.extend(self.cx.finding(
                    FORK,
                    forking.span,
                    fork_message(&format!("{setting} makes the test node fork a network.")),
                    FORK_INSTEAD.to_string(),
                ));
            }
        }
    }

    /// `settings.evmVersion` of the `solidity` object, and of each entry of
    /// its `compilers`, `overrides` and (Hardhat 3) `profiles`, at any depth.
    fn solidity(&mut self, solidity: &ObjectExpression<'_>) {
        if let Some(settings) = object_of(solidity, "settings") {
            self.evm_version(settings);
        }
        if let Some(compilers) = sole_property(solidity, "compilers") {
            if let Expression::ArrayExpression(a) = strip(&compilers.value) {
                for e in &a.elements {
                    if let Some(entry) = e.as_expression().and_then(as_object) {
                        self.solidity(entry);
                    }
                }
            }
        }
        for name in ["overrides", "profiles"] {
            if let Some(group) = object_of(solidity, name) {
                for (_, entry) in entries(group) {
                    if let Some(entry) = as_object(&entry.value) {
                        self.solidity(entry);
                    }
                }
            }
        }
    }

    fn evm_version(&mut self, settings: &ObjectExpression<'_>) {
        if !(self.cx.enabled)(EVM_VERSION) {
            return;
        }
        let Some(p) = sole_property(settings, "evmVersion") else {
            return;
        };
        let Some(version) = literal_text(&p.value).and_then(|(v, _)| newer_than_paris(v)) else {
            return;
        };
        self.out.extend(self.cx.finding(
            EVM_VERSION,
            p.span,
            evm_message("evmVersion", version),
            EVM_INSTEAD.to_string(),
        ));
    }
}

/// The expression as an object literal, through parentheses and type
/// assertions.
fn as_object<'e, 'a>(e: &'e Expression<'a>) -> Option<&'e ObjectExpression<'a>> {
    match strip(e) {
        Expression::ObjectExpression(o) => Some(o),
        _ => None,
    }
}

/// The property `key` of an object literal, when it is set once to an
/// object literal.
fn object_of<'o, 'a>(obj: &'o ObjectExpression<'a>, key: &str) -> Option<&'o ObjectExpression<'a>> {
    as_object(&sole_property(obj, key)?.value)
}

/// The properties of an object literal with a static name, in source
/// order; spreads and computed keys are skipped.
fn entries<'o, 'a>(
    obj: &'o ObjectExpression<'a>,
) -> impl Iterator<Item = (String, &'o ObjectProperty<'a>)> {
    obj.properties.iter().filter_map(|p| match p {
        ObjectPropertyKind::ObjectProperty(p) if !p.computed => {
            Some((p.key.static_name()?.into_owned(), &**p))
        }
        _ => None,
    })
}
