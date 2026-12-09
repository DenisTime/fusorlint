//! Keeps a key's secret out of every message and output.

use crate::data::{is_key_char, KEY_PART_MIN};

/// The characters of Unicode general category Cf (format), as of Unicode
/// 15.1, with the whole tag block (U+E0000 to U+E007F, some of it not yet
/// assigned), and those of Zl and Zp (U+2028, U+2029), as ranges in order.
/// Cc (control) is `char::is_control`.
const HIDDEN: [(char, char); 20] = [
    ('\u{ad}', '\u{ad}'),
    ('\u{600}', '\u{605}'),
    ('\u{61c}', '\u{61c}'),
    ('\u{6dd}', '\u{6dd}'),
    ('\u{70f}', '\u{70f}'),
    ('\u{890}', '\u{891}'),
    ('\u{8e2}', '\u{8e2}'),
    ('\u{180e}', '\u{180e}'),
    ('\u{200b}', '\u{200f}'),
    // Zl, Zp, then the bidirectional embeddings and overrides.
    ('\u{2028}', '\u{202e}'),
    ('\u{2060}', '\u{2064}'),
    ('\u{2066}', '\u{206f}'),
    ('\u{feff}', '\u{feff}'),
    ('\u{fff9}', '\u{fffb}'),
    ('\u{110bd}', '\u{110bd}'),
    ('\u{110cd}', '\u{110cd}'),
    ('\u{13430}', '\u{1343f}'),
    ('\u{1bca0}', '\u{1bca3}'),
    ('\u{1d173}', '\u{1d17a}'),
    ('\u{e0000}', '\u{e007f}'),
];

/// Whether `c` is a control, format, line separator or paragraph separator
/// character: one that the text output shows as an escape, and that
/// [`redact`] reads through inside a key.
pub fn is_hidden(c: char) -> bool {
    c.is_control()
        || HIDDEN
            .iter()
            .any(|&(first, last)| (first..=last).contains(&c))
}

/// `text` with every key replaced by `fk_<keyId>.…`: the ID stays, the
/// secret becomes an ellipsis.
///
/// It is more eager than [`crate::data::find_keys`], so that whatever a rule
/// takes for a key is hidden here too: `fk_` counts inside a longer word, and
/// the secret is the whole run of key characters and dots after the ID's
/// dot, so that keys written one after another leave no secret behind.
/// Control and format characters ([`is_hidden`]) between `fk_`, the ID and
/// the dot, and inside the ID and the secret, are read through: they count
/// for no length, and the redaction goes on behind them.
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    let mut pos = 0;
    while let Some(i) = text[pos..].find("fk_") {
        let start = pos + i;
        let id = run(text, start + 3, is_key_char);
        // When this `fk_` is no key, neither is any later one inside the
        // same run of key characters: it ends at the same place, before the
        // same text, with a shorter ID. So the search goes on from the end
        // of the run, and each character is read a bounded number of times.
        pos = id.end.max(start + 3);
        if id.counted < KEY_PART_MIN || !text[id.end..].starts_with('.') {
            continue;
        }
        let dot = id.end;
        let secret = run(text, dot + 1, |c| is_key_char(c) || c == '.');
        if secret.counted < KEY_PART_MIN {
            continue;
        }
        out.push_str(&text[done..=dot]);
        out.push('…');
        done = secret.last;
        pos = secret.end;
    }
    out.push_str(&text[done..]);
    out
}

/// A run of characters that `keep` takes, read through hidden characters.
struct Run {
    /// Where the run ends, after any hidden characters that close it.
    end: usize,
    /// Where its last kept character ends.
    last: usize,
    /// How many kept characters it holds.
    counted: usize,
}

fn run(text: &str, from: usize, keep: impl Fn(char) -> bool) -> Run {
    let mut found = Run {
        end: text.len(),
        last: from,
        counted: 0,
    };
    for (i, c) in text[from..].char_indices() {
        if keep(c) {
            found.counted += 1;
            found.last = from + i + c.len_utf8();
        } else if !is_hidden(c) {
            found.end = from + i;
            break;
        }
    }
    found
}

/// A parser's message, safe to show: no text the parser took from the file.
///
/// Parsers quote the file in their messages, and a key quoted from the file
/// may be written in a spelling that `redact` cannot see (an escape, a split
/// over two lines, a dotted key in parts). So everything from the first
/// quote character (`'`, `"` or a back quote) to the last one, both
/// included, becomes a single `…`; quotes are not paired. With one quote
/// character only, everything from it to the end becomes the `…`. The
/// result then passes through [`redact`].
pub(crate) fn parser_message(message: &str) -> String {
    const QUOTES: [char; 3] = ['\'', '"', '`'];
    let cut = match (message.find(QUOTES), message.rfind(QUOTES)) {
        // One quote character only: what follows it may be the file's text
        // up to the end, so all of it goes.
        (Some(first), Some(last)) if first == last => format!("{}…", &message[..first]),
        (Some(first), Some(last)) => {
            let after = last + message[last..].chars().next().map_or(0, char::len_utf8);
            format!("{}…{}", &message[..first], &message[after..])
        }
        _ => message.to_string(),
    };
    redact(&cut)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{parser_message, redact};

    #[test]
    fn everything_from_the_first_quote_to_the_last_becomes_one_ellipsis() {
        assert_eq!(
            parser_message(
                "unrecognised token '\"fk_canary0000000000.\\x41bCdEfGh12345678\"', expected `;`"
            ),
            "unrecognised token …"
        );
        assert_eq!(parser_message("found `\\x41`"), "found …");
        assert_eq!(
            parser_message("unrecognised token 'emit'"),
            "unrecognised token …"
        );
        // A single quote character: everything from it to the end goes.
        assert_eq!(parser_message("unclosed 'abc"), "unclosed …");
        assert_eq!(parser_message("at `abc def"), "at …");
        assert_eq!(
            parser_message("token \"a'b fk_canary0000000000.\\x41bCdEfGh12345678\" here"),
            "token … here"
        );
        assert_eq!(parser_message("no quote at all"), "no quote at all");
        assert_eq!(
            parser_message("key fk_canary0000000000.AbCdEfGh12345678 unquoted"),
            "key fk_canary0000000000.… unquoted"
        );
    }

    const SECRET: &str = "AbCdEfGh12345678";

    #[test]
    fn two_keys_on_a_line_keep_their_ids_and_lose_their_secrets() {
        let line = "a: fk_canary0000000000.AbCdEfGh12345678, \
                    b: https://x.example/rpc/fk_canary0000000000.AbCdEfGh12345678/";
        let out = redact(line);
        assert!(!out.contains(SECRET), "{out}");
        assert_eq!(
            out,
            "a: fk_canary0000000000.…, b: https://x.example/rpc/fk_canary0000000000.…/"
        );
    }

    #[test]
    fn text_without_a_key_comes_back_unchanged() {
        for text in [
            "",
            "fk_",
            "fk_<keyId>.<secret>",
            "fk_canary0.AbCdEfGh12345678",
            "plain text, ünïcödé and an emoji 🚀",
        ] {
            assert_eq!(redact(text), text);
        }
    }

    #[test]
    fn a_key_glued_to_a_word_loses_its_secret() {
        for (text, want) in [
            (
                "FUSION_fk_canary0000000000.AbCdEfGh12345678",
                "FUSION_fk_canary0000000000.…",
            ),
            (
                "myfk_canary0000000000.AbCdEfGh12345678!",
                "myfk_canary0000000000.…!",
            ),
        ] {
            assert_eq!(redact(text), want);
        }
    }

    #[test]
    fn two_keys_written_together_leave_no_secret() {
        for text in [
            "fk_canary0000000000.AbCdEfGh12345678fk_canary0000000000.AbCdEfGh12345678",
            "fk_canary0000000000.AbCdEfGh12345678.fk_canary0000000000.AbCdEfGh12345678",
            "fk_canary0000000000.AbCdEfGh12345678-fk_canary0000000000.AbCdEfGh12345678 x",
        ] {
            let out = redact(text);
            assert!(!out.contains("AbCdEfGh"), "{out}");
            assert!(out.starts_with("fk_canary0000000000.…"), "{out}");
        }
    }

    /// Neither the secret nor any 8-character piece of it.
    fn no_piece_of_the_secret(text: &str) {
        for piece in SECRET.as_bytes().windows(8) {
            let piece = std::str::from_utf8(piece).unwrap();
            assert!(!text.contains(piece), "`{piece}` in {text:?}");
        }
    }

    #[test]
    fn the_table_of_hidden_characters_is_sorted_and_apart() {
        for pair in super::HIDDEN.windows(2) {
            assert!(pair[0].0 <= pair[0].1, "{pair:?}");
            assert!(pair[0].1 < pair[1].0, "{pair:?}");
        }
        let cf: u32 = super::HIDDEN
            .iter()
            .map(|(a, b)| *b as u32 - *a as u32 + 1)
            .sum();
        // The 170 format characters of Unicode 15.1, the two separators,
        // and the 31 places of the tag block that are not assigned.
        assert_eq!(cf, 170 + 2 + 31);
    }

    #[test]
    fn a_control_or_format_character_inside_a_key_does_not_stop_its_redaction() {
        for c in ['\u{1}', '\u{200b}', '\u{202e}'] {
            for text in [
                format!("fk_canary0000000000.{c}AbCdEfGh12345678"),
                format!("fk_canary0000000000.AbCd{c}EfGh12345678"),
                format!("fk_canary0000000000.AbCdEfGh1234567{c}8"),
                format!("fk_{c}canary0000000000.AbCdEfGh12345678"),
                format!("fk_canary0000000000{c}.AbCdEfGh12345678"),
                format!("fk_canary00000{c}00000.AbCdEfGh12345678"),
                format!("path/fk_{c}canary0000000000{c}.{c}AbCd{c}EfGh12345678/a.ts"),
            ] {
                let out = redact(&text);
                no_piece_of_the_secret(&out);
                assert!(out.contains("canary"), "{out:?}");
                assert!(out.contains(".…"), "{out:?}");
            }
        }
        // What follows the secret stays, hidden characters included; key
        // characters after a hidden one are taken for more of the secret.
        assert_eq!(
            redact("fk_canary0000000000.AbCdEfGh12345678\u{1} x"),
            "fk_canary0000000000.…\u{1} x"
        );
        assert_eq!(
            redact("a fk_canary0000000000.AbCdEfGh12345678\n# b"),
            "a fk_canary0000000000.…\n# b"
        );
        assert_eq!(
            redact("fk_canary0000000000.AbCdEfGh12345678\u{1}x y"),
            "fk_canary0000000000.… y"
        );
        assert_eq!(
            redact("fk_canary0000000000.\u{200b}AbCdEfGh12345678\u{202e}/a"),
            "fk_canary0000000000.…\u{202e}/a"
        );
        // A hidden character makes no key out of what is too short.
        for text in [
            "fk_\u{1}canary0.AbCdEfGh",
            "fk_canary0000000000.\u{1}Ab\u{1}",
        ] {
            assert_eq!(redact(text), text);
        }
    }

    #[test]
    fn non_ascii_around_a_key_is_kept() {
        let out = redact("çelës: fk_canary0000000000.AbCdEfGh12345678 🚀");
        assert_eq!(out, "çelës: fk_canary0000000000.… 🚀");
    }

    /// Texts of about a megabyte that make a careless search start over
    /// and over: `fk_` repeated, a long run with no dot, a long secret,
    /// and short secrets one after another.
    pub(crate) fn long_key_shaped_texts() -> Vec<String> {
        vec![
            "fk_".repeat(350_000),
            format!("fk_{}", "a".repeat(1 << 20)),
            format!("fk_canary0000000000.{}", "AbCdEfGh12345678".repeat(65_536)),
            "fk_canary0000000000.ab ".repeat(45_000),
            "fk_canary0000000000.".repeat(50_000),
        ]
    }

    #[test]
    fn redaction_of_long_key_shaped_text_is_quick() {
        for text in long_key_shaped_texts() {
            let started = std::time::Instant::now();
            let out = redact(&text);
            let took = started.elapsed();
            assert!(
                took < std::time::Duration::from_secs(5),
                "{}…: {took:?}",
                &text[..30]
            );
            assert!(!out.contains("AbCdEfGh"));
        }
    }
}
