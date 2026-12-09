//! Parse a Solidity file and run the Solidity rules.

mod address;
mod events;

use crate::{Finding, LineIndex};
use solang_parser::pt::Loc;
use std::path::Path;

/// A finding of the rule `id` between two byte offsets, with the rule's
/// default severity and source from the rule table.
fn finding(
    id: &'static str,
    path: &Path,
    lines: &LineIndex,
    (start, end): (usize, usize),
    message: String,
    instead: &str,
) -> Finding {
    Finding::new(
        id,
        path,
        lines.position(start as u32),
        lines.position(end as u32),
        &message,
        instead,
    )
}

/// Byte range of a location in the file, or the start of the file for a
/// location that names none.
fn range(loc: &Loc) -> (usize, usize) {
    match loc {
        Loc::File(_, start, end) => (*start, *end),
        _ => (0, 0),
    }
}

/// What a scan of one Solidity file gives: the findings, and the byte
/// offsets at which its comments start, for the disable comments.
#[derive(Debug, Default)]
pub struct SolScan {
    pub findings: Vec<Finding>,
    pub comment_starts: Vec<u32>,
}

/// The findings of the Solidity rules that `enabled` allows.
///
/// The parser runs in the calling thread and process, on whatever it is
/// given. Code can nest deeply enough to overflow the thread's stack, which
/// aborts the process; a parser can take very long on some inputs, and one
/// that panics is not caught here. A caller that reads files it does not
/// trust should not call this: it should scan each file through a
/// [`crate::Scanner`] in a child process that it can lose and kill, as the
/// `fusorlint` command does.
pub fn scan_solidity(path: &Path, src: &str, enabled: &dyn Fn(&str) -> bool) -> Vec<Finding> {
    scan_solidity_with_comments(path, src, enabled).findings
}

/// As [`scan_solidity`], and the byte offsets at which comments start.
pub fn scan_solidity_with_comments(
    path: &Path,
    src: &str,
    enabled: &dyn Fn(&str) -> bool,
) -> SolScan {
    let lines = LineIndex::new(src);
    let mut findings = Vec::new();
    // A parser that panics on some input must not stop the run.
    let parsed = std::panic::catch_unwind(|| (lex(src), solang_parser::parse(src, 0)));
    let (tokens, parsed) = match parsed {
        Ok((tokens, parsed)) => (tokens, Ok(parsed)),
        Err(_) => (Tokens::default(), Err(())),
    };
    match parsed {
        Ok(Ok((unit, _))) => {
            if enabled(WELL_KNOWN) {
                address::well_known_addresses(path, src, &lines, &tokens, &mut findings);
            }
            if enabled(EVENT) {
                events::events_without_view(path, src, &lines, &unit, &mut findings);
            }
            findings.sort_by_key(|f| (f.start, f.rule));
        }
        Ok(Err(diagnostics)) => {
            if enabled(PARSE_ERROR) {
                let first = diagnostics.iter().min_by_key(|d| range(&d.loc).0);
                let (at, message) = match first {
                    Some(d) => (range(&d.loc), detail(&d.message)),
                    None => ((0, 0), String::from("unknown syntax error")),
                };
                findings.push(parse_error(path, &lines, at, &message));
            }
        }
        Err(_) => {
            if enabled(PARSE_ERROR) {
                let message = "the parser stopped on this file";
                findings.push(parse_error(path, &lines, (0, 0), message));
            }
        }
    }
    SolScan {
        findings,
        comment_starts: tokens.comment_starts,
    }
}

const PARSE_ERROR: &str = "parse-error";

/// The kinds of solang's messages, each by the fixed words its message
/// starts with, and what the tool says for it. The parser's own message
/// quotes the file's text, which may hold a key in a spelling that `redact`
/// cannot see; these sentences hold none of it.
const KINDS: [(&str, &str); 10] = [
    ("unrecognised token", "unrecognised token"),
    ("unexpected end of file", "unexpected end of file"),
    ("invalid token", "invalid token"),
    ("extra token", "extra token"),
    (
        "end of file found in comment",
        "end of file found in a comment",
    ),
    (
        "end of file found in string",
        "end of file found in a string",
    ),
    (
        "end of file found in hex",
        "end of file found in a hex string",
    ),
    ("missing number", "missing number"),
    ("missing exponent", "missing exponent"),
    ("invalid character", "invalid character in a hex string"),
];

/// What went wrong, in the tool's own words when the kind is known;
/// otherwise the parser's message without the file's text and without its
/// list of expected tokens, which runs to forty items (", expected ..."
/// inside the file, ", expecting ..." at its end).
fn detail(message: &str) -> String {
    if let Some((_, said)) = KINDS.iter().find(|(kind, _)| message.starts_with(kind)) {
        return (*said).to_string();
    }
    if message.ends_with(" found where 'from' expected") {
        return "the word from expected".to_string();
    }
    let safe = crate::redact::parser_message(message);
    let end = [", expected ", ", expecting "]
        .iter()
        .filter_map(|cut| safe.find(cut))
        .min()
        .unwrap_or(safe.len());
    safe[..end].to_string()
}

const WELL_KNOWN: &str = "sol/well-known-address";
const EVENT: &str = "sol/event-without-view";

fn parse_error(path: &Path, lines: &LineIndex, at: (usize, usize), detail: &str) -> Finding {
    finding(
        PARSE_ERROR,
        path,
        lines,
        at,
        format!(
            "The Solidity file could not be parsed ({detail}): the syntax may be wrong, or \
             newer than this tool's parser knows; no other rule ran on it."
        ),
        "If the file does not compile, fix the syntax. If it compiles, exclude it in \
         fusorlint.toml; a disable comment does not silence this rule.",
    )
}

/// What the lexer gives: the byte ranges of the hex number literals, and
/// where comments start. Strings and comments hold no tokens.
#[derive(Default)]
struct Tokens {
    hex_numbers: Vec<(usize, usize)>,
    comment_starts: Vec<u32>,
}

fn lex(src: &str) -> Tokens {
    use solang_parser::lexer::{Lexer, Token};
    use solang_parser::pt::Comment;

    let mut comments = Vec::new();
    let mut errors = Vec::new();
    let hex_numbers = Lexer::new(src, 0, &mut comments, &mut errors)
        .filter_map(|(start, token, end)| match token {
            Token::HexNumber(_) => Some((start, end)),
            _ => None,
        })
        .collect();
    let comment_starts = comments
        .iter()
        .map(|c| match c {
            Comment::Line(loc, _)
            | Comment::Block(loc, _)
            | Comment::DocLine(loc, _)
            | Comment::DocBlock(loc, _) => range(loc).0 as u32,
        })
        .collect();
    Tokens {
        hex_numbers,
        comment_starts,
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::scan_solidity;
    use crate::Finding;
    use std::path::{Path, PathBuf};

    pub fn fixture_dir(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name)
    }

    pub fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    pub fn all(_: &str) -> bool {
        true
    }

    pub fn scan_file(path: &Path) -> Vec<Finding> {
        scan_solidity(path, &read(path), &all)
    }

    pub fn rule_ids(findings: &[Finding]) -> Vec<&'static str> {
        findings.iter().map(|f| f.rule).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;
    use crate::{Position, Severity, Source};

    #[test]
    fn syntax_error_gives_one_parse_error_at_the_first_diagnostic() {
        let path = fixture_dir("sol-parse-error").join("Broken.sol");
        let found = scan_file(&path);
        assert_eq!(rule_ids(&found), ["parse-error"], "{found:#?}");
        let f = &found[0];
        assert_eq!(f.severity, Severity::Warning);
        assert_eq!(f.source, Source::Assumption);
        assert_eq!(f.path, path);
        // The line after the Albanian comment: `emit` on line 11, column 9.
        assert_eq!(
            f.start,
            Position {
                line: 11,
                column: 9
            }
        );
        assert!(
            f.message.contains("(unrecognised token)") && !f.message.contains("emit"),
            "{}",
            f.message
        );
        assert!(!f.message.contains("expected"), "{}", f.message);
        assert!(!f.instead.is_empty());
    }

    #[test]
    fn a_file_that_parses_gives_no_parse_error() {
        let path = fixture_dir("sol-parse-error").join("Fine.sol");
        assert!(scan_file(&path).is_empty());
    }

    #[test]
    fn comment_starts_are_where_comments_begin() {
        let src = "// a\ncontract C {\n    /* b */ uint x;\n    /// c\n}\n";
        let scan = scan_solidity_with_comments(Path::new("C.sol"), src, &all);
        let at: Vec<&str> = scan
            .comment_starts
            .iter()
            .map(|&s| &src[s as usize..s as usize + 2])
            .collect();
        assert_eq!(at, ["//", "/*", "//"]);
        assert_eq!(scan.comment_starts.len(), 3);
    }

    #[test]
    fn comment_starts_feed_the_disable_comments() {
        let src = "contract C {\n    // fusorlint-disable-next-line sol/well-known-address\n    \
                   address constant M = 0xcA11bde05977b3631167028862bE2a173976CA11;\n}\n";
        let scan = scan_solidity_with_comments(Path::new("C.sol"), src, &all);
        assert_eq!(scan.findings.len(), 1);
        let off = crate::suppress::disabled_lines(src, &scan.comment_starts);
        let line = scan.findings[0].start.line;
        assert_eq!(
            off.get(&line),
            Some(&vec!["sol/well-known-address".to_string()])
        );
    }

    #[test]
    fn a_broken_file_still_gives_its_comment_starts() {
        let src = "// fusorlint-disable-next-line parse-error\ncontract {\n";
        let scan = scan_solidity_with_comments(Path::new("C.sol"), src, &all);
        assert_eq!(rule_ids(&scan.findings), ["parse-error"]);
        assert_eq!(scan.comment_starts, [0]);
    }

    fn one_parse_error(src: &str) -> Finding {
        let found = scan_solidity(Path::new("C.sol"), src, &all);
        assert_eq!(rule_ids(&found), ["parse-error"], "{found:#?}");
        found.into_iter().next().unwrap()
    }

    /// Valid Solidity that this parser does not know yet. A newer parser may
    /// make this test fail: then drop the case, the file is simply clean.
    #[test]
    fn newer_syntax_is_reported_without_blaming_the_code() {
        for src in [
            "contract C {\n    uint transient lock;\n}\n",
            "contract L layout at 0x1234 {}\n",
        ] {
            let f = one_parse_error(src);
            assert!(f.message.contains("newer than"), "{}", f.message);
            assert!(f.message.contains("may be wrong"), "{}", f.message);
            assert!(f.instead.contains("fusorlint.toml"), "{}", f.instead);
            // A disable comment does not silence a parse-error.
            assert!(!f.instead.contains("disable-next-line"), "{}", f.instead);
            assert!(f.instead.contains("If it compiles"), "{}", f.instead);
        }
    }

    #[test]
    fn a_truncated_file_gives_a_short_message() {
        let f = one_parse_error("contract A {\n function f() external {\n");
        assert!(
            f.message.contains("unexpected end of file"),
            "{}",
            f.message
        );
        assert!(!f.message.contains("expecting"), "{}", f.message);
        assert!(!f.message.contains('"'), "{}", f.message);
        assert!(f.message.len() < 300, "{}", f.message);
    }

    #[test]
    fn parse_error_respects_the_switch() {
        let path = fixture_dir("sol-parse-error").join("Broken.sol");
        let found = scan_solidity(&path, &read(&path), &|id| id != "parse-error");
        assert!(found.is_empty(), "{found:#?}");
    }
}
