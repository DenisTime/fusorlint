//! `sol/well-known-address`.

use super::{finding, Tokens, WELL_KNOWN};
use crate::{data, Finding, LineIndex};
use std::path::Path;

/// `sol/well-known-address`: a hex literal equal, in any letter case, to an
/// address of the data. The lexer leaves comments and strings out.
pub(super) fn well_known_addresses(
    path: &Path,
    src: &str,
    lines: &LineIndex,
    tokens: &Tokens,
    out: &mut Vec<Finding>,
) {
    for &(start, end) in &tokens.hex_numbers {
        let text = &src[start..end];
        let Some(known) = data::facts()
            .well_known
            .iter()
            .find(|k| k.address.eq_ignore_ascii_case(text))
        else {
            continue;
        };
        out.push(finding(
            WELL_KNOWN,
            path,
            lines,
            (start, end),
            format!(
                "{text} is the address of {}, a helper contract deployed at the same address \
                 on many chains; this tool does not assume it is deployed on Fusion.",
                known.name
            ),
            "Check that the contract exists on the target before relying on it, or deploy \
             your own and take its address from configuration.",
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::super::scan_solidity;
    use super::super::test_support::*;
    use crate::{Position, Severity, Source};

    #[test]
    fn each_well_known_address_is_flagged_in_any_letter_case() {
        let path = fixture_dir("sol-well-known-address/flagged").join("Helpers.sol");
        let found = scan_file(&path);
        assert!(found.iter().all(|f| f.rule == "sol/well-known-address"));
        let lines: Vec<u32> = found.iter().map(|f| f.start.line).collect();
        assert_eq!(lines, [5, 6, 7, 8, 11], "{found:#?}");
        let f = &found[0];
        assert_eq!(f.severity, Severity::Warning);
        assert_eq!(f.source, Source::Assumption);
        assert_eq!(
            f.start,
            Position {
                line: 5,
                column: 35
            }
        );
        assert_eq!(
            f.end,
            Position {
                line: 5,
                column: 77
            }
        );
        assert!(f.message.contains("Multicall3"), "{}", f.message);
        let names = ["Multicall3", "Permit2", "Deterministic", "v0.6", "v0.7"];
        for (f, name) in found.iter().zip(names) {
            assert!(f.message.contains(name), "{}", f.message);
        }
    }

    #[test]
    fn addresses_in_comments_strings_and_longer_numbers_are_clean() {
        let path = fixture_dir("sol-well-known-address/clean").join("Mentions.sol");
        let found = scan_file(&path);
        assert!(found.is_empty(), "{found:#?}");
    }

    #[test]
    fn well_known_address_respects_the_switch() {
        let path = fixture_dir("sol-well-known-address/flagged").join("Helpers.sol");
        let found = scan_solidity(&path, &read(&path), &|id| id != "sol/well-known-address");
        assert!(found.is_empty(), "{found:#?}");
    }
}
