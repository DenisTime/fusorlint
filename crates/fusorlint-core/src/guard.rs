//! A cheap check of a source before it is parsed: how deep its brackets
//! nest, counted on the raw text.
//!
//! It is a first line only. Code nests without brackets too (`!!!!a`,
//! `a = a = a`, `A<A<B>>`), and no count on the text can agree with three
//! parsers on all of it. The command line runs the parsers in a child
//! process, which a file that overflows the stack ends without ending the
//! run; the library's `scan` runs them in the calling process.

/// The deepest nesting of `(`, `[` and `{` less their closers, never below
/// zero, counted over the whole text: strings and comments included.
pub(crate) fn bracket_depth(src: &str) -> usize {
    let mut depth = 0usize;
    let mut deepest = 0usize;
    for b in src.bytes() {
        match b {
            b'(' | b'[' | b'{' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bracket_depth_counts_every_bracket_and_never_goes_below_zero() {
        assert_eq!(bracket_depth(""), 0);
        assert_eq!(bracket_depth("a(b[c{d}])"), 3);
        assert_eq!(bracket_depth(")))((("), 3);
        assert_eq!(bracket_depth("\"(((\" // ["), 4);
    }
}
