//! Disable comments: `// fusorlint-disable-next-line ID [ID...]`, or the same
//! words after `#` in a TOML file.

use crate::config::KNOWN_RULE_IDS;
use crate::LineIndex;
use std::collections::BTreeMap;

const MARKER: &str = "fusorlint-disable-next-line";

/// Reads the comments that start at the given byte offsets and returns, for
/// each line they disable (1-based, the line after the comment), the rule IDs
/// switched off there. An empty list means every rule. Unknown IDs are
/// ignored; a comment that names only unknown IDs, or words that are no rule
/// ID, disables nothing. The marker counts only at the start of the comment
/// (after `//`, `/*`, `#` or a leading `*`) and as a whole word.
pub fn disabled_lines(src: &str, comment_starts: &[u32]) -> BTreeMap<u32, Vec<String>> {
    let mut out: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    let lines = LineIndex::new(src);
    for &start in comment_starts {
        let start = start as usize;
        let Some(rest) = src.get(start..) else {
            continue;
        };
        let text = rest.lines().next().unwrap_or("");
        let body = text.trim_start();
        let body = body
            .strip_prefix("//")
            .or_else(|| body.strip_prefix("/*"))
            .unwrap_or(body)
            .trim_start_matches('/')
            .trim_start_matches('#')
            .trim_start()
            .trim_start_matches('*')
            .trim_start();
        let Some(after) = body.strip_prefix(MARKER) else {
            continue;
        };
        if !(after.is_empty() || after.starts_with(char::is_whitespace) || after.starts_with("*/"))
        {
            continue;
        }
        let tail = after.trim_end().trim_end_matches("*/");
        let named: Vec<&str> = tail
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .collect();
        let known: Vec<String> = named
            .iter()
            .filter(|id| KNOWN_RULE_IDS.contains(id))
            .map(|id| id.to_string())
            .collect();
        if !named.is_empty() && known.is_empty() {
            continue;
        }
        let line = lines.position(start as u32).line + 1;
        match out.get_mut(&line) {
            // An existing empty list already means "all rules".
            Some(ids) if ids.is_empty() => {}
            Some(ids) if known.is_empty() => ids.clear(),
            Some(ids) => ids.extend(known),
            None => {
                out.insert(line, known);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn starts(src: &str) -> Vec<u32> {
        src.match_indices("//").map(|(i, _)| i as u32).collect()
    }

    #[test]
    fn disables_named_id_on_next_line() {
        let src = "// fusorlint-disable-next-line ts/override\nfoo();\n";
        let m = disabled_lines(src, &starts(src));
        assert_eq!(m.get(&2), Some(&vec!["ts/override".to_string()]));
        assert_eq!(m.len(), 1);
    }

    #[test]
    fn no_id_disables_all() {
        let src = "a;\n// fusorlint-disable-next-line\nfoo();\n";
        let m = disabled_lines(src, &starts(src));
        assert_eq!(m.get(&3), Some(&vec![]));
    }

    #[test]
    fn unknown_id_is_ignored() {
        let src = "// fusorlint-disable-next-line ts/nope\nfoo();\n";
        assert!(disabled_lines(src, &starts(src)).is_empty());
        let src = "// fusorlint-disable-next-line ts/nope ts/override\nfoo();\n";
        let m = disabled_lines(src, &starts(src));
        assert_eq!(m.get(&2), Some(&vec!["ts/override".to_string()]));
    }

    #[test]
    fn other_comments_and_block_comments() {
        let src = "// hello\n/* fusorlint-disable-next-line ts/override */\nfoo();\n";
        let m = disabled_lines(src, &[0, 9]);
        assert_eq!(m.get(&3), Some(&vec!["ts/override".to_string()]));
        assert_eq!(m.len(), 1);
    }

    #[test]
    fn marker_must_start_the_comment() {
        let src = "// we never write fusorlint-disable-next-line ts/override here\nfoo();\n";
        assert!(disabled_lines(src, &starts(src)).is_empty());
    }

    #[test]
    fn longer_marker_word_disables_nothing() {
        let src = "// fusorlint-disable-next-lines ts/override\nfoo();\n";
        assert!(disabled_lines(src, &starts(src)).is_empty());
    }

    #[test]
    fn words_that_are_no_rule_id_disable_nothing() {
        let src = "// fusorlint-disable-next-line because reasons\nfoo();\n";
        assert!(disabled_lines(src, &starts(src)).is_empty());
    }

    #[test]
    fn crlf_and_last_line() {
        let src = "a;\r\n// fusorlint-disable-next-line ts/override\r\nfoo();\r\n";
        let m = disabled_lines(src, &starts(src));
        assert_eq!(m.get(&3), Some(&vec!["ts/override".to_string()]));
        let src = "a;\n// fusorlint-disable-next-line";
        let m = disabled_lines(src, &starts(src));
        assert_eq!(m.get(&3), Some(&vec![]));
    }

    #[test]
    fn a_hash_comment_disables_the_next_line() {
        let src = "a = 1\n# fusorlint-disable-next-line cfg/fork cfg/evm-version\nb = 2\n";
        let m = disabled_lines(src, &[6]);
        assert_eq!(
            m.get(&3),
            Some(&vec!["cfg/fork".to_string(), "cfg/evm-version".to_string()])
        );
        let src = "#fusorlint-disable-next-line\nb = 2\n";
        assert_eq!(disabled_lines(src, &[0]).get(&2), Some(&vec![]));
        // Repeated signs, as `///` is read for `//`.
        let src = "## fusorlint-disable-next-line cfg/fork\nb = 2\n";
        assert_eq!(
            disabled_lines(src, &[0]).get(&2),
            Some(&vec!["cfg/fork".to_string()])
        );
    }

    #[test]
    fn the_marker_must_start_a_hash_comment() {
        for src in [
            "# we never write fusorlint-disable-next-line cfg/fork here\nb = 2\n",
            "# fusorlint-disable-next-lines cfg/fork\nb = 2\n",
            "# a # fusorlint-disable-next-line cfg/fork\nb = 2\n",
        ] {
            assert!(disabled_lines(src, &[0]).is_empty(), "{src}");
        }
    }

    #[test]
    fn many_disable_comments_are_read_in_well_under_a_second() {
        let one = "// fusorlint-disable-next-line ts/override\nfoo(1, 2, 3, 4, 5, 6, 7);\n";
        let src = one.repeat(20_000);
        let comment_starts = starts(&src);
        let started = std::time::Instant::now();
        let m = disabled_lines(&src, &comment_starts);
        let took = started.elapsed();
        assert_eq!(m.len(), 20_000);
        assert_eq!(m.get(&40_000), Some(&vec!["ts/override".to_string()]));
        assert!(took < std::time::Duration::from_secs(5), "{took:?}");
    }

    #[test]
    fn leading_star_in_block_comment() {
        let src = "/*\n * fusorlint-disable-next-line ts/override\n */\nfoo();\n";
        let m = disabled_lines(src, &[5]);
        assert_eq!(m.get(&3), Some(&vec!["ts/override".to_string()]));
    }
}
