//! Splits a note's Markdown source into editable blocks for preview editing.
//!
//! The split is line-based and follows the blocks the reading view renders:
//! a paragraph or heading is one block, a list item keeps its continuation
//! and nested lines, and a table, fenced code block or callout stays whole.
//! The split is a heuristic — it only decides how much source one inline
//! editing session holds, so a mismatch with the renderer costs nothing but
//! a slightly wider or narrower editing session.

use std::ops::Range;

/// A block of Markdown source, as an inclusive range of 0-based line numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceBlock {
    pub start_line: usize,
    /// The last line of the block, inclusive.
    pub end_line: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Line {
    Blank,
    FenceOpen(char, usize),
    FenceClose,
    Heading,
    Rule,
    Quote,
    /// A list marker line, with the indentation of the marker in columns.
    ListItem(usize),
    Plain,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Paragraph lines and anything not otherwise classified. Plain lines
    /// extend it, so a table, whose rows are plain lines here, stays whole.
    Run,
    Quote,
    /// A list item; continuation lines are indented past the marker.
    List(usize),
    Fence,
}

fn classify(line: &str, fence: Option<(char, usize)>) -> Line {
    let trimmed = line.trim_start();
    if let Some((marker, len)) = fence {
        let run = trimmed.chars().take_while(|&ch| ch == marker).count();
        if run >= len && trimmed[run..].trim().is_empty() {
            return Line::FenceClose;
        }
        return Line::Plain;
    }
    if line.trim().is_empty() {
        return Line::Blank;
    }
    if let Some(open) = fence_open(trimmed) {
        return Line::FenceOpen(open.0, open.1);
    }
    if is_heading(trimmed) {
        return Line::Heading;
    }
    if is_rule(trimmed) {
        return Line::Rule;
    }
    if trimmed.starts_with('>') {
        return Line::Quote;
    }
    let indent = line.len() - trimmed.len();
    if let Some(indent) = list_item(line, indent) {
        return Line::ListItem(indent);
    }
    Line::Plain
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn fence_open(line: &str) -> Option<(char, usize)> {
    let marker = line.chars().next().filter(|ch| *ch == '`' || *ch == '~')?;
    let len = line.chars().take_while(|&ch| ch == marker).count();
    (len >= 3 && !(marker == '`' && line[len..].contains('`'))).then_some((marker, len))
}

fn is_heading(trimmed: &str) -> bool {
    let hashes = trimmed.chars().take_while(|&ch| ch == '#').count();
    (1..=6).contains(&hashes) && trimmed[hashes..].chars().next().is_none_or(|ch| ch == ' ')
}

fn is_rule(trimmed: &str) -> bool {
    let mut chars = trimmed.chars().filter(|ch| !ch.is_whitespace());
    let Some(first) = chars.next() else {
        return false;
    };
    matches!(first, '-' | '*' | '_') && chars.clone().all(|ch| ch == first) && chars.count() >= 2
}

/// Whether the line opens a list item, with the marker's indentation.
fn list_item(line: &str, indent: usize) -> Option<usize> {
    if indent >= 4 {
        return None;
    }
    let trimmed = &line[indent..];
    let mut chars = trimmed.chars();
    let unordered = matches!(chars.next(), Some('-' | '*' | '+'))
        && chars.next().is_none_or(|ch| ch == ' ' || ch == '\t');
    if unordered {
        return Some(indent);
    }
    let digits = trimmed.chars().take_while(|ch| ch.is_ascii_digit()).count();
    if (1..=9).contains(&digits) {
        let rest = &trimmed[digits..];
        if rest.starts_with(". ") || rest.starts_with(") ") || rest == "." || rest == ")" {
            return Some(indent);
        }
    }
    None
}

/// The blocks of `source`, in order. Blank lines belong to no block.
pub fn source_blocks(source: &str) -> Vec<SourceBlock> {
    let lines: Vec<&str> = source.lines().collect();
    let mut blocks = Vec::new();
    let mut open: Option<(usize, Kind)> = None;
    let mut fence: Option<(char, usize)> = None;

    for (number, text) in lines.iter().enumerate() {
        let line = classify(text, fence);
        match line {
            Line::Blank => {
                if let Some((start, _)) = open.take() {
                    blocks.push(SourceBlock {
                        start_line: start,
                        end_line: number.saturating_sub(1),
                    });
                }
            }
            Line::FenceClose => {
                fence = None;
                if let Some((start, _)) = open.take() {
                    blocks.push(SourceBlock {
                        start_line: start,
                        end_line: number,
                    });
                }
            }
            Line::FenceOpen(marker, len) => {
                if let Some((start, _)) = open.take() {
                    blocks.push(SourceBlock {
                        start_line: start,
                        end_line: number.saturating_sub(1),
                    });
                }
                fence = Some((marker, len));
                open = Some((number, Kind::Fence));
            }
            Line::Heading | Line::Rule => {
                if let Some((start, _)) = open.take() {
                    blocks.push(SourceBlock {
                        start_line: start,
                        end_line: number.saturating_sub(1),
                    });
                }
                blocks.push(SourceBlock {
                    start_line: number,
                    end_line: number,
                });
            }
            Line::Quote => match open {
                Some((_, Kind::Quote)) => {}
                Some((_, Kind::List(base))) if indent_of(text) > base => {}
                _ => {
                    if let Some((start, _)) = open.take() {
                        blocks.push(SourceBlock {
                            start_line: start,
                            end_line: number.saturating_sub(1),
                        });
                    }
                    open = Some((number, Kind::Quote));
                }
            },
            Line::ListItem(indent) => match open {
                Some((_, Kind::List(base))) if indent > base => {}
                _ => {
                    if let Some((start, _)) = open.take() {
                        blocks.push(SourceBlock {
                            start_line: start,
                            end_line: number.saturating_sub(1),
                        });
                    }
                    open = Some((number, Kind::List(indent)));
                }
            },
            Line::Plain => match open {
                // Inside a fence every line is content; a quote's paragraph
                // continues lazily; a run absorbs plain lines, which is what
                // keeps a table's rows in one block.
                Some((_, Kind::Fence | Kind::Quote | Kind::Run)) => {}
                Some((_, Kind::List(base))) if indent_of(text) > base => {}
                _ => {
                    if let Some((start, _)) = open.take() {
                        blocks.push(SourceBlock {
                            start_line: start,
                            end_line: number.saturating_sub(1),
                        });
                    }
                    open = Some((number, Kind::Run));
                }
            },
        }
    }
    if let Some((start, _)) = open.take() {
        blocks.push(SourceBlock {
            start_line: start,
            end_line: lines.len().saturating_sub(1),
        });
    }
    blocks.retain(|block| block.end_line >= block.start_line);
    blocks
}

/// The block holding 0-based `line`, or the nearest block before it.
pub fn block_at(blocks: &[SourceBlock], line: usize) -> Option<SourceBlock> {
    blocks
        .iter()
        .copied()
        .find(|block| block.start_line <= line && line <= block.end_line)
        .or_else(|| {
            blocks
                .iter()
                .copied()
                .filter(|b| b.start_line <= line)
                .last()
        })
        .or_else(|| blocks.first().copied())
}

/// The byte range of `source` covering `lines` (inclusive), excluding the
/// final line's line break.
pub fn byte_range_of_lines(source: &str, lines: Range<usize>) -> Range<usize> {
    let mut start = source.len();
    let mut end = source.len();
    for (number, text) in source.lines().enumerate() {
        if number == lines.start {
            start = text.as_ptr() as usize - source.as_ptr() as usize;
        }
        if number + 1 == lines.end {
            end = text.as_ptr() as usize - source.as_ptr() as usize + text.len();
            break;
        }
    }
    if lines.start >= source.lines().count() {
        start = source.len();
        end = source.len();
    }
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(source: &str) -> Vec<(usize, usize)> {
        source_blocks(source)
            .iter()
            .map(|block| (block.start_line, block.end_line))
            .collect()
    }

    #[test]
    fn paragraphs_split_at_blank_lines() {
        assert_eq!(blocks("one\ntwo\n\nthree\n"), vec![(0, 1), (3, 3)]);
    }

    #[test]
    fn headings_and_rules_stand_alone() {
        assert_eq!(
            blocks("intro\n# Title\nbody\n---\nend"),
            vec![(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)]
        );
    }

    #[test]
    fn fenced_code_stays_whole_even_across_blanks() {
        assert_eq!(
            blocks("before\n```\ncode\n\nmore\n```\nafter"),
            vec![(0, 0), (1, 5), (6, 6)]
        );
    }

    #[test]
    fn unclosed_fence_runs_to_the_end() {
        assert_eq!(blocks("```\ncode\n"), vec![(0, 1)]);
    }

    #[test]
    fn list_items_keep_nested_lines() {
        let source = "- one\n  continued\n  - nested\n- two\n1. ordered\n2. next";
        assert_eq!(blocks(source), vec![(0, 2), (3, 3), (4, 4), (5, 5)]);
    }

    #[test]
    fn quotes_group_and_continue_lazily() {
        assert_eq!(blocks("> [!note]\n> body\n\ntail"), vec![(0, 1), (3, 3)]);
        // A plain line right after a quote is its lazy continuation.
        assert_eq!(blocks("> quote\nlazy"), vec![(0, 1)]);
    }

    #[test]
    fn tables_group_as_runs() {
        assert_eq!(
            blocks("| a | b |\n|---|---|\n| 1 | 2 |\n\nnext"),
            vec![(0, 2), (4, 4)]
        );
    }

    #[test]
    fn empty_source_has_no_blocks() {
        assert!(blocks("").is_empty());
        assert!(blocks("\n\n").is_empty());
    }

    #[test]
    fn block_at_finds_containing_and_nearest() {
        let source = source_blocks("one\n\nthree\nfour");
        assert_eq!(block_at(&source, 0).unwrap().start_line, 0);
        // A blank line maps to the block before it.
        assert_eq!(block_at(&source, 1).unwrap().start_line, 0);
        assert_eq!(block_at(&source, 3).unwrap().end_line, 3);
    }

    #[test]
    fn byte_ranges_cover_whole_lines() {
        let source = "a\nb1\nb2\nc";
        assert_eq!(&source[byte_range_of_lines(source, 1..3)], "b1\nb2");
        assert_eq!(&source[byte_range_of_lines(source, 0..1)], "a");
        assert_eq!(&source[byte_range_of_lines(source, 3..4)], "c");
    }
}
