use crate::{redact, rules};
use serde::Serialize;
use std::path::{Path, PathBuf};

/// How serious a finding is. Ordered `Info < Warning < Error`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// A place in a file: 1-based line, 1-based column counted in characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct Position {
    pub line: u32,
    pub column: u32,
}

/// Where a rule's fact comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// The title of a page of Quant's documentation.
    Docs(&'static str),
    /// An assumption of this tool, not stated by the documentation.
    Assumption,
}

/// One finding. It can only be made by [`Finding::new`], which takes the
/// key's secret out of the texts, so no rule can show one.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub rule: &'static str,
    pub severity: Severity,
    /// The real path, to open the file. Show [`Finding::display_path`]
    /// instead.
    #[serde(serialize_with = "serialize_path")]
    pub path: PathBuf,
    pub start: Position,
    pub end: Position,
    pub message: String,
    pub instead: String,
    pub source: Source,
    /// Keeps the struct from being built outside this module.
    #[serde(skip)]
    sealed: Sealed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Sealed;

impl Finding {
    /// A finding of `rule`, with the severity and source of the rule table.
    /// The message and the advice pass through [`redact`]: a key in them
    /// keeps its ID and loses its secret.
    ///
    /// # Panics
    ///
    /// When `rule` is not in the rule table.
    pub fn new(
        rule: &str,
        path: &Path,
        start: Position,
        end: Position,
        message: &str,
        instead: &str,
    ) -> Finding {
        let meta = rules()
            .iter()
            .find(|m| m.id == rule)
            .unwrap_or_else(|| panic!("rule {rule} is not in the rule table"));
        Finding {
            rule: meta.id,
            severity: meta.default,
            path: path.to_path_buf(),
            start,
            end,
            message: redact(message),
            instead: redact(instead),
            source: meta.source,
            sealed: Sealed,
        }
    }

    /// The same finding at `ceiling` when that is lower than its severity:
    /// a finding may lower its rule's severity, never raise it. The
    /// severities of `[rules]` then apply on top, below that ceiling (see
    /// [`crate::RuleSwitches`]).
    #[must_use]
    pub fn at_most(mut self, ceiling: Severity) -> Finding {
        self.severity = self.severity.min(ceiling);
        self
    }

    /// The path, for a person to read: every key in a folder or file name
    /// keeps its ID and loses its secret. Anything shown to a person (text,
    /// JSON, SARIF, logs) uses this, never the `path` field, which stays the
    /// real path so that code can open the file. The `Serialize` of a
    /// finding writes this form too.
    pub fn display_path(&self) -> String {
        shown_path(&self.path)
    }
}

/// Written by hand so that the path is shown redacted, as everywhere else.
impl std::fmt::Debug for Finding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Finding")
            .field("rule", &self.rule)
            .field("severity", &self.severity)
            .field("path", &self.display_path())
            .field("start", &self.start)
            .field("end", &self.end)
            .field("message", &self.message)
            .field("instead", &self.instead)
            .field("source", &self.source)
            .finish()
    }
}

/// A path as a person would type it, safe to show: no leading `./`, `/`
/// between the parts on every platform, and every key in a folder or file
/// name with its ID only.
pub fn shown_path(path: &Path) -> String {
    use std::path::Component;
    let mut out = String::new();
    for part in path.components() {
        match part {
            Component::Prefix(p) => out.push_str(&p.as_os_str().to_string_lossy()),
            Component::RootDir => out.push('/'),
            Component::CurDir => continue,
            Component::ParentDir => {
                out.push_str("..");
                out.push('/');
            }
            Component::Normal(name) => {
                out.push_str(&name.to_string_lossy());
                out.push('/');
            }
        }
    }
    if out.len() > 1 && out.ends_with('/') {
        out.pop();
    }
    if out.is_empty() {
        out.push('.');
    }
    redact(&out)
}

fn serialize_path<S: serde::Serializer>(path: &Path, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&shown_path(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "AbCdEfGh12345678";

    /// Neither the secret nor any 8-character piece of it.
    pub(crate) fn no_piece_of_the_secret(text: &str) {
        for i in 0..=SECRET.len() - 8 {
            let piece = &SECRET[i..i + 8];
            assert!(!text.contains(piece), "`{piece}` in {text}");
        }
        // Written with an escape in the source: `\x41bCdEfGh12345678`.
        assert!(!text.contains("bCdEfGh1"), "{text}");
    }

    /// Every field, through `Debug` and through the JSON form.
    fn no_secret_in_any_field(found: &[Finding]) {
        assert!(!found.is_empty());
        for f in found {
            no_piece_of_the_secret(&format!("{f:?}"));
            no_piece_of_the_secret(&serde_json::to_string(f).unwrap());
        }
    }

    const KEYED_DIR: &str = "/tmp/fk_canary0000000000.AbCdEfGh12345678";

    fn scan_ts(name: &str, src: &str) -> Vec<Finding> {
        let path = Path::new(KEYED_DIR).join(name);
        crate::ts::scan_script(&path, src, &crate::ts::Signal::default(), &|_| true)
    }

    fn scan_sol(src: &str) -> Vec<Finding> {
        let path = Path::new(KEYED_DIR).join("C.sol");
        crate::sol::scan_solidity(&path, src, &|_| true)
    }

    #[test]
    fn debug_shows_the_redacted_path() {
        let f = finding_under_a_keyed_folder();
        let debug = format!("{f:?}");
        no_piece_of_the_secret(&debug);
        assert!(debug.contains("fk_canary0000000000.…/a.ts"), "{debug}");
    }

    #[test]
    fn a_key_split_by_an_escape_in_a_broken_typescript_file_is_not_quoted() {
        for src in [
            "const s = \"fk_canary0000000000.\\x41bCdEfGh12345678\n",
            "let a = 1 \"fk_canary0000000000.\\x41bCdEfGh12345678\";\n",
            "const a = <fk_canary0000000000.AbCdEfGh12345678></div>;\n",
        ] {
            let found = scan_ts("a.tsx", src);
            assert_eq!(found[0].rule, "parse-error", "{found:#?}");
            no_secret_in_any_field(&found);
        }
    }

    #[test]
    fn a_key_split_by_an_escape_in_a_broken_solidity_file_is_not_quoted() {
        for src in [
            "contract C {\n  string s = \"fk_canary0000000000.\\x41bCdEfGh12345678\n}\n",
            // The broken token is the string itself, escape included.
            "contract C { uint x = 5 \"fk_canary0000000000.\\x41bCdEfGh12345678\"; }\n",
        ] {
            let found = scan_sol(src);
            assert_eq!(found[0].rule, "parse-error", "{found:#?}");
            no_secret_in_any_field(&found);
        }
    }

    #[test]
    fn a_string_holding_an_apostrophe_and_an_escaped_key_is_not_quoted() {
        for token in [
            "\"'fk_canary0000000000.\\x41bCdEfGh12345678'\"",
            "\"'fk_canary0000000000.\\x41bCdEfGh12345678\"",
            "\"a'b fk_canary0000000000.\\x41bCdEfGh12345678\"",
            "unicode\"'fk_canary0000000000.\\x41bCdEfGh12345678'\"",
        ] {
            let found = scan_sol(&format!("contract C {{ uint x = 5 {token}; }}\n"));
            assert_eq!(found[0].rule, "parse-error", "{found:#?}");
            no_secret_in_any_field(&found);
        }
    }

    #[test]
    fn a_quoted_token_is_told_by_its_kind_and_place_only() {
        let found = scan_sol("contract C { uint x = 5 emit; }\n");
        let message = &found[0].message;
        assert!(message.contains("(unrecognised token)"), "{message}");
        assert!(!message.contains("emit"), "{message}");
        assert_eq!(
            found[0].start,
            Position {
                line: 1,
                column: 25
            }
        );
    }

    fn finding_under_a_keyed_folder() -> Finding {
        let at = Position { line: 1, column: 1 };
        Finding::new(
            "parse-error",
            Path::new("/tmp/fk_canary0000000000.AbCdEfGh12345678/a.ts"),
            at,
            at,
            "m",
            "i",
        )
    }

    #[test]
    fn the_path_shown_drops_a_leading_dot_and_uses_slashes() {
        assert_eq!(shown_path(Path::new("./src/a.ts")), "src/a.ts");
        assert_eq!(
            shown_path(Path::new("contracts/./Foo.sol")),
            "contracts/Foo.sol"
        );
        assert_eq!(shown_path(Path::new("../x/a.ts")), "../x/a.ts");
        assert_eq!(shown_path(Path::new("/tmp/a.ts")), "/tmp/a.ts");
        assert_eq!(shown_path(Path::new(".")), ".");
        #[cfg(windows)]
        {
            assert_eq!(shown_path(Path::new(r".\src\a.ts")), "src/a.ts");
            assert_eq!(shown_path(Path::new(r"C:\p\a.ts")), "C:/p/a.ts");
        }
        assert_eq!(
            shown_path(Path::new("./fk_canary0000000000.AbCdEfGh12345678/a.ts")),
            "fk_canary0000000000.…/a.ts"
        );
    }

    #[test]
    fn the_path_shown_hides_a_key_and_the_real_path_stays() {
        let f = finding_under_a_keyed_folder();
        assert_eq!(f.display_path(), "/tmp/fk_canary0000000000.…/a.ts");
        assert_eq!(
            f.path,
            Path::new("/tmp/fk_canary0000000000.AbCdEfGh12345678/a.ts")
        );
    }

    #[test]
    fn the_json_of_a_finding_hides_a_key_in_its_path() {
        let json = serde_json::to_string(&finding_under_a_keyed_folder()).unwrap();
        assert!(!json.contains(SECRET), "{json}");
        assert!(
            json.contains(r#""path":"/tmp/fk_canary0000000000.…/a.ts""#),
            "{json}"
        );
    }

    #[test]
    fn a_solidity_parse_error_does_not_show_a_key() {
        let src = "contract C { uint x = 5 \"fk_canary0000000000.AbCdEfGh12345678\"; }\n";
        let found = scan_sol(src);
        assert_eq!(found[0].rule, "parse-error");
        no_secret_in_any_field(&found);
    }

    #[test]
    fn a_typescript_parse_error_does_not_show_a_key() {
        let src = "const a = <fk_canary0000000000.AbCdEfGh12345678></div>;\n";
        let found = scan_ts("a.tsx", src);
        assert_eq!(found[0].rule, "parse-error");
        no_secret_in_any_field(&found);
    }

    #[test]
    fn a_finding_may_lower_its_severity_and_never_raise_it() {
        let at = Position { line: 1, column: 1 };
        let make = |rule| Finding::new(rule, Path::new("a.ts"), at, at, "m", "i");
        assert_eq!(
            make("ts/unlisted-action")
                .at_most(Severity::Warning)
                .severity,
            Severity::Warning
        );
        assert_eq!(
            make("ts/multicall").at_most(Severity::Error).severity,
            Severity::Warning
        );
        assert_eq!(
            make("cfg/fork").at_most(Severity::Warning).severity,
            Severity::Info
        );
    }

    #[test]
    fn severity_orders_info_warning_error() {
        assert!(Severity::Info < Severity::Warning);
        assert!(Severity::Warning < Severity::Error);
    }

    #[test]
    fn source_serialises_lowercase_and_stable() {
        assert_eq!(
            serde_json::to_string(&Source::Docs("Authentication")).unwrap(),
            r#"{"docs":"Authentication"}"#
        );
        assert_eq!(
            serde_json::to_string(&Source::Assumption).unwrap(),
            "\"assumption\""
        );
    }

    #[test]
    fn severity_serialises_lowercase() {
        assert_eq!(
            serde_json::to_string(&Severity::Warning).unwrap(),
            "\"warning\""
        );
    }
}
