//! `fusorlint.toml`.

use crate::redact;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

/// The 16 rule IDs. The rule table in `rules.rs` is the other home of this
/// list; a test of this module fails when the two differ.
pub const KNOWN_RULE_IDS: [&str; 16] = [
    "ts/unlisted-action",
    "ts/unlisted-method",
    "ts/override",
    "ts/node-signing",
    "ts/multicall",
    "ts/websocket",
    "ts/key-in-url",
    "ts/plain-http-transport",
    "ts/public-env-key",
    "ts/filtered-read",
    "sol/event-without-view",
    "sol/well-known-address",
    "cfg/key-in-config",
    "cfg/fork",
    "cfg/evm-version",
    "parse-error",
];

/// Written as `off`, `info`, `warning` or `error`, the words it is read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleSetting {
    Off,
    Info,
    Warning,
    Error,
}

/// The tool's own words for a severity that is not one of the four: the
/// parser's message would quote what the file holds instead. It holds no
/// quote character, so it survives the removal of quoted text from parser
/// messages.
const BAD_SEVERITY: &str = "the severity of a rule in [rules] must be off, info, warning or error";

impl<'de> Deserialize<'de> for RuleSetting {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Setting;
        impl<'v> serde::de::Visitor<'v> for Setting {
            type Value = RuleSetting;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a severity: off, info, warning or error")
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<RuleSetting, E> {
                match v {
                    "off" => Ok(RuleSetting::Off),
                    "info" => Ok(RuleSetting::Info),
                    "warning" => Ok(RuleSetting::Warning),
                    "error" => Ok(RuleSetting::Error),
                    _ => Err(E::custom(BAD_SEVERITY)),
                }
            }
            // A dotted key in `[rules]` gives a table here.
            fn visit_map<A: serde::de::MapAccess<'v>>(self, _: A) -> Result<RuleSetting, A::Error> {
                Err(serde::de::Error::custom(BAD_SEVERITY))
            }
        }
        d.deserialize_any(Setting)
    }
}

/// The settings of `fusorlint.toml`. Written out with `Serialize`, it reads
/// back as the same configuration.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub include_tests: bool,
    pub rules: BTreeMap<String, RuleSetting>,
}

/// Why the configuration could not be loaded. Its fields may quote the
/// file's text (a parse error shows the line), so `Display` and `Debug` pass
/// through [`redact`]: a key in them keeps its ID and loses its secret.
pub enum ConfigError {
    Read {
        path: String,
        message: String,
    },
    Parse {
        path: String,
        message: String,
    },
    /// `id` is the file's text and is never shown: the message gives its
    /// `place` and, when one of this tool's rule IDs is close, that ID.
    UnknownRule {
        path: String,
        id: String,
        place: String,
        suggestion: Option<&'static str>,
    },
    /// `pattern` is the file's text and is never shown; the message names
    /// the `setting` (`include` or `exclude`) and the pattern's place in it.
    BadPattern {
        path: String,
        pattern: String,
        setting: &'static str,
        position: Option<usize>,
        reason: Option<&'static str>,
    },
}

/// The edit distance between two texts, counted in characters.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let next = (diagonal + usize::from(ca != *cb))
                .min(row[j] + 1)
                .min(row[j + 1] + 1);
            diagonal = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

/// The tool's own rule ID closest to `id`, when it is close: an edit
/// distance of at most 3 and less than half the length of `id`.
fn suggestion(id: &str) -> Option<&'static str> {
    let len = id.chars().count();
    KNOWN_RULE_IDS
        .iter()
        .map(|known| (edit_distance(id, known), *known))
        .filter(|&(d, _)| d <= 3 && 2 * d < len)
        .min_by_key(|&(d, _)| d)
        .map(|(_, known)| known)
}

/// The first rule ID of `[rules]` that is not one of this tool's, with its
/// place: its line and column when the file can be read with places, else
/// its place among the IDs of `[rules]` in alphabetical order. The place
/// never holds the ID itself.
fn first_unknown_rule<'c>(text: &str, config: &'c Config) -> Option<(String, &'c String)> {
    #[derive(Deserialize)]
    struct Places {
        #[serde(default)]
        rules: BTreeMap<toml::Spanned<String>, serde::de::IgnoredAny>,
    }
    let unknown = |id: &str| !KNOWN_RULE_IDS.contains(&id);
    let in_file = toml::from_str::<Places>(text).ok().and_then(|p| {
        p.rules
            .keys()
            .filter(|k| unknown(k.get_ref()))
            .min_by_key(|k| k.span().start)
            .and_then(|k| {
                let id = config.rules.keys().find(|id| *id == k.get_ref())?;
                Some((line_and_column(text, k.span().start), id))
            })
    });
    in_file.or_else(|| {
        let (n, id) = config
            .rules
            .keys()
            .enumerate()
            .find(|(_, id)| unknown(id))?;
        let place = format!(
            "the {} rule ID of [rules] in alphabetical order",
            ordinal(n + 1)
        );
        Some((place, id))
    })
}

/// `line <n>, column <m>` of a byte offset, the column counted in characters.
fn line_and_column(text: &str, offset: usize) -> String {
    let before = text.get(..offset.min(text.len())).unwrap_or(text);
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    format!("line {line}, column {column}")
}

/// `1st`, `2nd`, `3rd`, `4th`, ..., `11th`, `21st`.
fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

impl ConfigError {
    fn unredacted(&self) -> String {
        match self {
            ConfigError::Read { path, message } => format!("cannot read {path}: {message}"),
            ConfigError::Parse { path, message } => format!("{path}: {message}"),
            ConfigError::BadPattern {
                path,
                setting,
                position,
                reason,
                ..
            } => {
                let which = match position {
                    Some(i) => format!("the {} pattern of {setting} is", ordinal(i + 1)),
                    None => format!("the patterns of {setting} are"),
                };
                let why = reason.map(|r| format!(" ({r})")).unwrap_or_default();
                format!("{path}: {which} not a valid path pattern{why}")
            }
            ConfigError::UnknownRule {
                path,
                place,
                suggestion,
                ..
            } => {
                let hint = suggestion
                    .map(|s| format!("; did you mean `{s}`?"))
                    .unwrap_or_default();
                format!(
                    "{path}: {place}: a rule ID in [rules] is not one of this tool's rules{hint}"
                )
            }
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&redact(&self.unredacted()))
    }
}

impl fmt::Debug for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Read { path, message } => f
                .debug_struct("Read")
                .field("path", &redact(path))
                .field("message", &redact(message))
                .finish(),
            ConfigError::Parse { path, message } => f
                .debug_struct("Parse")
                .field("path", &redact(path))
                .field("message", &redact(message))
                .finish(),
            ConfigError::UnknownRule {
                path,
                place,
                suggestion,
                ..
            } => f
                .debug_struct("UnknownRule")
                .field("path", &redact(path))
                .field("place", place)
                .field("suggestion", suggestion)
                .finish_non_exhaustive(),
            ConfigError::BadPattern {
                path,
                setting,
                position,
                reason,
                ..
            } => f
                .debug_struct("BadPattern")
                .field("path", &redact(path))
                .field("setting", setting)
                .field("position", position)
                .field("reason", reason)
                .finish_non_exhaustive(),
        }
    }
}

impl std::error::Error for ConfigError {}

/// The largest configuration file that is read.
pub const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

/// Why a configuration file is not read, in the tool's own words.
const NOT_A_FILE: &str = "it is not a regular file";
const TOO_LARGE: &str = "it is larger than 1 MiB";

/// The text of a configuration file: a regular file, after a link is
/// followed, of at most [`MAX_CONFIG_BYTES`]. Anything else is refused
/// before it is opened, since opening a named pipe waits for a writer and a
/// device may never end. The error says why, and whether the file is
/// missing.
fn read_config(path: &Path) -> Result<String, (bool, String)> {
    use std::io::Read;
    let failed = |e: std::io::Error| (e.kind() == std::io::ErrorKind::NotFound, e.to_string());
    let meta = std::fs::metadata(path).map_err(failed)?;
    if !meta.is_file() {
        return Err((false, NOT_A_FILE.to_string()));
    }
    if meta.len() > MAX_CONFIG_BYTES {
        return Err((false, TOO_LARGE.to_string()));
    }
    let file = std::fs::File::open(path).map_err(failed)?;
    let mut text = String::new();
    file.take(MAX_CONFIG_BYTES + 1)
        .read_to_string(&mut text)
        .map_err(failed)?;
    if text.len() as u64 > MAX_CONFIG_BYTES {
        return Err((false, TOO_LARGE.to_string()));
    }
    Ok(text)
}

/// Reads `fusorlint.toml` in `root`, or the file given explicitly. A missing
/// default file gives the default configuration; a missing explicit file is an
/// error. A file that is not a regular file of at most [`MAX_CONFIG_BYTES`]
/// (a folder, a named pipe, a device, also behind a link) is an error, and
/// is not opened.
pub fn load_config(root: &Path, explicit: Option<&Path>) -> Result<Config, ConfigError> {
    let path = match explicit {
        Some(p) => p.to_path_buf(),
        None => root.join("fusorlint.toml"),
    };
    let shown = path.display().to_string();
    let text = match read_config(&path) {
        Ok(t) => t,
        Err((true, _)) if explicit.is_none() => return Ok(Config::default()),
        Err((_, message)) => {
            return Err(ConfigError::Read {
                path: shown,
                message,
            })
        }
    };
    let config: Config = toml::from_str(&text).map_err(|e| ConfigError::Parse {
        path: shown.clone(),
        message: parse_message(&text, &e),
    })?;
    for (setting, list) in [("include", &config.include), ("exclude", &config.exclude)] {
        if let Err(e) = crate::discover::compile_patterns(list) {
            return Err(ConfigError::BadPattern {
                path: shown,
                pattern: e.index.map_or_else(|| list.join(", "), |i| list[i].clone()),
                setting,
                position: e.index,
                reason: e.reason,
            });
        }
    }
    if let Some((place, id)) = first_unknown_rule(&text, &config) {
        return Err(ConfigError::UnknownRule {
            path: shown,
            id: id.clone(),
            place,
            suggestion: suggestion(id),
        });
    }
    Ok(config)
}

/// The tool's own words for a setting that is not one of the four.
const UNKNOWN_SETTING: &str =
    "unknown setting; the settings are include, exclude, include_tests and [rules]";

/// The place and the parser's short message of a TOML error, on one line,
/// without the file's text. Never the error's `Display`, which quotes the
/// file's lines, and never a value or key the message quotes: a key written
/// with an escape, over two lines or as a dotted key in parts would pass
/// `redact` there.
fn parse_message(text: &str, e: &toml::de::Error) -> String {
    let what = if e.message().starts_with("unknown field") {
        UNKNOWN_SETTING.to_string()
    } else {
        toml_short_message(e)
    };
    match e.span() {
        Some(span) => format!("{}: {what}", line_and_column(text, span.start)),
        None => what,
    }
}

/// A TOML parser's short message, on one line and safe to show: its lines
/// joined, then through `parser_message`, which drops whatever the message
/// quotes from the file. Never the error's `Display`, which quotes the
/// file's lines.
pub(crate) fn toml_short_message(e: &toml::de::Error) -> String {
    crate::redact::parser_message(
        &e.message()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("; "),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;

    fn write(dir: &Path, body: &str) {
        fs::write(dir.join("fusorlint.toml"), body).unwrap();
    }

    #[test]
    fn missing_file_gives_default() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(load_config(d.path(), None).unwrap(), Config::default());
    }

    #[test]
    fn parses_rules_and_lists() {
        let d = tempfile::tempdir().unwrap();
        write(
            d.path(),
            "include = [\"src\"]\nexclude = [\"packages/mainnet/**\"]\ninclude_tests = true\n[rules]\n\"ts/multicall\" = \"off\"\n\"ts/override\" = \"warning\"\n",
        );
        let c = load_config(d.path(), None).unwrap();
        assert_eq!(c.include, vec!["src"]);
        assert_eq!(c.exclude, vec!["packages/mainnet/**"]);
        assert!(c.include_tests);
        assert_eq!(c.rules["ts/multicall"], RuleSetting::Off);
        assert_eq!(c.rules["ts/override"], RuleSetting::Warning);
    }

    #[test]
    fn unknown_key_is_an_error_naming_the_settings() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "colour = true\n");
        let e = load_config(d.path(), None).unwrap_err().to_string();
        assert!(e.contains("line 1, column 1: unknown setting"), "{e}");
        assert!(
            e.contains("include, exclude, include_tests and [rules]"),
            "{e}"
        );
    }

    #[test]
    fn a_bad_severity_names_the_four_allowed() {
        let d = tempfile::tempdir().unwrap();
        for value in ["\"loud\"", "3", "{ a = \"off\" }"] {
            write(d.path(), &format!("[rules]\n\"ts/multicall\" = {value}\n"));
            let e = load_config(d.path(), None).unwrap_err().to_string();
            assert!(e.contains("line 2, column "), "{e}");
            assert!(e.contains("off, info, warning or error"), "{e}");
            assert!(!e.contains("loud"), "{e}");
        }
    }

    #[test]
    fn unknown_rule_is_an_error_giving_its_place() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "[rules]\n\"ts/nope\" = \"off\"\n");
        let e = load_config(d.path(), None).unwrap_err().to_string();
        assert!(
            e.ends_with(": line 2, column 1: a rule ID in [rules] is not one of this tool's rules"),
            "{e}"
        );
        assert!(!e.contains("nope"), "{e}");
        write(
            d.path(),
            "[rules]\n\"ts/multicall\" = \"off\"\n\n  \"zz/zz\" = \"off\"\n",
        );
        let e = load_config(d.path(), None).unwrap_err().to_string();
        assert!(e.contains(": line 4, column 3: a rule ID"), "{e}");
    }

    #[test]
    fn a_close_rule_id_gets_the_tool_s_own_suggestion() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "[rules]\n\"ts/unlisted-acton\" = \"off\"\n");
        let e = load_config(d.path(), None).unwrap_err();
        let shown = e.to_string();
        assert!(
            shown.ends_with("is not one of this tool's rules; did you mean `ts/unlisted-action`?"),
            "{shown}"
        );
        assert!(!shown.contains("acton"), "{shown}");
        assert!(!format!("{e:?}").contains("acton"), "{e:?}");
        for far in ["zzzzzzzzzzzz", "ts/x", "abcdefgh12345678"] {
            write(d.path(), &format!("[rules]\n\"{far}\" = \"off\"\n"));
            let shown = load_config(d.path(), None).unwrap_err().to_string();
            assert!(!shown.contains("did you mean"), "{shown}");
        }
    }

    #[test]
    fn explicit_path_must_exist() {
        let d = tempfile::tempdir().unwrap();
        let e = load_config(d.path(), Some(&d.path().join("other.toml")));
        assert!(matches!(e, Err(ConfigError::Read { .. })));
    }

    #[test]
    fn explicit_path_is_used() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("other.toml");
        fs::write(&p, "include_tests = true\n").unwrap();
        assert!(load_config(d.path(), Some(&p)).unwrap().include_tests);
    }

    /// `f`, run on a thread of its own and given ten seconds at most.
    #[cfg(unix)]
    fn within_ten_seconds<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        rx.recv_timeout(std::time::Duration::from_secs(10))
            .expect("did not finish within ten seconds")
    }

    /// A named pipe at `path`; false when the system cannot make one.
    #[cfg(unix)]
    pub(crate) fn make_fifo(path: &Path) -> bool {
        std::process::Command::new("mkfifo")
            .arg(path)
            .status()
            .is_ok_and(|s| s.success())
    }

    #[cfg(unix)]
    #[test]
    fn a_configuration_that_is_not_a_regular_file_is_refused_without_reading_it() {
        let d = tempfile::tempdir().unwrap();
        let pipe = d.path().join("fusorlint.toml");
        if !make_fifo(&pipe) {
            return;
        }
        let root = d.path().to_path_buf();
        let explicit = pipe.clone();
        let (default, given) = within_ten_seconds(move || {
            (
                load_config(&root, None).map(|_| ()),
                load_config(&root, Some(&explicit)).map(|_| ()),
            )
        });
        for e in [default.unwrap_err(), given.unwrap_err()] {
            assert!(matches!(e, ConfigError::Read { .. }), "{e:?}");
            assert!(
                e.to_string()
                    .ends_with("fusorlint.toml: it is not a regular file"),
                "{e}"
            );
        }
        // A folder, and a link to a folder, are not regular files either.
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join("fusorlint.toml")).unwrap();
        let e = load_config(folder.path(), None).unwrap_err().to_string();
        assert!(e.ends_with(": it is not a regular file"), "{e}");
        let link = d.path().join("link.toml");
        std::os::unix::fs::symlink(folder.path(), &link).unwrap();
        let e = load_config(d.path(), Some(&link)).unwrap_err().to_string();
        assert!(e.ends_with(": it is not a regular file"), "{e}");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_regular_file_is_read() {
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("real.toml");
        fs::write(&real, "include_tests = true\n").unwrap();
        std::os::unix::fs::symlink(&real, d.path().join("fusorlint.toml")).unwrap();
        assert!(load_config(d.path(), None).unwrap().include_tests);
    }

    #[test]
    fn a_configuration_larger_than_a_mebibyte_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let comment = format!("# {}\n", "x".repeat(1024 * 1024));
        write(d.path(), &comment);
        let e = load_config(d.path(), None).unwrap_err();
        assert!(matches!(e, ConfigError::Read { .. }), "{e:?}");
        assert!(
            e.to_string()
                .ends_with("fusorlint.toml: it is larger than 1 MiB"),
            "{e}"
        );
        // At the limit, it is read.
        let at_limit = format!("#{}\n", "x".repeat(1024 * 1024 - 2));
        assert_eq!(at_limit.len(), 1024 * 1024);
        write(d.path(), &at_limit);
        assert_eq!(load_config(d.path(), None).unwrap(), Config::default());
    }

    const SECRET: &str = "AbCdEfGh12345678";

    /// Neither the secret nor any 8-character piece of it.
    fn no_piece_of_the_secret(text: &str) {
        for i in 0..=SECRET.len() - 8 {
            let piece = &SECRET[i..i + 8];
            assert!(!text.contains(piece), "`{piece}` in {text}");
        }
        assert!(!text.contains("bCdEfGh1"), "{text}");
    }

    /// The error of a configuration file, with its `Display` and `Debug`
    /// forms, both checked for the secret.
    fn error_hides_the_secret(body: &str) -> (ConfigError, String) {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), body);
        let e = load_config(d.path(), None).unwrap_err();
        let shown = format!("{e}");
        no_piece_of_the_secret(&shown);
        no_piece_of_the_secret(&format!("{e:?}"));
        no_piece_of_the_secret(&format!("{e:#?}"));
        (e, shown)
    }

    #[test]
    fn an_unknown_rule_id_does_not_show_a_key() {
        let (e, shown) =
            error_hides_the_secret("[rules]\n\"fk_canary0000000000.AbCdEfGh12345678\" = \"off\"\n");
        assert!(matches!(e, ConfigError::UnknownRule { .. }), "{e:?}");
        assert!(
            shown.ends_with(
                ": line 2, column 1: a rule ID in [rules] is not one of this tool's rules"
            ),
            "{shown}"
        );
    }

    #[test]
    fn a_dotted_key_in_rules_does_not_show_a_key() {
        let (e, shown) =
            error_hides_the_secret("[rules]\nfk_canary0000000000.AbCdEfGh12345678 = \"off\"\n");
        assert!(matches!(e, ConfigError::Parse { .. }), "{e:?}");
        assert!(shown.contains(", column "), "{shown}");
    }

    #[test]
    fn an_invalid_pattern_does_not_show_a_key() {
        let (e, shown) =
            error_hides_the_secret("exclude = [\"fk_canary0000000000.AbCdEfGh12345678/[a\"]\n");
        assert!(matches!(e, ConfigError::BadPattern { .. }), "{e:?}");
        assert!(
            shown.contains(": the 1st pattern of exclude is not a valid path pattern"),
            "{shown}"
        );
    }

    #[test]
    fn a_parse_error_does_not_quote_the_source() {
        for body in [
            "api_key = \"fk_canary0000000000.AbCdEfGh12345678\"\n",
            "exclude = [\"fk_canary0000000000.AbCdEfGh12345678\n",
            // An escape after the dot, in an unclosed array.
            "exclude = [\"fk_canary0000000000.\\u0041bCdEfGh12345678\"\n",
            // A key continued over a line-ending backslash.
            "include_tests = true\nexclude = [\"\"\"fk_canary0000000000.AbCd\\\nEfGh12345678\"\"\"\n",
        ] {
            let (e, shown) = error_hides_the_secret(body);
            assert!(matches!(e, ConfigError::Parse { .. }), "{e:?}");
            // The place stays: `line <n>, column <m>: <the parser's message>`.
            let place = shown.split_once(": line ").map(|(_, rest)| rest);
            assert!(
                place.is_some_and(|p| p.contains(", column ")),
                "{shown}"
            );
            assert!(!shown.contains('\n'), "{shown}");
        }
    }

    #[test]
    fn known_ids_are_the_ids_of_the_rule_table() {
        let mut known = KNOWN_RULE_IDS.to_vec();
        known.sort_unstable();
        let table: Vec<&str> = crate::rules().iter().map(|r| r.id).collect();
        assert_eq!(known, table);
    }

    #[test]
    fn a_configuration_written_out_reads_back_the_same() {
        let config = Config {
            include: vec!["src".into()],
            exclude: vec!["packages/mainnet/**".into()],
            include_tests: true,
            rules: [
                ("ts/multicall", RuleSetting::Off),
                ("ts/override", RuleSetting::Info),
                ("cfg/fork", RuleSetting::Warning),
                ("parse-error", RuleSetting::Error),
            ]
            .into_iter()
            .map(|(id, s)| (id.to_string(), s))
            .collect(),
        };
        let json = serde_json::to_string(&config).unwrap();
        assert!(json.contains(r#""ts/multicall":"off""#), "{json}");
        assert_eq!(serde_json::from_str::<Config>(&json).unwrap(), config);
    }

    #[test]
    fn known_ids_are_unique() {
        let s: std::collections::BTreeSet<_> = KNOWN_RULE_IDS.iter().collect();
        assert_eq!(s.len(), 16);
    }

    #[test]
    fn invalid_pattern_is_an_error_naming_its_place() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "exclude = [\"src/[abc\"]\n");
        let e = load_config(d.path(), None).unwrap_err().to_string();
        assert!(
            e.ends_with(
                ": the 1st pattern of exclude is not a valid path pattern \
                 (a character class is not closed)"
            ),
            "{e}"
        );
        assert!(!e.contains("abc"), "{e}");
        write(d.path(), "include = [\"src\", \"lib\", \"{a\"]\n");
        let e = load_config(d.path(), None).unwrap_err().to_string();
        assert!(
            e.ends_with(
                ": the 3rd pattern of include is not a valid path pattern (a { is not closed)"
            ),
            "{e}"
        );
        write(d.path(), "exclude = [\"a\", \"b/[z-a]\"]\n");
        let e = load_config(d.path(), None).unwrap_err().to_string();
        assert!(
            e.ends_with(
                ": the 2nd pattern of exclude is not a valid path pattern \
                 (a character range runs backwards)"
            ),
            "{e}"
        );
    }

    #[test]
    fn a_rule_id_from_the_file_is_never_shown() {
        let d = tempfile::tempdir().unwrap();
        for id in [
            "abcdefgh12345678",
            "ts/nope",
            "parse-errors",
            "sol/x-1",
            "TS/Nope",
            "a/b/c",
            "ts/nope now",
        ] {
            write(d.path(), &format!("[rules]\n\"{id}\" = \"off\"\n"));
            let e = load_config(d.path(), None).unwrap_err();
            for text in [e.to_string(), format!("{e:?}"), format!("{e:#?}")] {
                assert!(!text.contains(id), "{text}");
                assert!(!text.contains("abcdefgh"), "{text}");
            }
            assert!(
                e.to_string().contains("is not one of this tool's rules"),
                "{e}"
            );
        }
    }
}
