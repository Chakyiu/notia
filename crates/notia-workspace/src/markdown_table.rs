//! Pipe-table recognition and source edits for the editor's table menu.

use std::ops::Range;

use notia_plugin::{EditorChange, EditorSelection, EditorTransaction};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableAction {
    InsertColumnLeft,
    InsertColumnRight,
    DeleteColumn,
    AlignLeft,
    AlignCenter,
    AlignRight,
    InsertRowBelowHeader,
    DeleteCurrentRow,
}

#[derive(Clone, Debug)]
pub struct TableHit {
    table: PipeTable,
    row: usize,
    column: usize,
}

impl TableHit {
    pub fn menu_key(&self) -> (usize, usize, usize) {
        (self.table.rows[0].start, self.row, self.column)
    }

    pub fn column_actions_enabled(&self) -> bool {
        self.column < self.table.column_count
    }

    pub fn delete_row_enabled(&self) -> bool {
        self.row >= 2
    }

    pub fn action_enabled(&self, action: TableAction) -> bool {
        match action {
            TableAction::InsertColumnLeft
            | TableAction::InsertColumnRight
            | TableAction::AlignLeft
            | TableAction::AlignCenter
            | TableAction::AlignRight => self.column_actions_enabled(),
            TableAction::DeleteColumn => {
                self.column_actions_enabled() && self.table.column_count > 1
            }
            TableAction::InsertRowBelowHeader => true,
            TableAction::DeleteCurrentRow => self.delete_row_enabled(),
        }
    }

    /// The first non-whitespace character of the header row, used as the menu's x anchor.
    pub fn header_anchor_range(&self) -> Range<usize> {
        self.table.rows[0]
            .first_non_whitespace
            .clone()
            .unwrap_or(self.table.rows[0].start..self.table.rows[0].start)
    }

    /// The edit for `action`, or `None` when it is disabled or already a no-op.
    pub fn transaction(&self, action: TableAction) -> Option<EditorTransaction> {
        if !self.action_enabled(action) {
            return None;
        }
        match action {
            TableAction::InsertColumnLeft => self.insert_column(false),
            TableAction::InsertColumnRight => self.insert_column(true),
            TableAction::DeleteColumn => self.delete_column(),
            TableAction::AlignLeft => self.align(Alignment::Left),
            TableAction::AlignCenter => self.align(Alignment::Center),
            TableAction::AlignRight => self.align(Alignment::Right),
            TableAction::InsertRowBelowHeader => Some(self.insert_row_below_header()),
            TableAction::DeleteCurrentRow => Some(self.delete_current_row()),
        }
    }

    fn insert_column(&self, right: bool) -> Option<EditorTransaction> {
        let index = self.column + usize::from(right);
        let mut rows = Vec::with_capacity(self.table.rows.len());
        let mut caret_padding = 0;
        for (row_ix, row) in self.table.rows.iter().enumerate() {
            let (blank, padding) = if row_ix == 1 {
                delimiter_cell_like(row, self.column)
            } else {
                blank_cell_like(row, &self.table.rows[1])
            };
            if row_ix == self.row {
                caret_padding = padding;
            }
            let mut cells = row.cells.clone();
            while cells.len() < index {
                cells.push(blank.clone());
            }
            cells.insert(index.min(cells.len()), blank);
            rows.push(cells);
        }
        Some(rebuild_table(
            &self.table,
            rows,
            self.row,
            index,
            caret_padding,
        ))
    }

    fn delete_column(&self) -> Option<EditorTransaction> {
        let column = self.column;
        let remaining = self.table.column_count - 1;
        let mut rows = Vec::with_capacity(self.table.rows.len());
        for row in &self.table.rows {
            let mut cells = row.cells.clone();
            if column < cells.len() {
                cells.remove(column);
            }
            if cells.is_empty() {
                cells.push(blank_cell_like(row, &self.table.rows[1]).0);
            }
            rows.push(cells);
        }
        let target = column.min(remaining - 1);
        let in_row = rows[self.row].len().saturating_sub(1);
        let target = target.min(in_row);
        let padding = caret_padding_in_cell(&rows[self.row][target]);
        Some(rebuild_table(&self.table, rows, self.row, target, padding))
    }

    fn align(&self, alignment: Alignment) -> Option<EditorTransaction> {
        let row = &self.table.rows[1];
        let cell = row.cells.get(self.column)?;
        let parts = DelimiterParts::parse(cell)?;
        let hyphens = "-".repeat(parts.hyphens);
        let replacement = match alignment {
            Alignment::Left => format!(":{hyphens}"),
            Alignment::Center => format!(":{hyphens}:"),
            Alignment::Right => format!("{hyphens}:"),
        };
        let core = &cell[parts.leading..cell.len() - parts.trailing];
        if core == replacement {
            return None;
        }
        let span = &row.cell_spans()[self.column];
        let start = row.start + span.start + parts.leading;
        let end = row.start + span.end - parts.trailing;
        Some(EditorTransaction {
            changes: vec![EditorChange {
                range: start..end,
                text: replacement,
            }],
            selection: None,
        })
    }

    fn insert_row_below_header(&self) -> EditorTransaction {
        let delimiter = &self.table.rows[1];
        let reference = self.table.rows.get(2).unwrap_or(&self.table.rows[0]);
        let (blank, padding) = blank_cell_like(reference, delimiter);
        let cells = vec![blank; self.table.column_count];
        let suffix = if reference.trailing_pipe.is_some() {
            reference.suffix.clone()
        } else {
            String::new()
        };
        let row_text = build_line(&reference.prefix, &cells, &suffix);
        let newline = if delimiter.newline.is_empty() {
            "\n"
        } else {
            delimiter.newline.as_str()
        };
        let (offset, text, caret_base) = if delimiter.newline.is_empty() {
            (delimiter.end, format!("\n{row_text}"), delimiter.end + 1)
        } else {
            (delimiter.end, format!("{row_text}{newline}"), delimiter.end)
        };
        let caret = caret_base + caret_offset_in_row(&reference.prefix, &cells, 0, padding);
        EditorTransaction {
            changes: vec![EditorChange {
                range: offset..offset,
                text,
            }],
            selection: Some(EditorSelection::cursor(caret)),
        }
    }

    fn delete_current_row(&self) -> EditorTransaction {
        let row = &self.table.rows[self.row];
        let (start, end) = if row.newline.is_empty() && row.start > 0 {
            (row.start - row.previous_newline_len, row.end)
        } else {
            (row.start, row.end)
        };
        let target_row = (self.row + 1..self.table.rows.len())
            .find(|ix| *ix >= 2)
            .or_else(|| (2..self.row).next_back())
            .unwrap_or(0);
        let target = &self.table.rows[target_row];
        let column = self.column.min(target.cells.len().saturating_sub(1));
        let padding = caret_padding_in_cell(&target.cells[column]);
        let mut caret =
            target.start + caret_offset_in_row(&target.prefix, &target.cells, column, padding);
        if caret >= end {
            caret -= end - start;
        }
        EditorTransaction {
            changes: vec![EditorChange {
                range: start..end,
                text: String::new(),
            }],
            selection: Some(EditorSelection::cursor(caret)),
        }
    }
}

#[derive(Clone, Debug)]
struct PipeTable {
    rows: Vec<Row>,
    column_count: usize,
}

#[derive(Clone, Debug)]
struct Row {
    start: usize,
    end: usize,
    newline: String,
    previous_newline_len: usize,
    prefix: String,
    suffix: String,
    cells: Vec<String>,
    leading_pipe: Option<usize>,
    trailing_pipe: Option<usize>,
    separators: Vec<(usize, usize)>,
    first_non_whitespace: Option<Range<usize>>,
}

impl Row {
    fn cell_spans(&self) -> Vec<Range<usize>> {
        let mut spans = Vec::with_capacity(self.cells.len());
        let mut position = self.prefix.len();
        for (ix, cell) in self.cells.iter().enumerate() {
            let start = position;
            let end = start + cell.len();
            spans.push(start..end);
            position = end + usize::from(ix + 1 < self.cells.len());
        }
        spans
    }
}

#[derive(Clone, Copy)]
enum Alignment {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug)]
struct Line {
    start: usize,
    end: usize,
    content_end: usize,
    previous_newline_len: usize,
}

pub fn hit_table(text: &str, offset: usize) -> Option<TableHit> {
    if offset > text.len() || !text.is_char_boundary(offset) {
        return None;
    }
    let lines = source_lines(text);
    let code = code_lines(text, &lines);
    let mut line_ix = 0;
    while line_ix + 1 < lines.len() {
        if code[line_ix] || code[line_ix + 1] {
            line_ix += 1;
            continue;
        }
        let Some(header) = parse_row(text, &lines[line_ix], line_ix) else {
            line_ix += 1;
            continue;
        };
        let Some(delimiter) = parse_row(text, &lines[line_ix + 1], line_ix + 1) else {
            line_ix += 1;
            continue;
        };
        if header.cells.len() != delimiter.cells.len()
            || !delimiter
                .cells
                .iter()
                .all(|cell| DelimiterParts::parse(cell).is_some())
        {
            line_ix += 1;
            continue;
        }

        let mut rows = vec![header, delimiter];
        let column_count = rows[0].cells.len();
        let mut next = line_ix + 2;
        while next < lines.len() && !code[next] && has_unescaped_pipe(line_text(text, &lines[next]))
        {
            let Some(row) = parse_row(text, &lines[next], next) else {
                break;
            };
            rows.push(row);
            next += 1;
        }

        for (row_ix, row) in rows.iter().enumerate() {
            if offset >= row.start && offset <= row.end - row.newline.len() {
                let local = offset - row.start;
                let column = column_at(row, local);
                return Some(TableHit {
                    table: PipeTable {
                        rows: rows.clone(),
                        column_count,
                    },
                    row: row_ix,
                    column,
                });
            }
        }
        line_ix = next.max(line_ix + 1);
    }
    None
}

fn source_lines(text: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let rest = &text[start..];
        let newline = rest.find('\n').map(|ix| start + ix);
        let (content_end, end, _) = match newline {
            Some(at) => {
                let cr = usize::from(at > start && text.as_bytes()[at - 1] == b'\r');
                (at - cr, at + 1, 1 + cr)
            }
            None => (text.len(), text.len(), 0),
        };
        let previous_newline_len = if start >= 2 && text[..start].ends_with("\r\n") {
            2
        } else if start >= 1 && text[..start].ends_with('\n') {
            1
        } else {
            0
        };
        lines.push(Line {
            start,
            end,
            content_end,
            previous_newline_len,
        });
        start = end;
    }
    if lines.is_empty() || text.ends_with('\n') {
        lines.push(Line {
            start: text.len(),
            end: text.len(),
            content_end: text.len(),
            previous_newline_len: if text.ends_with("\r\n") { 2 } else { 1 },
        });
    }
    lines
}

fn line_text<'a>(text: &'a str, line: &Line) -> &'a str {
    &text[line.start..line.content_end]
}

fn code_lines(text: &str, lines: &[Line]) -> Vec<bool> {
    let mut code = Vec::with_capacity(lines.len());
    let mut fence = None;
    for line in lines {
        let text = line_text(text, line);
        let indented = text.starts_with("    ") || text.starts_with('\t');
        if let Some((marker, width)) = fence {
            code.push(true);
            if closing_fence(text, marker, width) {
                fence = None;
            }
        } else if let Some(open) = opening_fence(text) {
            code.push(true);
            fence = Some(open);
        } else {
            code.push(indented);
        }
    }
    code
}

fn opening_fence(line: &str) -> Option<(u8, usize)> {
    let spaces = line.bytes().take_while(|byte| *byte == b' ').count();
    if spaces > 3 {
        return None;
    }
    let trimmed = &line[spaces..];
    let marker = *trimmed.as_bytes().first()?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let width = trimmed.bytes().take_while(|byte| *byte == marker).count();
    (width >= 3).then_some((marker, width))
}

fn closing_fence(line: &str, marker: u8, width: usize) -> bool {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return false;
    }
    let count = trimmed.bytes().take_while(|byte| *byte == marker).count();
    count >= width && trimmed[count..].trim().is_empty()
}

fn parse_row(text: &str, line: &Line, _line_ix: usize) -> Option<Row> {
    let row = line_text(text, line);
    let pipes = unescaped_pipes(row);
    if pipes.is_empty() {
        return None;
    }
    let first_non_whitespace = row
        .char_indices()
        .find(|(_, ch)| !ch.is_whitespace())
        .map(|(ix, ch)| line.start + ix..line.start + ix + ch.len_utf8());
    let first_local = first_non_whitespace
        .as_ref()
        .map(|range| range.start - line.start);
    let last_non_whitespace = row
        .char_indices()
        .rev()
        .find(|(_, ch)| !ch.is_whitespace())
        .map(|(ix, _)| ix);
    let leading = first_local
        .filter(|first| *first == pipes[0])
        .map(|_| pipes[0]);
    let trailing = last_non_whitespace
        .filter(|last| Some(*last) == pipes.last().copied() && leading != Some(*last))
        .map(|_| *pipes.last().unwrap());

    let cells_start = leading.map(|pipe| pipe + 1).unwrap_or(0);
    let cells_end = trailing.unwrap_or(row.len());
    if cells_start > cells_end {
        return None;
    }
    let mut cells = Vec::new();
    let mut separators = Vec::new();
    let mut start = cells_start;
    for pipe in pipes.iter().copied() {
        if Some(pipe) == leading
            || (Some(pipe) == trailing && pipe != leading.unwrap_or(usize::MAX))
        {
            continue;
        }
        if pipe < cells_start || pipe >= cells_end {
            continue;
        }
        cells.push(row[start..pipe].to_string());
        separators.push((pipe, cells.len()));
        start = pipe + 1;
    }
    cells.push(row[start..cells_end].to_string());

    Some(Row {
        start: line.start,
        end: line.end,
        newline: text[line.content_end..line.end].to_string(),
        previous_newline_len: line.previous_newline_len,
        prefix: row[..cells_start].to_string(),
        suffix: row[cells_end..].to_string(),
        cells,
        leading_pipe: leading,
        trailing_pipe: trailing,
        separators,
        first_non_whitespace,
    })
}

fn unescaped_pipes(row: &str) -> Vec<usize> {
    row.bytes()
        .enumerate()
        .filter_map(|(ix, byte)| {
            if byte != b'|' || is_escaped(row, ix) {
                return None;
            }
            Some(ix)
        })
        .collect()
}

fn has_unescaped_pipe(row: &str) -> bool {
    !unescaped_pipes(row).is_empty()
}

fn is_escaped(row: &str, pipe: usize) -> bool {
    let mut backslashes = 0;
    for byte in row.as_bytes()[..pipe].iter().rev() {
        if *byte != b'\\' {
            break;
        }
        backslashes += 1;
    }
    backslashes % 2 == 1
}

fn column_at(row: &Row, local: usize) -> usize {
    if row.cells.len() == 1 {
        return 0;
    }
    if row.leading_pipe == Some(local) {
        return 0;
    }
    if row.trailing_pipe == Some(local) {
        return row.cells.len() - 1;
    }
    if let Some((_, right)) = row.separators.iter().find(|(pipe, _)| *pipe == local) {
        return *right;
    }
    let spans = row.cell_spans();
    for (ix, span) in spans.iter().enumerate() {
        let inside = if ix + 1 == spans.len() {
            local >= span.start && local <= span.end
        } else {
            local >= span.start && local < span.end
        };
        if inside {
            return ix;
        }
    }
    if local < spans.first().map(|span| span.start).unwrap_or(0) {
        0
    } else {
        row.cells.len() - 1
    }
}

struct DelimiterParts {
    leading: usize,
    trailing: usize,
    hyphens: usize,
}

impl DelimiterParts {
    fn parse(cell: &str) -> Option<Self> {
        let leading = cell
            .bytes()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count();
        let trailing = cell
            .bytes()
            .rev()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count();
        if leading + trailing > cell.len() {
            return None;
        }
        let core = &cell[leading..cell.len() - trailing];
        let core = core.strip_prefix(':').unwrap_or(core);
        let core = core.strip_suffix(':').unwrap_or(core);
        let hyphens = core.len();
        if hyphens < 3 || !core.bytes().all(|byte| byte == b'-') {
            return None;
        }
        Some(Self {
            leading,
            trailing,
            hyphens,
        })
    }
}

fn padding(cell: &str) -> (usize, usize) {
    (
        cell.bytes()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count(),
        cell.bytes()
            .rev()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count(),
    )
}

fn padding_style(row: &Row) -> Option<(usize, usize)> {
    row.cells
        .iter()
        .find(|cell| !cell.trim().is_empty())
        .map(|cell| padding(cell))
}

fn blank_cell_like(row: &Row, fallback: &Row) -> (String, usize) {
    let (left, right) = padding_style(row)
        .or_else(|| padding_style(fallback))
        .unwrap_or((0, 0));
    (" ".repeat(left + right), left)
}

fn caret_padding_in_cell(cell: &str) -> usize {
    if cell.trim().is_empty() {
        0
    } else {
        padding(cell).0
    }
}

fn delimiter_cell_like(row: &Row, column: usize) -> (String, usize) {
    let reference = row
        .cells
        .get(column)
        .or_else(|| row.cells.first())
        .map(String::as_str)
        .unwrap_or("---");
    let (left, right) = padding(reference);
    let blank = format!("{}---{}", " ".repeat(left), " ".repeat(right));
    (blank, left)
}

fn build_line(prefix: &str, cells: &[String], suffix: &str) -> String {
    let mut line = String::from(prefix);
    for (ix, cell) in cells.iter().enumerate() {
        if ix > 0 {
            line.push('|');
        }
        line.push_str(cell);
    }
    line.push_str(suffix);
    line
}

fn caret_offset_in_row(prefix: &str, cells: &[String], column: usize, padding: usize) -> usize {
    let column = column.min(cells.len().saturating_sub(1));
    let mut offset = prefix.len();
    for cell in cells.iter().take(column) {
        offset += cell.len() + 1;
    }
    offset + padding.min(cells.get(column).map_or(0, |cell| cell.len()))
}

fn rebuild_table(
    table: &PipeTable,
    rows: Vec<Vec<String>>,
    caret_row: usize,
    caret_column: usize,
    caret_padding: usize,
) -> EditorTransaction {
    let start = table.rows[0].start;
    let end = table.rows.last().map_or(start, |row| row.end);
    let mut replacement = String::new();
    let mut caret = start;
    for (ix, (row, cells)) in table.rows.iter().zip(rows).enumerate() {
        if ix == caret_row {
            caret = start
                + replacement.len()
                + caret_offset_in_row(&row.prefix, &cells, caret_column, caret_padding);
        }
        replacement.push_str(&build_line(&row.prefix, &cells, &row.suffix));
        replacement.push_str(&row.newline);
    }
    EditorTransaction {
        changes: vec![EditorChange {
            range: start..end,
            text: replacement,
        }],
        selection: Some(EditorSelection::cursor(caret)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(text: &str, offset: usize, action: TableAction) -> Option<(String, EditorSelection)> {
        let hit = hit_table(text, offset)?;
        let transaction = hit.transaction(action)?;
        Some(
            transaction
                .apply(text, EditorSelection::cursor(offset))
                .unwrap(),
        )
    }

    #[test]
    fn finds_a_table_and_the_pipe_column_rules() {
        let text = "intro\n| Name | Age |\n| --- | --- |\n| Ada | 36 |\noutro";
        let name = text.find("Name").unwrap();
        assert!(hit_table(text, name).is_some());
        let pipe = text.find('|').unwrap();
        assert_eq!(hit_table(text, pipe).unwrap().column, 0);
        let internal = pipe + 1 + text[pipe + 1..].find('|').unwrap();
        assert_eq!(hit_table(text, internal).unwrap().column, 1);
        assert!(hit_table(text, 0).is_none());
    }

    #[test]
    fn ignores_escaped_pipes_fences_and_indented_code() {
        let text = "| a\\|b | c |\n| --- | --- |";
        let hit = hit_table(text, 2).unwrap();
        assert_eq!(hit.column, 0);
        assert!(hit_table("```\n| a |\n| --- |\n```", 5).is_none());
        assert!(hit_table("    | a |\n    | --- |", 8).is_none());
        assert!(hit_table("| a |\n| -- |", 2).is_none());
        assert!(hit_table("| a | b |\n| --- |", 2).is_none());
    }

    #[test]
    fn inserts_a_column_right() {
        let text = "| Name | Age |\n| --- | ---: |\n| Ada | 36 |";
        let offset = text.find("Name").unwrap();
        let (after, selection) = apply(text, offset, TableAction::InsertColumnRight).unwrap();
        assert_eq!(
            after,
            "| Name |  | Age |\n| --- | --- | ---: |\n| Ada |  | 36 |"
        );
        assert_eq!(selection.anchor, selection.head);
        assert!(after[..selection.head].ends_with("| Name | "));
    }

    #[test]
    fn deletes_a_column_and_moves_to_the_right_neighbor() {
        let text = "| Name | Age |\n| --- | --- |\n| Ada | 36 |";
        let offset = text.find("Name").unwrap();
        let (after, selection) = apply(text, offset, TableAction::DeleteColumn).unwrap();
        assert_eq!(after, "| Age |\n| --- |\n| 36 |");
        assert_eq!(
            selection,
            EditorSelection::cursor(after.find("Age").unwrap())
        );
    }

    #[test]
    fn aligns_without_changing_hyphens_or_padding() {
        let text = "| Name |\n|  -----   |\n| Ada |";
        let offset = text.find("Name").unwrap();
        let (after, _) = apply(text, offset, TableAction::AlignCenter).unwrap();
        assert_eq!(after, "| Name |\n|  :-----:   |\n| Ada |");
    }

    #[test]
    fn inserts_a_blank_row_below_the_header() {
        let text = "| Name | Age |\n| --- | --- |\n| Ada | 36 |";
        let offset = text.find("36").unwrap();
        let (after, selection) = apply(text, offset, TableAction::InsertRowBelowHeader).unwrap();
        assert_eq!(
            after,
            "| Name | Age |\n| --- | --- |\n|  |  |\n| Ada | 36 |"
        );
        let row = after.find("|  |  |").unwrap();
        assert_eq!(selection, EditorSelection::cursor(row + 2));
    }

    #[test]
    fn deletes_only_body_rows() {
        let text = "| Name |\n| --- |\n| Ada |\n| Bob |";
        let body = text.find("Ada").unwrap();
        let (after, selection) = apply(text, body, TableAction::DeleteCurrentRow).unwrap();
        assert_eq!(after, "| Name |\n| --- |\n| Bob |");
        assert_eq!(
            selection,
            EditorSelection::cursor(after.find("Bob").unwrap())
        );

        let header = after.find("Name").unwrap();
        assert!(apply(&after, header, TableAction::DeleteCurrentRow).is_none());
    }

    #[test]
    fn treats_short_rows_as_missing_without_touching_extra_cells() {
        let text = "| A | B | C |\n| --- | --- | --- |\n| one |\n| 1 | 2 | 3 | 4 |";
        let offset = text.find('B').unwrap();
        let (after, _) = apply(text, offset, TableAction::InsertColumnLeft).unwrap();
        assert!(after.contains("| one |  |"));
        assert!(after.contains("| 1 |  | 2 | 3 | 4 |"));
    }

    #[test]
    fn disables_column_actions_in_extra_cells() {
        let text = "| A |\n| --- |\n| one | extra |";
        let offset = text.find("extra").unwrap();
        let hit = hit_table(text, offset).unwrap();
        assert!(!hit.action_enabled(TableAction::InsertColumnLeft));
        assert!(!hit.action_enabled(TableAction::AlignLeft));
    }

    #[test]
    fn disables_delete_column_for_a_one_column_table() {
        let hit = hit_table("| A |\n| --- |\n| one |", 2).unwrap();
        assert!(!hit.action_enabled(TableAction::DeleteColumn));
    }

    #[test]
    fn deleting_the_only_body_row_leaves_an_empty_table() {
        let text = "| Name |\n| --- |\n| Ada |";
        let body = text.find("Ada").unwrap();
        let (after, selection) = apply(text, body, TableAction::DeleteCurrentRow).unwrap();
        assert_eq!(after, "| Name |\n| --- |");
        assert_eq!(
            selection,
            EditorSelection::cursor(after.find("Name").unwrap())
        );
    }

    #[test]
    fn alignment_that_is_already_present_is_a_noop() {
        let text = "| Name |\n| :---: |\n| Ada |";
        let hit = hit_table(text, text.find("Name").unwrap()).unwrap();
        assert!(hit.transaction(TableAction::AlignCenter).is_none());
    }

    #[test]
    fn structural_edits_keep_escaped_pipes_in_cell_text() {
        let text = "| a\\|b | c |\n| --- | --- |\n| x\\|y | z |";
        let offset = text.find('c').unwrap();
        let (after, _) = apply(text, offset, TableAction::DeleteColumn).unwrap();
        assert_eq!(after, "| a\\|b |\n| --- |\n| x\\|y |");
    }
}
