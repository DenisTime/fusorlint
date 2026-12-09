//! TypeScript and JavaScript: parse a script and run the rules on it.

mod calls;
mod secrets;
mod signal;
mod signing;
#[cfg(test)]
mod speed_tests;

pub use signal::{file_signal, Neighbour, Origin, Scope, Signal};

pub(crate) use secrets::counted_keys;
pub(crate) use signal::strip;
pub(crate) use signing::{literal_text, sole_property};

/// The served methods, as the messages of the rules name them: "... is not
/// among {SERVED_METHODS}".
pub(crate) const SERVED_METHODS: &str = "the methods that Quant's documentation lists as served";

use crate::{Finding, LineIndex};
use oxc_allocator::Allocator;
use oxc_ast::ast::{CallExpression, NewExpression, Program, StringLiteral, TemplateLiteral};
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_span::{SourceType, Span};
use std::path::Path;

/// What scanning one script gives: its findings, and the byte offsets at
/// which its comments start (for the disable comments).
#[derive(Debug, Clone, Default)]
pub struct ScriptScan {
    pub findings: Vec<Finding>,
    pub comment_starts: Vec<u32>,
}

/// Scans one script. `enabled` says whether a rule ID is switched on.
///
/// The parser runs in the calling thread and process, on whatever it is
/// given. Code can nest deeply enough to overflow the thread's stack, which
/// aborts the process; a parser can take very long on some inputs, and one
/// that panics is not caught here. A caller that reads files it does not
/// trust should not call this: it should scan each file through a
/// [`crate::Scanner`] in a child process that it can lose and kill, as the
/// `fusorlint` command does.
pub fn scan_script(
    path: &Path,
    src: &str,
    signal: &Signal,
    enabled: &dyn Fn(&str) -> bool,
) -> Vec<Finding> {
    analyse_script(path, src, signal, enabled).findings
}

/// Like [`scan_script`], and also gives the comment offsets.
pub fn analyse_script(
    path: &Path,
    src: &str,
    signal: &Signal,
    enabled: &dyn Fn(&str) -> bool,
) -> ScriptScan {
    scan_with(path, src, signal, enabled, &RULES, None)
}

/// How a script is parsed: by its extension, or as TypeScript with JSX when
/// the extension is not one the parser knows. JavaScript (`.js`, `.mjs`,
/// `.cjs`) is parsed with JSX on, since React projects put JSX there;
/// TypeScript keeps JSX off outside `.tsx`, where `<T>x` is a type assertion.
pub(crate) fn source_type(path: &Path) -> SourceType {
    let st = SourceType::from_path(path).unwrap_or_else(|_| SourceType::tsx());
    if st.is_javascript() {
        st.with_jsx(true)
    } else {
        st
    }
}

/// The rules of the TypeScript front end, by the kind of node they look at.
/// The walk visits the program once, in source order, and hands each node to
/// every rule of its kind, nested nodes included; the file rules run once
/// after the walk. Every rule sees the file's [`Scope`] and [`Signal`].
pub(crate) struct Rules<'r> {
    pub calls: &'r [CallRule],
    pub news: &'r [NewRule],
    /// Every string literal, import sources and directives included.
    pub strings: &'r [StringRule],
    /// Every template literal, tagged ones included.
    pub templates: &'r [TemplateRule],
    pub files: &'r [FileRule],
}

impl Rules<'static> {
    #[cfg(test)]
    pub(crate) const NONE: Rules<'static> = Rules {
        calls: &[],
        news: &[],
        strings: &[],
        templates: &[],
        files: &[],
    };
}

/// The rules that run on every script. Add a rule function to its list, one
/// to a line.
// rustfmt would put a list that holds one rule on one line; skipped, every
// list keeps one rule to a line, so adding a rule adds one line.
#[rustfmt::skip]
const RULES: Rules<'static> = Rules {
    calls: &[
        signing::node_signing_call,
        signing::multicall_call,
        signing::websocket_call,
    ],
    news: &[
        signing::websocket_new,
    ],
    strings: &[
        secrets::key_in_string,
    ],
    templates: &[
        secrets::key_in_template,
    ],
    files: &[
        calls::call_rules,
        signing::wallet_account_file,
        signing::filtered_read_file,
        secrets::transport_rules,
    ],
};

/// A rule about calls: looks at one call and adds its findings to the list.
pub(crate) type CallRule = fn(&CallExpression<'_>, &RuleCx<'_>, &mut Vec<Finding>);
/// A rule about `new` expressions.
pub(crate) type NewRule = fn(&NewExpression<'_>, &RuleCx<'_>, &mut Vec<Finding>);
/// A rule about string literals.
pub(crate) type StringRule = fn(&StringLiteral<'_>, &RuleCx<'_>, &mut Vec<Finding>);
/// A rule about template literals.
pub(crate) type TemplateRule = fn(&TemplateLiteral<'_>, &RuleCx<'_>, &mut Vec<Finding>);
/// A rule about the whole file, run once after the walk.
pub(crate) type FileRule = fn(&Program<'_>, &RuleCx<'_>, &mut Vec<Finding>);

/// What a rule sees besides its node.
pub(crate) struct RuleCx<'s> {
    pub path: &'s Path,
    pub lines: &'s LineIndex<'s>,
    pub signal: &'s Signal,
    pub scope: &'s Scope,
    pub enabled: &'s dyn Fn(&str) -> bool,
}

impl RuleCx<'_> {
    /// Whether viem's names count in this file: it has the viem signal, or
    /// it takes viem's transports or `createConfig` from wagmi.
    pub(crate) fn viem(&self) -> bool {
        self.signal.viem || self.scope.viem_names_from_wagmi()
    }

    /// A finding of `rule` over `span`, with the severity and source of the
    /// rule table, or `None` when the rule is switched off.
    pub(crate) fn finding(
        &self,
        rule: &'static str,
        span: Span,
        message: String,
        instead: String,
    ) -> Option<Finding> {
        make_finding(
            self.path,
            self.lines,
            self.enabled,
            rule,
            span,
            message,
            instead,
        )
    }
}

fn make_finding(
    path: &Path,
    lines: &LineIndex<'_>,
    enabled: &dyn Fn(&str) -> bool,
    rule: &'static str,
    span: Span,
    message: String,
    instead: String,
) -> Option<Finding> {
    if !enabled(rule) {
        return None;
    }
    Some(Finding::new(
        rule,
        path,
        lines.position(span.start),
        lines.position(span.end),
        &message,
        &instead,
    ))
}

/// A search of the raw text, run on a file that does not parse.
pub(crate) struct RawSearch<'r> {
    /// The findings of the search; it checks `enabled` itself.
    pub run: &'r dyn Fn(&LineIndex<'_>) -> Vec<Finding>,
    /// What the `parse-error` message says ran instead, after "so".
    pub note: &'static str,
}

/// Parses the script and runs `rules` on it. A file that does not parse
/// gives one `parse-error` finding, and the findings of `raw` when given.
pub(crate) fn scan_with(
    path: &Path,
    src: &str,
    signal: &Signal,
    enabled: &dyn Fn(&str) -> bool,
    rules: &Rules<'_>,
    raw: Option<RawSearch<'_>>,
) -> ScriptScan {
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, src, source_type(path)).parse();
    let lines = LineIndex::new(src);
    let comment_starts = ret.program.comments.iter().map(|c| c.span.start).collect();
    if ret.panicked || !ret.errors.is_empty() {
        // The earliest error in the file, not the first in the parser's list:
        // the lexer reports some errors before the parser's own.
        let first = ret
            .errors
            .iter()
            .map(|e| {
                let span = e
                    .labels
                    .as_ref()
                    .and_then(|ls| ls.iter().min_by_key(|l| l.offset()))
                    .map(|l| Span::new(l.offset() as u32, (l.offset() + l.len()) as u32));
                (span, e)
            })
            .min_by_key(|(span, _)| span.map_or(u32::MAX, |s| s.start));
        let span = first.and_then(|(s, _)| s).unwrap_or_default();
        let what = first
            .map(|(_, e)| e)
            .map(|e| parser_detail(e.message.trim_end_matches('.')))
            .unwrap_or_else(|| "the parser gave up".to_string());
        let note = raw.as_ref().map_or("no other rule ran on it", |r| r.note);
        let mut findings: Vec<Finding> = make_finding(
            path,
            &lines,
            enabled,
            "parse-error",
            span,
            format!("The file could not be parsed ({what}), so {note}."),
            "Fix the syntax, or exclude the file in fusorlint.toml if it is not meant to be \
             scanned."
                .to_string(),
        )
        .into_iter()
        .collect();
        if let Some(raw) = raw {
            findings.extend((raw.run)(&lines));
        }
        return ScriptScan {
            findings,
            comment_starts,
        };
    }
    let scope = Scope::build(&ret.program);
    let cx = RuleCx {
        path,
        lines: &lines,
        signal,
        scope: &scope,
        enabled,
    };
    let mut walker = Walker {
        cx: &cx,
        rules,
        findings: Vec::new(),
    };
    walker.visit_program(&ret.program);
    let mut findings = walker.findings;
    for rule in rules.files {
        rule(&ret.program, &cx, &mut findings);
    }
    ScriptScan {
        findings,
        comment_starts,
    }
}

/// Token names the parser uses in "Expected `X` but found `Y`": punctuation
/// and the names of token kinds. None of them can be text of the file.
const TOKEN_NAMES: [&str; 40] = [
    "EOF",
    "Identifier",
    "string",
    "float",
    "/regexp/",
    "${}",
    "${",
    "${expr}",
    "#identifier",
    "{",
    "}",
    "(",
    ")",
    "[",
    "]",
    ";",
    ":",
    ",",
    ".",
    "...",
    "=",
    "=>",
    "<",
    ">",
    "?",
    "?.",
    "@",
    "|",
    "&",
    "*",
    "+",
    "-",
    "/",
    "!",
    "~",
    "^",
    "%",
    "==",
    "===",
    "**",
];

/// A parser's message, safe to show. "Expected `X` but found `Y`" and
/// "Expected `X` or `Y` but found `Z`" keep their tokens when each is one of
/// [`TOKEN_NAMES`]; the text shown is then built from those constants only.
/// Any other message goes through `parser_message`.
fn parser_detail(message: &str) -> String {
    let name = |t: &str| TOKEN_NAMES.iter().copied().find(|n| *n == t);
    let named = || -> Option<String> {
        let rest = message.strip_prefix("Expected `")?.strip_suffix('`')?;
        let (expected, found) = rest.split_once("` but found `")?;
        let found = name(found)?;
        let expected = match expected.split_once("` or `") {
            Some((a, b)) => format!("`{}` or `{}`", name(a)?, name(b)?),
            None => format!("`{}`", name(expected)?),
        };
        Some(format!("Expected {expected} but found `{found}`"))
    };
    named().unwrap_or_else(|| crate::redact::parser_message(message))
}

/// Walks the program once and hands each node to the rules of its kind.
struct Walker<'w, 's> {
    cx: &'w RuleCx<'s>,
    rules: &'w Rules<'w>,
    findings: Vec<Finding>,
}

impl<'a> Visit<'a> for Walker<'_, '_> {
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        for rule in self.rules.calls {
            rule(it, self.cx, &mut self.findings);
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
        for rule in self.rules.news {
            rule(it, self.cx, &mut self.findings);
        }
        walk::walk_new_expression(self, it);
    }

    fn visit_string_literal(&mut self, it: &StringLiteral<'a>) {
        for rule in self.rules.strings {
            rule(it, self.cx, &mut self.findings);
        }
        walk::walk_string_literal(self, it);
    }

    fn visit_template_literal(&mut self, it: &TemplateLiteral<'a>) {
        for rule in self.rules.templates {
            rule(it, self.cx, &mut self.findings);
        }
        walk::walk_template_literal(self, it);
    }
}

#[cfg(test)]
pub(crate) fn run_rules(
    path: &Path,
    src: &str,
    signal: &Signal,
    enabled: &dyn Fn(&str) -> bool,
    rules: &Rules<'_>,
) -> Vec<Finding> {
    scan_with(path, src, signal, enabled, rules, None).findings
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Position, Severity, Source};

    fn fixture(rel: &str) -> (std::path::PathBuf, String) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/signal")
            .join(rel);
        let src = std::fs::read_to_string(&path).unwrap();
        (path, src)
    }

    fn all(_: &str) -> bool {
        true
    }

    const VIEM: Signal = Signal {
        viem: true,
        ethers: false,
        hardhat: false,
        fusorkit: false,
        neighbours: Vec::new(),
    };

    #[test]
    fn a_file_that_parses_gives_no_parse_error() {
        let (path, src) = fixture("parse/clean.ts");
        let parse_only = |id: &str| id == "parse-error";
        assert!(scan_script(&path, &src, &VIEM, &parse_only).is_empty());
    }

    #[test]
    fn a_syntax_error_gives_one_parse_error_at_the_first_error() {
        let src = "const a = 1;\nconst b = ;\nconst c = ;\n";
        let out = scan_script(Path::new("a.ts"), src, &VIEM, &all);
        assert_eq!(out.len(), 1, "{out:?}");
        let f = &out[0];
        assert_eq!(f.rule, "parse-error");
        assert_eq!(f.severity, Severity::Warning);
        assert_eq!(f.source, Source::Assumption);
        assert_eq!(f.path, Path::new("a.ts"));
        assert_eq!(
            f.start,
            Position {
                line: 2,
                column: 11
            }
        );
        assert!(!f.message.is_empty() && !f.instead.is_empty());
    }

    #[test]
    fn a_panicking_parse_gives_one_parse_error() {
        let src = "let x = {\n";
        let alloc = oxc_allocator::Allocator::default();
        let ret = oxc_parser::Parser::new(&alloc, src, oxc_span::SourceType::ts()).parse();
        assert!(ret.panicked, "the source must make the parser give up");
        let out = scan_script(Path::new("a.ts"), src, &VIEM, &all);
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!(out[0].rule, "parse-error");
    }

    #[test]
    fn a_recovered_error_still_gives_one_parse_error() {
        // Errors the parser recovers from are reported too, once, at the first.
        let src = "const x;\nconst y;\nfoo();\n";
        let alloc = oxc_allocator::Allocator::default();
        let ret = oxc_parser::Parser::new(&alloc, src, oxc_span::SourceType::ts()).parse();
        assert!(!ret.panicked && ret.errors.len() == 2, "{:?}", ret.errors);
        let out = scan_script(Path::new("a.ts"), src, &VIEM, &all);
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!(out[0].rule, "parse-error");
        assert_eq!(out[0].start, Position { line: 1, column: 7 });
    }

    #[test]
    fn an_expected_token_is_named_from_the_parser_s_own_token_names() {
        for (src, want) in [
            ("let a = (1;\n", "(Expected `,` or `)` but found `;`)"),
            (
                "const o = { a: 1 ;\n",
                "(Expected `,` or `}` but found `;`)",
            ),
        ] {
            let out = scan_script(Path::new("a.ts"), src, &VIEM, &all);
            assert!(out[0].message.contains(want), "{}", out[0].message);
        }
    }

    #[test]
    fn a_token_outside_the_token_names_is_not_shown() {
        for message in [
            "Expected `}` but found `AbCdEfGh`",
            "Expected `}`AbCdEfGh` but found `;`",
            "Expected `}` or `x` but found `;`",
            "Expected `}` but found `;` here",
        ] {
            let what = parser_detail(message);
            assert!(!what.contains("AbCd"), "{what}");
            assert!(what.starts_with("Expected …"), "{what}");
        }
        assert_eq!(
            parser_detail("Expected `)` but found `EOF`"),
            "Expected `)` but found `EOF`"
        );
    }

    #[test]
    fn position_after_non_ascii_text_counts_characters() {
        let (path, src) = fixture("parse/non-ascii.ts");
        let out = scan_script(&path, &src, &VIEM, &all);
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!(
            out[0].start,
            Position {
                line: 2,
                column: 40
            }
        );
    }

    #[test]
    fn a_disabled_parse_error_gives_nothing() {
        let out = scan_script(Path::new("a.ts"), "let x = {\n", &VIEM, &|id| {
            id != "parse-error"
        });
        assert!(out.is_empty());
    }

    #[test]
    fn unknown_extension_is_parsed_as_typescript_with_jsx() {
        let src = "const a: number = 1;\nconst e = <div>{a}</div>;\n";
        assert!(scan_script(Path::new("a.vue"), src, &VIEM, &all).is_empty());
        assert!(scan_script(Path::new("noext"), src, &VIEM, &all).is_empty());
    }

    #[test]
    fn the_parse_error_is_at_the_earliest_error_in_the_file() {
        let src = "const x;\nlet s = \"\\u{zzzz}\";\n";
        let out = scan_script(Path::new("a.ts"), src, &VIEM, &all);
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!(out[0].start, Position { line: 1, column: 7 });
    }

    #[test]
    fn javascript_files_are_parsed_with_jsx() {
        let src = "const A = () => <div/>;\n";
        for name in ["a.js", "a.mjs", "a.cjs", "a.jsx"] {
            let out = scan_script(Path::new(name), src, &VIEM, &all);
            assert!(out.is_empty(), "{name}: {out:?}");
        }
        // TypeScript keeps JSX off, so `<T>` stays a type assertion.
        let ts = "const n = <number>(1 as unknown);\n";
        assert!(scan_script(Path::new("a.ts"), ts, &VIEM, &all).is_empty());
    }

    #[test]
    fn comment_starts_are_given() {
        let src = "// one\nconst a = 1; /* two */\n";
        let scan = analyse_script(Path::new("a.ts"), src, &VIEM, &all);
        assert_eq!(scan.comment_starts, vec![0, src.find("/*").unwrap() as u32]);
    }

    #[test]
    fn comment_starts_feed_disable_comments() {
        let src = "// fusorlint-disable-next-line ts/multicall\nconst a = 1;\n";
        let scan = analyse_script(Path::new("a.ts"), src, &VIEM, &all);
        let off = crate::suppress::disabled_lines(src, &scan.comment_starts);
        assert_eq!(off.get(&2), Some(&vec!["ts/multicall".to_string()]));
    }

    /// A rule for the test: one finding per call, named after the callee,
    /// with the origin of a member call's object.
    fn name_every_call(
        call: &oxc_ast::ast::CallExpression<'_>,
        cx: &RuleCx<'_>,
        out: &mut Vec<Finding>,
    ) {
        use oxc_ast::ast::Expression;
        assert!(cx.signal.viem);
        let name = match &call.callee {
            Expression::StaticMemberExpression(m) => match &m.object {
                Expression::Identifier(i) => {
                    format!("{}:{:?}", m.property.name, cx.scope.origin_of(&i.name))
                }
                _ => m.property.name.to_string(),
            },
            Expression::Identifier(i) => i.name.to_string(),
            _ => String::new(),
        };
        out.extend(cx.finding("parse-error", call.span, name, String::new()));
    }

    #[test]
    fn call_rules_see_every_call_once_with_scope_and_signal() {
        let src = "const c = createPublicClient({ transport: http(u) });\n\
                   c.getLogs();\nfoo(bar());\n";
        let out = run_rules(
            Path::new("a.ts"),
            src,
            &VIEM,
            &all,
            &Rules {
                calls: &[name_every_call],
                ..Rules::NONE
            },
        );
        let mut seen: Vec<String> = out.into_iter().map(|f| f.message).collect();
        seen.sort();
        assert_eq!(
            seen,
            vec!["bar", "createPublicClient", "foo", "getLogs:Http", "http"]
        );
    }

    #[test]
    fn call_rule_findings_respect_enabled_and_take_meta_from_the_table() {
        let src = "foo();\n";
        let none = run_rules(
            Path::new("a.ts"),
            src,
            &VIEM,
            &|_| false,
            &Rules {
                calls: &[name_every_call],
                ..Rules::NONE
            },
        );
        assert!(none.is_empty());
        let one = run_rules(
            Path::new("a.ts"),
            src,
            &VIEM,
            &all,
            &Rules {
                calls: &[name_every_call],
                ..Rules::NONE
            },
        );
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].severity, Severity::Warning);
        assert_eq!(one[0].start, Position { line: 1, column: 1 });
        assert_eq!(one[0].end, Position { line: 1, column: 6 });
    }

    fn name_every_new(
        n: &oxc_ast::ast::NewExpression<'_>,
        cx: &RuleCx<'_>,
        out: &mut Vec<Finding>,
    ) {
        let name = match &n.callee {
            oxc_ast::ast::Expression::Identifier(i) => format!("new {}", i.name),
            _ => "new ?".to_string(),
        };
        out.extend(cx.finding("parse-error", n.span, name, String::new()));
    }

    fn name_every_string(
        s: &oxc_ast::ast::StringLiteral<'_>,
        cx: &RuleCx<'_>,
        out: &mut Vec<Finding>,
    ) {
        out.extend(cx.finding(
            "parse-error",
            s.span,
            format!("str {}", s.value),
            String::new(),
        ));
    }

    fn name_every_template(
        t: &oxc_ast::ast::TemplateLiteral<'_>,
        cx: &RuleCx<'_>,
        out: &mut Vec<Finding>,
    ) {
        let raw: Vec<&str> = t.quasis.iter().map(|q| q.value.raw.as_str()).collect();
        out.extend(cx.finding(
            "parse-error",
            t.span,
            format!("tpl {}", raw.join("${}")),
            String::new(),
        ));
    }

    /// Pairs of rules that may report the same range, each for a reason of
    /// its own: an endpoint variable whose public prefix also ships a key to
    /// the browser.
    const SAME_RANGE: [(&str, &str); 1] = [("ts/plain-http-transport", "ts/public-env-key")];

    /// A fixture of `ts-together` scanned with every rule on and its own
    /// signal.
    fn together(file: &str) -> (String, Vec<Finding>) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/ts-together")
            .join(file);
        let src = std::fs::read_to_string(&path).unwrap();
        let signal = file_signal(&path, &src, &|p| std::fs::read_to_string(p).ok());
        let out = scan_script(&path, &src, &signal, &all);
        (src, out)
    }

    /// The rules named after `// expect:` on each line, sorted.
    fn expected(src: &str) -> Vec<(u32, String)> {
        let mut want = Vec::new();
        for (n, line) in src.lines().enumerate() {
            if let Some((_, rules)) = line.split_once("// expect:") {
                for rule in rules.split_whitespace() {
                    want.push((n as u32 + 1, rule.to_string()));
                }
            }
        }
        want.sort();
        want
    }

    const TOGETHER: [&str; 3] = ["viem.ts", "ethers.ts", "hardhat.ts"];

    #[test]
    fn the_rules_together_give_the_marked_findings() {
        for file in TOGETHER {
            let (src, out) = together(file);
            let mut got: Vec<(u32, String)> = out
                .iter()
                .map(|f| (f.start.line, f.rule.to_string()))
                .collect();
            got.sort();
            assert_eq!(got, expected(&src), "{file}: {out:#?}");
        }
    }

    #[test]
    fn no_two_findings_share_a_range_unless_the_pair_is_named() {
        for file in TOGETHER {
            let (_, out) = together(file);
            for (i, a) in out.iter().enumerate() {
                for b in &out[i + 1..] {
                    if (a.start, a.end) != (b.start, b.end) {
                        continue;
                    }
                    let named = SAME_RANGE
                        .iter()
                        .any(|&(x, y)| (a.rule, b.rule) == (x, y) || (a.rule, b.rule) == (y, x));
                    assert!(named, "{file}: {a:#?} and {b:#?}");
                }
            }
        }
    }

    /// Line and rule of each finding of `src`, a file `a.ts` with its own
    /// signal and every rule on.
    fn lines_and_rules(src: &str) -> Vec<(u32, &'static str)> {
        let path = Path::new("a.ts");
        let signal = file_signal(path, src, &|_| None);
        let mut out: Vec<(u32, &'static str)> = scan_script(path, src, &signal, &all)
            .into_iter()
            .map(|f| (f.start.line, f.rule))
            .collect();
        out.sort_unstable();
        out
    }

    #[test]
    fn transports_imported_from_wagmi_count_as_viem_s() {
        let body = "export const config = createConfig({\n\
                      transports: { 1: http(process.env.FUSION_RPC_URL) },\n\
                      batch: { multicall: true },\n\
                    });\n\
                    export const live = webSocket(process.env.WSS_URL);\n\
                    export const shown = http(`https://gw.example/rpc/${process.env.NEXT_PUBLIC_FUSION_API_KEY}`);\n";
        for module in ["viem", "wagmi", "@wagmi/core"] {
            let src =
                format!("import {{ http, webSocket, createConfig }} from \"{module}\";\n{body}");
            assert_eq!(
                lines_and_rules(&src),
                [
                    (3, "ts/plain-http-transport"),
                    (4, "ts/multicall"),
                    (6, "ts/websocket"),
                    (7, "ts/public-env-key"),
                ],
                "{module}"
            );
        }
        // Other names of wagmi, and wagmi as a namespace, do not count.
        for head in [
            "import * as http from \"wagmi\";\n",
            "import { useConfig as http } from \"wagmi\";\n",
            "import { http as webSocket } from \"wagmi-extra\";\n",
        ] {
            let src = format!(
                "{head}export const t = http(process.env.FUSION_RPC_URL);\n\
                 export const w = webSocket(process.env.WSS_URL);\n"
            );
            assert!(lines_and_rules(&src).is_empty(), "{src}");
        }
    }

    fn once_per_file(p: &oxc_ast::ast::Program<'_>, cx: &RuleCx<'_>, out: &mut Vec<Finding>) {
        out.extend(cx.finding("parse-error", p.span, "file".to_string(), String::new()));
    }

    #[test]
    fn new_string_template_and_file_hooks_run() {
        let src = "const p = new JsonRpcProvider(\"http://x\");\nconst t = `a${p}b`;\n";
        let rules = Rules {
            news: &[name_every_new],
            strings: &[name_every_string],
            templates: &[name_every_template],
            files: &[once_per_file],
            ..Rules::NONE
        };
        let out = run_rules(Path::new("a.ts"), src, &VIEM, &all, &rules);
        let seen: Vec<String> = out.into_iter().map(|f| f.message).collect();
        assert_eq!(
            seen,
            vec!["new JsonRpcProvider", "str http://x", "tpl a${}b", "file"]
        );
    }
}
