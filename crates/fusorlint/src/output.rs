//! The three output formats: text, JSON and SARIF 2.1.0.
//!
//! Every path is printed through `Finding::display_path` (or the JSON form of a
//! finding, which uses it), never as the raw path: a key in a folder or file
//! name keeps its ID and loses its secret. Messages and advice were redacted
//! when the finding was made.

use anstyle::{AnsiColor, Style};
use fusorlint_core::{is_hidden, rules, Finding, RuleMeta, Severity, Source};
use serde_sarif::sarif;
use std::collections::BTreeMap;
use std::io::{self, Write};

/// `text` safe to write to a terminal or a log: every control character
/// (C0, tab and newline included, DEL, C1), every format character
/// (bidirectional controls, zero-width characters, the soft hyphen, tag
/// characters) and the line and paragraph separators become their
/// `\u{..}` escape, so that a file name can neither move the cursor,
/// recolour the screen, reorder or hide what is shown nor start a line of
/// its own. Used for every string from outside the tool that the text
/// output or standard error shows.
pub fn printable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if is_hidden(c) {
            out.push_str(&format!("\\u{{{:x}}}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// A rule's source, short: `docs: <page>` or `assumption`.
pub fn source_label(source: Source) -> String {
    match source {
        Source::Docs(page) => format!("docs: {page}"),
        Source::Assumption => "assumption".to_string(),
    }
}

/// A rule's source, in a sentence's words.
fn source_words(source: Source) -> String {
    match source {
        Source::Docs(page) => format!("Quant's documentation, page \"{page}\""),
        Source::Assumption => "an assumption of this tool".to_string(),
    }
}

fn severity_word(s: Severity) -> &'static str {
    match s {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
    }
}

/// One line for each rule, in the order of the table. A rule with a lower
/// severity on a receiver the tool cannot place says so at the end.
pub fn rules_list(out: &mut dyn Write) -> io::Result<()> {
    for r in rules() {
        let off = if r.default_on {
            ""
        } else {
            " (off by default)"
        };
        let unplaced = r
            .unplaced
            .map(|s| format!(" ({} when the receiver cannot be placed)", severity_word(s)))
            .unwrap_or_default();
        writeln!(
            out,
            "{:<24} {:<8} {:<26} {}{off}{unplaced}",
            r.id,
            severity_word(r.default),
            source_label(r.source),
            r.summary
        )?;
    }
    Ok(())
}

/// The long text of one rule.
pub fn explain(out: &mut dyn Write, r: &RuleMeta) -> io::Result<()> {
    let on = if r.default_on {
        "on by default"
    } else {
        "off by default"
    };
    writeln!(out, "{}", r.id)?;
    writeln!(out, "severity: {} ({on})", r.severity_text())?;
    writeln!(out, "source: {}", source_label(r.source))?;
    writeln!(out)?;
    writeln!(out, "{}", r.summary)?;
    writeln!(out)?;
    writeln!(out, "{}", r.explain)
}

/// Grouped by file, one block for each finding, then a line of counts that
/// ends with the number of files scanned. `out` strips the styles when
/// colour is not wanted.
pub fn text(out: &mut dyn Write, findings: &[Finding], files: usize) -> io::Result<()> {
    let bold = Style::new().bold();
    let dim = Style::new().dimmed();
    for f in findings {
        let colour = match f.severity {
            Severity::Error => AnsiColor::Red,
            Severity::Warning => AnsiColor::Yellow,
            Severity::Info => AnsiColor::Cyan,
        };
        let level = Style::new().bold().fg_color(Some(colour.into()));
        writeln!(
            out,
            "{bold}{}:{}:{}{bold:#} {level}{}{level:#} {}",
            printable(&f.display_path()),
            f.start.line,
            f.start.column,
            severity_word(f.severity),
            f.rule
        )?;
        writeln!(out, "  {}", printable(&f.message))?;
        writeln!(out, "  instead: {}", printable(&f.instead))?;
        writeln!(out, "  {dim}source: {}{dim:#}", source_words(f.source))?;
        writeln!(out)?;
    }
    writeln!(out, "{}", summary(findings, files))
}

/// `2 errors, 1 warning, 3 info in 12 files`, or `no findings in 12
/// files`.
fn summary(findings: &[Finding], files: usize) -> String {
    let plural = |n: usize, word: &str| {
        if n == 1 {
            format!("{n} {word}")
        } else {
            format!("{n} {word}s")
        }
    };
    let scanned = plural(files, "file");
    if findings.is_empty() {
        return format!("no findings in {scanned}");
    }
    let count = |s: Severity| findings.iter().filter(|f| f.severity == s).count();
    format!(
        "{}, {}, {} info in {scanned}",
        plural(count(Severity::Error), "error"),
        plural(count(Severity::Warning), "warning"),
        count(Severity::Info)
    )
}

/// An array of findings, in the fields of `Finding`'s `Serialize`.
pub fn json(out: &mut dyn Write, findings: &[Finding]) -> io::Result<()> {
    serde_json::to_writer_pretty(&mut *out, findings)?;
    writeln!(out)
}

fn sarif_level(s: Severity) -> sarif::ResultLevel {
    match s {
        Severity::Error => sarif::ResultLevel::Error,
        Severity::Warning => sarif::ResultLevel::Warning,
        Severity::Info => sarif::ResultLevel::Note,
    }
}

/// A path as a SARIF URI: the path as shown (redacted, with `/`), with every
/// byte outside the unreserved characters and `/` percent-encoded; an
/// absolute path becomes a `file:` URI.
fn uri_of(shown: &str) -> String {
    let mut out = String::new();
    if shown.starts_with('/') {
        out.push_str("file://");
    } else if cfg!(windows)
        && shown
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
        && shown.as_bytes().get(1) == Some(&b':')
    {
        // A drive letter, on Windows only: elsewhere `C:` is a folder name.
        out.push_str("file:///");
    }
    for b in shown.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(b as char)
            }
            b':' if out.starts_with("file:///") && out.len() == 9 => out.push(':'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The SARIF result of one finding. Its `ruleIndex` is the place of its
/// rule in `table`, and is left out when the rule is not there.
fn result_of(f: &Finding, table: &[RuleMeta]) -> sarif::Result {
    let region = sarif::Region::builder()
        .start_line(i64::from(f.start.line))
        .start_column(i64::from(f.start.column))
        .end_line(i64::from(f.end.line))
        .end_column(i64::from(f.end.column))
        .build();
    let location = sarif::Location::builder()
        .physical_location(
            sarif::PhysicalLocation::builder()
                .artifact_location(
                    sarif::ArtifactLocation::builder()
                        .uri(uri_of(&f.display_path()))
                        .build(),
                )
                .region(region)
                .build(),
        )
        .build();
    let mut result = sarif::Result::builder()
        .rule_id(f.rule)
        .level(sarif_level(f.severity))
        .message(
            sarif::Message::builder()
                .text(format!("{} Instead: {}", f.message, f.instead))
                .build(),
        )
        .locations(vec![location])
        .build();
    result.rule_index = table.iter().position(|r| r.id == f.rule).map(|i| i as i64);
    result
}

/// One SARIF 2.1.0 log with one run: the rule table as the driver's rules,
/// one result for each finding. Columns count characters
/// (`unicodeCodePoints`), as the findings do.
pub fn sarif(out: &mut dyn Write, findings: &[Finding]) -> io::Result<()> {
    let table = rules();
    let descriptors: Vec<sarif::ReportingDescriptor> = table
        .iter()
        .map(|r| -> io::Result<sarif::ReportingDescriptor> {
            let level = serde_json::to_value(sarif_level(r.default))?;
            let mut properties = BTreeMap::new();
            properties.insert(
                "source".to_string(),
                serde_json::Value::String(source_label(r.source)),
            );
            Ok(sarif::ReportingDescriptor::builder()
                .id(r.id)
                .short_description(
                    sarif::MultiformatMessageString::builder()
                        .text(r.summary)
                        .build(),
                )
                .full_description(
                    sarif::MultiformatMessageString::builder()
                        .text(r.explain)
                        .build(),
                )
                .help(
                    sarif::MultiformatMessageString::builder()
                        .text(r.explain)
                        .build(),
                )
                .default_configuration(
                    sarif::ReportingConfiguration::builder()
                        .enabled(r.default_on)
                        .level(level)
                        .build(),
                )
                .properties(
                    sarif::PropertyBag::builder()
                        .additional_properties(properties)
                        .build(),
                )
                .build())
        })
        .collect::<io::Result<_>>()?;
    let results: Vec<sarif::Result> = findings.iter().map(|f| result_of(f, table)).collect();
    let driver = sarif::ToolComponent::builder()
        .name("fusorlint")
        .version(env!("CARGO_PKG_VERSION"))
        .semantic_version(env!("CARGO_PKG_VERSION"))
        .information_uri(env!("CARGO_PKG_REPOSITORY"))
        .rules(descriptors)
        .build();
    let run = sarif::Run::builder()
        .tool(sarif::Tool::builder().driver(driver).build())
        .results(results)
        .column_kind(serde_json::json!("unicodeCodePoints"))
        .build();
    let log = sarif::Sarif::builder()
        .schema(sarif::SCHEMA_URL)
        .version(serde_json::json!("2.1.0"))
        .runs(vec![run])
        .build();
    serde_json::to_writer_pretty(&mut *out, &log)?;
    writeln!(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris_are_percent_encoded_and_absolute_paths_are_file_uris() {
        assert_eq!(uri_of("src/a.ts"), "src/a.ts");
        assert_eq!(uri_of("my src/a b.ts"), "my%20src/a%20b.ts");
        assert_eq!(
            uri_of("fk_canary0000000000.…/a.ts"),
            "fk_canary0000000000.%E2%80%A6/a.ts"
        );
        assert_eq!(uri_of("/tmp/a.ts"), "file:///tmp/a.ts");
        assert_eq!(uri_of("a#b?.ts"), "a%23b%3F.ts");
        // A drive letter on Windows only; elsewhere `C:` is a folder name.
        if cfg!(windows) {
            assert_eq!(uri_of("C:/p/a.ts"), "file:///C:/p/a.ts");
        } else {
            assert_eq!(uri_of("C:/p/a.ts"), "C%3A/p/a.ts");
            assert_eq!(uri_of("a:b.ts"), "a%3Ab.ts");
        }
    }

    #[test]
    fn a_result_whose_rule_is_not_in_the_table_has_no_rule_index() {
        let at = fusorlint_core::Position { line: 1, column: 1 };
        let f = Finding::new(
            "ts/multicall",
            std::path::Path::new("a.ts"),
            at,
            at,
            "m",
            "i",
        );
        let table = rules();
        let index = table.iter().position(|r| r.id == "ts/multicall");
        assert_eq!(result_of(&f, table).rule_index, index.map(|i| i as i64));
        let others: Vec<RuleMeta> = table
            .iter()
            .filter(|r| r.id != "ts/multicall")
            .copied()
            .collect();
        let result = result_of(&f, &others);
        assert_eq!(result.rule_index, None);
        assert_eq!(result.rule_id.as_deref(), Some("ts/multicall"));
        let json = serde_json::to_string(&result).unwrap();
        assert!(!json.contains("ruleIndex"), "{json}");
    }

    #[test]
    fn control_and_formatting_characters_are_escaped() {
        assert_eq!(printable("plain ünïcödé 🚀"), "plain ünïcödé 🚀");
        assert_eq!(printable("a\u{1b}[31mb"), "a\\u{1b}[31mb");
        assert_eq!(printable("a\nb\rc\td"), "a\\u{a}b\\u{d}c\\u{9}d");
        assert_eq!(
            printable("\u{0}\u{7f}\u{85}\u{9f}"),
            "\\u{0}\\u{7f}\\u{85}\\u{9f}"
        );
        for c in [
            '\u{200e}', '\u{200f}', '\u{202a}', '\u{202e}', '\u{2066}', '\u{2069}', '\u{feff}',
        ] {
            assert_eq!(printable(&c.to_string()), format!("\\u{{{:x}}}", c as u32));
        }
        // Every format character (Cf) and the line and paragraph
        // separators (Zl, Zp) too.
        for c in [
            '\u{ad}',
            '\u{600}',
            '\u{61c}',
            '\u{890}',
            '\u{180e}',
            '\u{200b}',
            '\u{200c}',
            '\u{200d}',
            '\u{2028}',
            '\u{2029}',
            '\u{2060}',
            '\u{2064}',
            '\u{206f}',
            '\u{fff9}',
            '\u{110bd}',
            '\u{1343f}',
            '\u{1d173}',
            '\u{e0000}',
            '\u{e0001}',
            '\u{e0041}',
            '\u{e007f}',
        ] {
            assert_eq!(
                printable(&c.to_string()),
                format!("\\u{{{:x}}}", c as u32),
                "{:x}",
                c as u32
            );
        }
        assert_eq!(printable("\u{a0}\u{200b}"), "\u{a0}\\u{200b}");
        // Spaces, letters and symbols stay.
        for kept in [
            "\u{a0}",
            "\u{3000}",
            "\u{2027}",
            "\u{202f}",
            "\u{2065}",
            "\u{fffc}",
            "é",
            "ë",
            "🚀",
            "\u{e0080}",
        ] {
            assert_eq!(printable(kept), kept);
        }
    }

    #[test]
    fn the_summary_counts_by_severity_and_the_files_scanned() {
        assert_eq!(summary(&[], 1), "no findings in 1 file");
        assert_eq!(summary(&[], 12), "no findings in 12 files");
        let at = fusorlint_core::Position { line: 1, column: 1 };
        let f = |rule| Finding::new(rule, std::path::Path::new("a.ts"), at, at, "m", "i");
        let found = [f("ts/key-in-url"), f("ts/multicall"), f("ts/multicall")];
        assert_eq!(summary(&found, 1), "1 error, 2 warnings, 0 info in 1 file");
    }
}
