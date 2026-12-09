use crate::Position;

/// Bytes per block of [`LineIndex::block_chars`].
const BLOCK: usize = 256;

/// Converts byte offsets into line and column.
pub struct LineIndex<'a> {
    src: &'a str,
    /// Byte offset at which each line starts.
    starts: Vec<u32>,
    /// How many characters come before each block of [`BLOCK`] bytes, so
    /// that a column on a long line is counted from the nearest block, not
    /// from the start of the line.
    block_chars: Vec<usize>,
}

/// The characters that start in `bytes`: every byte that is not a UTF-8
/// continuation byte.
fn chars_in(bytes: &[u8]) -> usize {
    bytes.iter().filter(|b| (**b & 0xC0) != 0x80).count()
}

impl<'a> LineIndex<'a> {
    pub fn new(src: &'a str) -> Self {
        let mut starts = vec![0];
        starts.extend(
            src.bytes()
                .enumerate()
                .filter(|(_, b)| *b == b'\n')
                .map(|(i, _)| i as u32 + 1),
        );
        let mut block_chars = vec![0];
        let mut total = 0;
        for block in src.as_bytes().chunks(BLOCK) {
            total += chars_in(block);
            block_chars.push(total);
        }
        LineIndex {
            src,
            starts,
            block_chars,
        }
    }

    /// The characters before byte `at`, which is a character boundary.
    fn chars_before(&self, at: usize) -> usize {
        let block = at / BLOCK;
        self.block_chars[block] + chars_in(&self.src.as_bytes()[block * BLOCK..at])
    }

    /// Line and column (both 1-based, column in characters) of a byte offset.
    /// An offset past the end is clamped; one inside a character is moved back
    /// to the start of that character.
    pub fn position(&self, byte: u32) -> Position {
        let mut byte = (byte as usize).min(self.src.len());
        while !self.src.is_char_boundary(byte) {
            byte -= 1;
        }
        let line = self.starts.partition_point(|&s| s as usize <= byte) - 1;
        let start = self.starts[line] as usize;
        let column = self.chars_before(byte) - self.chars_before(start);
        Position {
            line: line as u32 + 1,
            column: column as u32 + 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_columns_in_characters() {
        let src = "a\nžë🙂x";
        let idx = LineIndex::new(src);
        let byte = src.find('x').unwrap() as u32;
        assert_eq!(idx.position(byte), Position { line: 2, column: 4 });
        assert_eq!(idx.position(0), Position { line: 1, column: 1 });
    }

    #[test]
    fn handles_crlf() {
        let src = "ab\r\ncd\r\nef";
        let idx = LineIndex::new(src);
        assert_eq!(
            idx.position(src.find('c').unwrap() as u32),
            Position { line: 2, column: 1 }
        );
        assert_eq!(
            idx.position(src.find('f').unwrap() as u32),
            Position { line: 3, column: 2 }
        );
        assert_eq!(idx.position(2), Position { line: 1, column: 3 });
    }

    #[test]
    fn columns_on_long_lines_across_blocks_count_characters() {
        let line = "ab🙂ë".repeat(3000);
        let src = format!("x\n{line}\n{line}");
        let idx = LineIndex::new(&src);
        for (byte, _) in src
            .char_indices()
            .step_by(97)
            .chain(src.char_indices().last())
        {
            let line_start = src[..byte].rfind('\n').map_or(0, |i| i + 1);
            let want = Position {
                line: src[..byte].matches('\n').count() as u32 + 1,
                column: src[line_start..byte].chars().count() as u32 + 1,
            };
            assert_eq!(idx.position(byte as u32), want, "{byte}");
        }
        assert_eq!(
            idx.position(src.len() as u32).column as usize,
            line.chars().count() + 1
        );
    }

    #[test]
    fn offset_past_the_end_is_clamped() {
        let idx = LineIndex::new("ab");
        assert_eq!(idx.position(99), Position { line: 1, column: 3 });
    }
}
