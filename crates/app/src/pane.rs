//! A text area driven by the vim engine. Only the visible lines are laid
//! out, so a 10 MB response scrolls as fast as a short one.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{canvas, div, prelude::*, px, rgb, Bounds, Div, HighlightStyle, Pixels, Point, SharedString, StyledText};
use qurir_core::highlight::{highlight_line, Language, LineState, Spans, Token};
use qurir_core::vars::Vars;
use qurir_vim::{Editor, Mode, Pos};

use crate::theme::Theme;

/// Characters drawn per line. Longer lines are cut, which keeps a minified
/// one-line body from stalling a frame.
const MAX_COLS: usize = 2_000;
/// Completion rows shown at once.
const MENU_ROWS: usize = 8;
/// Monospace advance as a share of the font size (Lilex, Consolas, Cascadia ≈ 0.6).
const CHAR_WIDTH: f32 = 0.6;
/// Table columns: the checkbox, the remove button, and a cell's inner padding.
const CHECK_W: f32 = 28.;
const REMOVE_W: f32 = 26.;
const CELL_PAD: f32 = 6.;

/// Show the text as a key/value table: one row per line, split at
/// `separator`. A `#` line is a row switched off. The text stays the
/// source, so vim, undo and completion work in the cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Table {
    pub separator: char,
    /// The names are given (auth fields): no checkbox, add or remove.
    pub fixed_names: bool,
    pub name_title: &'static str,
    pub value_title: &'static str,
    pub add_hint: &'static str,
}

/// What a click on a table lands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableHit {
    /// The checkbox of line n.
    Toggle(usize),
    /// The remove button of line n.
    Remove(usize),
    /// The "add" row.
    Add,
    /// The value cell of a line with no separator yet.
    StartValue(usize),
    /// Text in a cell.
    Text(Pos),
}

/// Where a table row's parts are, in char columns.
struct Cells {
    disabled: bool,
    has_separator: bool,
    name: (usize, usize),
    value: (usize, usize),
}

impl Cells {
    fn of(line: &str, separator: char) -> Self {
        let chars: Vec<char> = line.chars().collect();
        let skip_spaces = |mut i: usize| {
            while chars.get(i) == Some(&' ') {
                i += 1;
            }
            i
        };
        let mut i = skip_spaces(0);
        let disabled = chars.get(i) == Some(&'#');
        if disabled {
            i = skip_spaces(i + 1);
        }
        let len = chars.len();
        match chars[i..].iter().position(|&c| c == separator) {
            Some(p) => Self { disabled, has_separator: true, name: (i, i + p), value: (skip_spaces(i + p + 1), len) },
            None => Self { disabled, has_separator: false, name: (i, len), value: (len, len) },
        }
    }

    /// Whether a cursor at `col` is drawn in the value cell.
    fn cursor_in_value(&self, col: usize) -> bool {
        self.has_separator && col >= self.value.0
    }
}

pub struct TextPane {
    pub editor: Editor,
    pub language: Language,
    /// No gutter, no line wrapping of Enter (the URL bar).
    pub single_line: bool,
    /// Long lines continue on the next rows instead of scrolling sideways.
    pub wrap: bool,
    /// Drawn as a key/value table instead of lines.
    pub table: Option<Table>,
    /// Pixels across, from the last [`TextPane::fit`].
    width: f32,
    /// Characters that fit across, from the last [`TextPane::fit`].
    cols: usize,
    /// With `wrap`, the first row of the top line that is shown (a line can
    /// be taller than the pane).
    top_row: usize,
    /// The top line `top_row` belongs to.
    top_line: usize,
    /// Colours of drawn lines, kept until the text or language changes, so
    /// a long line is scanned once per edit rather than once per frame.
    highlights: RefCell<Highlights>,
    /// Where the text was last drawn, to turn a mouse position into a
    /// line and column. Written while painting, read on click.
    layout: Rc<Cell<Option<Layout>>>,
}

#[derive(Debug, Clone, Copy)]
pub struct Layout {
    pub bounds: Bounds<Pixels>,
    /// Where the text starts, after the line numbers.
    pub text_left: f32,
    pub line_height: f32,
    /// The font's real character width, measured.
    pub char_width: f32,
}

#[derive(Default)]
struct Highlights {
    version: u64,
    language: Option<Language>,
    lines: HashMap<usize, Rc<Spans>>,
}

/// Lines kept coloured; scrolling far away starts over instead of growing.
const HIGHLIGHT_CACHE_LINES: usize = 1_024;

/// Everything about the surroundings a pane needs to draw itself.
pub struct Look<'a> {
    pub theme: &'a Theme,
    pub font: SharedString,
    pub font_size: f32,
    pub line_height: f32,
    pub focused: bool,
    pub cursor_on: bool,
    pub relative_numbers: bool,
    pub flash: Option<(Pos, Pos)>,
    /// Defined variables: a `{{name}}` not in here shows in the error colour.
    pub vars: Option<&'a Vars>,
}

const GUTTER_PAD: f32 = 12.;

impl TextPane {
    pub fn new(text: &str, language: Language) -> Self {
        Self::with(Editor::new(text), language, false)
    }

    pub fn read_only(text: &str, language: Language) -> Self {
        Self::with(Editor::read_only(text), language, false)
    }

    pub fn single_line(text: &str) -> Self {
        Self::with(Editor::new(text), Language::Plain, true)
    }

    fn with(editor: Editor, language: Language, single_line: bool) -> Self {
        Self {
            editor,
            language,
            single_line,
            wrap: false,
            table: None,
            width: 400.,
            cols: 80,
            top_row: 0,
            top_line: 0,
            highlights: RefCell::default(),
            layout: Rc::default(),
        }
    }

    pub fn is_table(&self) -> bool {
        self.table.is_some() && !self.single_line
    }

    fn wrapping(&self) -> bool {
        self.wrap && !self.single_line && self.table.is_none()
    }

    /// Screen rows line `n` takes.
    fn rows_of(&self, n: usize) -> usize {
        if self.wrapping() {
            self.editor.buffer.line_len(n).div_ceil(self.cols).max(1)
        } else {
            1
        }
    }

    /// What each screen row shows: `(line, row within the line)`.
    fn screen_rows(&self) -> Vec<(usize, usize)> {
        let count = self.editor.buffer.line_count();
        let mut rows = Vec::with_capacity(self.editor.view_lines());
        let (mut line, mut row) = (self.editor.scroll_top(), if self.wrapping() { self.top_row } else { 0 });
        while rows.len() < self.editor.view_lines() && line < count {
            rows.push((line, row));
            row += 1;
            if row >= self.rows_of(line) {
                (line, row) = (line + 1, 0);
            }
        }
        rows
    }

    /// The first column row `row` of a line shows.
    fn row_start(&self, row: usize) -> usize {
        if self.wrapping() {
            row * self.cols
        } else {
            self.editor.scroll_left()
        }
    }

    #[cfg(test)]
    pub fn layout_for_tests(&self) -> Option<Layout> {
        self.layout.get()
    }

    #[cfg(test)]
    pub fn screen_rows_for_tests(&self) -> Vec<(usize, usize)> {
        self.screen_rows()
    }

    /// The text position under a window point, if the pane has been drawn.
    /// Points past a line's end land on its end; below the text, on the last line.
    pub fn position_at(&self, point: Point<Pixels>) -> Option<Pos> {
        if self.table.is_some() && !self.single_line {
            return match self.table_hit(point)? {
                TableHit::Text(pos) => Some(pos),
                TableHit::StartValue(n) => Some(Pos::new(n, self.editor.buffer.line_len(n))),
                _ => None,
            };
        }
        let layout = self.layout.get()?;
        let y = f32::from(point.y - layout.bounds.origin.y);
        let x = f32::from(point.x - layout.bounds.origin.x) - layout.text_left;
        let rows = self.screen_rows();
        let index = ((y / layout.line_height).floor().max(0.) as usize).min(rows.len().saturating_sub(1));
        let (line, row) = rows.get(index).copied().unwrap_or((self.editor.buffer.last_line(), 0));
        let mut col = self.row_start(row) + (x / layout.char_width).round().max(0.) as usize;
        if self.wrapping() {
            // Past the end of a wrapped row lands on its last character.
            col = col.min((row + 1) * self.cols - 1);
        }
        Some(Pos::new(line, col.min(self.editor.buffer.line_len(line))))
    }

    /// Colours for line `n`, from the cache when the text hasn't changed.
    fn spans(&self, n: usize) -> Rc<Spans> {
        let mut cache = self.highlights.borrow_mut();
        let version = self.editor.version();
        if cache.version != version || cache.language != Some(self.language) || cache.lines.len() >= HIGHLIGHT_CACHE_LINES {
            cache.lines.clear();
            cache.version = version;
            cache.language = Some(self.language);
        }
        let line = self.editor.buffer.line(n);
        let language = self.language;
        cache.lines.entry(n).or_insert_with(|| Rc::new(highlight_line(line, language, &mut LineState::default()))).clone()
    }

    pub fn text(&self) -> String {
        self.editor.text()
    }

    /// Size the editor's view from the pixels the pane gets.
    pub fn fit(&mut self, width: f32, lines: usize, font_size: f32) {
        self.width = width;
        if self.table.is_some() && !self.single_line {
            // A header row on top and the "add" row under the rows; cells
            // scroll themselves, so the editor never scrolls sideways.
            self.top_row = 0;
            self.editor.set_view_cols(usize::MAX / 4);
            self.editor.set_view_lines(lines.saturating_sub(2).max(1));
            return;
        }
        let estimate = font_size * CHAR_WIDTH;
        let gutter = if self.single_line { 0. } else { self.gutter_chars() as f32 * estimate + 8. };
        // The measured width from the last frame, once there is one.
        let char_w = self.layout.get().map_or(estimate, |l| l.char_width).max(1.);
        self.cols = ((width - gutter) / char_w).floor().max(1.) as usize;
        self.editor.set_view_lines(lines);
        if !self.wrapping() {
            self.top_row = 0;
            self.editor.set_view_cols(self.cols);
            return;
        }
        // Wrapped: nothing scrolls sideways, and the cursor's row must be on
        // screen even when the lines above it are tall.
        self.editor.set_view_cols(usize::MAX / 4);
        if self.editor.scroll_top() != self.top_line {
            // Scrolled (wheel, Ctrl-e, a jump): start at the line's first row.
            self.top_row = 0;
        }
        let cursor = self.editor.cursor();
        let cursor_row = cursor.col / self.cols;
        let top = self.editor.scroll_top();
        if cursor.line == top {
            self.top_row = self.top_row.min(cursor_row);
        }
        self.top_row = self.top_row.min(self.rows_of(top) - 1);
        if cursor.line >= top {
            // Rows from the top of the screen down to the cursor's row; if
            // that's more than fit, move the top down by the difference.
            let above: usize = (top..cursor.line).map(|n| self.rows_of(n)).sum();
            // (`top_row` is at most `above + cursor_row`: subtract last.)
            let needed = above + cursor_row + 1 - self.top_row;
            self.top_row += needed.saturating_sub(lines);
            while self.top_row >= self.rows_of(self.editor.scroll_top()) && self.editor.scroll_top() < cursor.line {
                self.top_row -= self.rows_of(self.editor.scroll_top());
                self.editor.scroll_by(1);
            }
        }
        self.top_line = self.editor.scroll_top();
    }

    fn gutter_chars(&self) -> usize {
        self.editor.buffer.line_count().to_string().len().max(3) + 1
    }

    pub fn render(&self, look: &Look) -> Div {
        if self.table.is_some() && !self.single_line {
            return self.render_table(look);
        }
        let gutter = !self.single_line;
        let gutter_chars = self.gutter_chars();
        let char_w = look.font_size * CHAR_WIDTH;
        let rows = self.screen_rows();

        let lines = rows.iter().map(|&(n, row)| {
            let line = div().flex().flex_row().h(px(look.line_height)).whitespace_nowrap().overflow_hidden();
            let line = match (gutter, row) {
                (false, _) => line,
                (true, 0) => line.child(self.line_number(n, gutter_chars, char_w, look)),
                // A wrapped line's later rows have no number.
                (true, _) => line.child(div().flex_shrink_0().w(px(gutter_chars as f32 * char_w + GUTTER_PAD))),
            };
            line.child(self.line_text(n, row, look))
        });

        let text_left = if gutter { gutter_chars as f32 * char_w + GUTTER_PAD } else { 0. };
        let measure = self.measure(look, text_left);

        let mut area = div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .font_family(look.font.clone())
            .text_size(px(look.font_size))
            .line_height(px(look.line_height))
            .text_color(rgb(look.theme.fg))
            .child(measure)
            .children(lines);

        if look.focused {
            if let Some(menu) = self.completion_menu(look, &rows, if gutter { gutter_chars } else { 0 }, char_w) {
                area = area.child(menu);
            }
        }
        area
    }

    fn line_number(&self, n: usize, width: usize, char_w: f32, look: &Look) -> Div {
        let cursor_line = self.editor.cursor().line;
        let active = n == cursor_line;
        let (label, color) = if active || !look.relative_numbers {
            (n + 1, if active { look.theme.fg } else { look.theme.muted })
        } else {
            (n.abs_diff(cursor_line), look.theme.muted)
        };
        div()
            .flex_shrink_0()
            .w(px(width as f32 * char_w + GUTTER_PAD))
            .pr(px(GUTTER_PAD))
            .flex()
            .justify_end()
            .text_color(rgb(color))
            .when(!active, |d| d.opacity(0.45))
            .child(label.to_string())
    }

    /// Records where the text lands, for mouse clicks. Costs one cached
    /// font lookup per frame.
    fn measure(&self, look: &Look, text_left: f32) -> gpui::Canvas<()> {
        self.measure_with_row_height(look, text_left, look.line_height)
    }

    fn measure_with_row_height(&self, look: &Look, text_left: f32, line_height: f32) -> gpui::Canvas<()> {
        let layout = self.layout.clone();
        let (font, font_size) = (look.font.clone(), look.font_size);
        canvas(
            move |bounds, window, _| {
                let text = window.text_system();
                let id = text.resolve_font(&gpui::font(font));
                let char_width = text.advance(id, px(font_size), 'm').map_or(font_size * CHAR_WIDTH, |s| f32::from(s.width));
                layout.set(Some(Layout { bounds, text_left, line_height, char_width }));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }

    /// One screen row of line `n` (`row` > 0 only when wrapping) as runs of
    /// same-styled text, plus the cursor.
    fn line_text(&self, n: usize, row: usize, look: &Look) -> Div {
        let left = self.row_start(row);
        let width = self.cols.min(MAX_COLS);
        // Unwrapped, one more character is drawn so a cut glyph shows at the edge.
        let drawn = if self.wrapping() { width } else { width + 1 };
        let cursor = self.editor.cursor();
        let cursor_at = (look.focused && look.cursor_on && cursor.line == n).then_some(cursor.col);
        let len = self.editor.buffer.line_len(n);
        let mut pieces = self.pieces(n, left, drawn, len, look, cursor_at);
        if len == 0 && in_range(self.editor.selection(), Pos::new(n, 0)) && cursor_at.is_none() {
            push_char(&mut pieces, ' ', look.theme.fg, Some(look.theme.selection));
        }
        draw_pieces(pieces, look)
    }

    /// Up to `count` characters of line `n` from column `from`, coloured,
    /// with search matches, selection, yank flash, unknown `{{variables}}`
    /// and the cursor (at column `cursor_at`, also just past the end).
    /// Only that slice is walked, however long the line is.
    fn pieces(&self, n: usize, from: usize, count: usize, end: usize, look: &Look, cursor_at: Option<usize>) -> Vec<Piece> {
        let theme = look.theme;
        let editor = &self.editor;
        let line = editor.buffer.line(n);
        let spans = self.spans(n);
        let selection = editor.selection();
        let bar_cursor = matches!(editor.mode(), Mode::Insert);
        let start = editor.buffer.byte_index(n, from);
        let visible = &line[start..];
        let matches = search_matches(visible, editor.search_pattern(), count);

        let mut pieces: Vec<Piece> = Vec::new();
        let mut span = spans.partition_point(|s| s.1 <= start).min(spans.len().saturating_sub(1));
        // Whether the current `{{variable}}` span has no value (worked out
        // once per span, not per character).
        let mut unknown: Option<(usize, bool)> = None;
        let mut drawn = 0;
        for (i, (offset, ch)) in visible.char_indices().take(count).enumerate() {
            let (col, byte) = (from + i, start + offset);
            while span + 1 < spans.len() && spans[span].1 <= byte {
                span += 1;
            }
            let token = spans.get(span).map_or(Token::Plain, |s| s.2);
            let pos = Pos::new(n, col);
            let mut fg = token_color(theme, token);
            if token == Token::Variable {
                if let (Some(vars), Some(&(s, e, _))) = (look.vars, spans.get(span)) {
                    let missing = match unknown {
                        Some((at, missing)) if at == span => missing,
                        _ => {
                            let missing = !is_known(variable_name(&line[s..e]), vars);
                            unknown = Some((span, missing));
                            missing
                        }
                    };
                    if missing {
                        fg = theme.error;
                    }
                }
            }
            let mut bg = None;
            if matches.iter().any(|&(s, e)| s <= i && i < e) {
                bg = Some(theme.search_match);
                fg = theme.bg;
            }
            if in_range(selection, pos) {
                bg = Some(theme.selection);
            }
            if in_range(look.flash, pos) {
                bg = Some(theme.yank);
                fg = theme.bg;
            }
            if cursor_at == Some(col) {
                if bar_cursor {
                    pieces.push(Piece::Bar);
                } else {
                    bg = Some(theme.cursor);
                    fg = theme.bg;
                }
            }
            push_char(&mut pieces, ch, fg, bg);
            drawn = i + 1;
        }
        // The cursor just past the last character, when that is the end
        // of what this slice shows (a wrapped row hands it to the next row).
        if cursor_at == Some(from + drawn) && from + drawn == end {
            if bar_cursor {
                pieces.push(Piece::Bar);
            } else {
                push_char(&mut pieces, ' ', theme.bg, Some(theme.cursor));
            }
        }
        pieces
    }

    // ============================================================ table

    /// Rows that fit under the header and above the "add" row.
    fn table_rows(&self) -> std::ops::Range<usize> {
        let top = self.editor.scroll_top();
        top..(top + self.editor.view_lines()).min(self.editor.buffer.line_count())
    }

    fn name_width(&self) -> f32 {
        ((self.width - CHECK_W - REMOVE_W) * 0.38).max(80.)
    }

    /// Characters that fit in a cell `width` pixels wide.
    fn cell_chars(&self, width: f32) -> usize {
        let char_w = self.layout.get().map_or(14. * CHAR_WIDTH, |l| l.char_width).max(1.);
        (((width - 2. * CELL_PAD) / char_w).floor() as usize).max(1)
    }

    /// Where a cell's text starts showing: past its start only when the
    /// cursor is in it and would be off the edge.
    fn cell_scroll(&self, n: usize, cells: &Cells, value: bool, capacity: usize) -> usize {
        let cursor = self.editor.cursor();
        let (start, _) = if value { cells.value } else { cells.name };
        if cursor.line != n || cells.cursor_in_value(cursor.col) != value {
            return start;
        }
        start + cursor.col.saturating_sub(start).saturating_sub(capacity.saturating_sub(1))
    }

    fn render_table(&self, look: &Look) -> Div {
        let Some(table) = self.table else { return div() };
        let theme = look.theme;
        let lh = (look.line_height + 8.).round().max(30.);
        let name_w = self.name_width();
        let value_w = (self.width - CHECK_W - REMOVE_W - name_w).max(40.);
        let (name_cap, value_cap) = (self.cell_chars(name_w), self.cell_chars(value_w));
        let cursor = self.editor.cursor();
        let show_cursor = look.focused && look.cursor_on;
        let ui = look.font_size;

        let header = div()
            .flex()
            .items_center()
            .h(px(lh))
            .bg(rgb(theme.panel))
            .text_size(px(12.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(rgb(theme.muted))
            .border_b_1()
            .border_color(rgb(theme.strong_border))
            .child(div().w(px(CHECK_W)).h_full().flex_shrink_0())
            .child(
                div()
                    .w(px(name_w))
                    .h_full()
                    .flex_shrink_0()
                    .px(px(CELL_PAD))
                    .flex()
                    .items_center()
                    .border_r_1()
                    .border_color(rgb(theme.strong_border))
                    .child(table.name_title),
            )
            .child(div().flex_1().h_full().px(px(CELL_PAD)).flex().items_center().child(table.value_title));

        let rows = self.table_rows().map(|n| {
            let cells = Cells::of(self.editor.buffer.line(n), table.separator);
            let cursor_col = (show_cursor && cursor.line == n).then_some(cursor.col);
            let cell = |value: bool, capacity: usize| {
                let from = self.cell_scroll(n, &cells, value, capacity);
                let (_, end) = if value { cells.value } else { cells.name };
                // The cursor in this cell; on the gap between the parts it
                // shows at the end of the name.
                let at = cursor_col.filter(|&c| cells.cursor_in_value(c) == value).map(|c| c.clamp(from, end.max(from)));
                let mut pieces = self.pieces(n, from, end.saturating_sub(from).min(capacity + 1), end, look, at);
                if cells.disabled {
                    for piece in &mut pieces {
                        if let Piece::Text { runs, .. } = piece {
                            runs.iter_mut().filter(|r| r.bg.is_none()).for_each(|r| r.fg = theme.muted);
                        }
                    }
                }
                draw_pieces(pieces, look)
            };
            let checkbox = if cells.disabled {
                div().size(px(15.)).rounded(px(4.)).border_1().border_color(rgb(theme.strong_border))
            } else {
                div()
                    .size(px(15.))
                    .rounded(px(4.))
                    .bg(rgb(theme.focus_ring))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::icons::Icon::Check.draw(11., theme.bg))
            };
            let row_group = SharedString::from(format!("kv-row-{n}"));
            div()
                .group(row_group.clone())
                .flex()
                .items_center()
                .h(px(lh))
                .border_b_1()
                .border_color(rgb(theme.strong_border))
                .hover(|d| d.bg(rgb(theme.panel)))
                .when(cursor.line == n && look.focused, |d| d.bg(rgb(theme.surface)))
                .child(
                    div()
                        .w(px(CHECK_W))
                        .h_full()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(!table.fixed_names, |d| d.cursor_pointer().child(checkbox)),
                )
                .child(
                    div()
                        .w(px(name_w))
                        .h_full()
                        .flex_shrink_0()
                        .px(px(CELL_PAD))
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .border_r_1()
                        .border_color(rgb(theme.strong_border))
                        .when(table.fixed_names, |d| d.text_color(rgb(theme.muted)))
                        .child(cell(false, name_cap)),
                )
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .min_w(px(0.))
                        .px(px(CELL_PAD))
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .child(cell(true, value_cap)),
                )
                .child(div().w(px(REMOVE_W)).h_full().flex_shrink_0().flex().items_center().justify_center().opacity(0.).when(
                    !table.fixed_names,
                    |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(rgb(theme.surface)))
                            .group_hover(row_group, |s| s.opacity(1.))
                            .child(crate::icons::Icon::X.draw(ui - 2., theme.muted))
                    },
                ))
        });
        let rows: Vec<Div> = rows.collect();

        let add = (!table.fixed_names).then(|| {
            div()
                .flex()
                .items_center()
                .h(px(lh))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(theme.surface)).text_color(rgb(theme.fg)))
                .text_color(rgb(theme.muted))
                .child(
                    div().w(px(CHECK_W)).flex_shrink_0().flex().justify_center().child(crate::icons::Icon::Plus.draw(ui - 2., theme.muted)),
                )
                .child(div().px(px(CELL_PAD)).child(table.add_hint))
        });

        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .font_family(look.font.clone())
            .text_size(px(look.font_size))
            .line_height(px(look.line_height))
            .text_color(rgb(theme.fg))
            .child(self.measure_with_row_height(look, 0., lh))
            .child(header)
            .children(rows)
            .children(add)
    }

    /// What a click in table mode lands on.
    pub fn table_hit(&self, point: Point<Pixels>) -> Option<TableHit> {
        let table = self.table?;
        let layout = self.layout.get()?;
        let x = f32::from(point.x - layout.bounds.origin.x);
        let y = f32::from(point.y - layout.bounds.origin.y) - layout.line_height;
        if y < 0. {
            return None;
        }
        let rows = self.table_rows();
        let n = rows.start + (y / layout.line_height).floor() as usize;
        if n >= rows.end {
            let on_add = n == rows.end && rows.end == self.editor.buffer.line_count();
            return (on_add && !table.fixed_names).then_some(TableHit::Add);
        }
        let name_w = self.name_width();
        let width = f32::from(layout.bounds.size.width);
        if x < CHECK_W {
            return (!table.fixed_names).then_some(TableHit::Toggle(n));
        }
        if x >= width - REMOVE_W {
            return (!table.fixed_names).then_some(TableHit::Remove(n));
        }
        let cells = Cells::of(self.editor.buffer.line(n), table.separator);
        let in_value = x >= CHECK_W + name_w || table.fixed_names;
        if in_value && !cells.has_separator {
            return Some(TableHit::StartValue(n));
        }
        let (cell_x, cell_w) = if in_value { (CHECK_W + name_w, width - CHECK_W - REMOVE_W - name_w) } else { (CHECK_W, name_w) };
        let from = self.cell_scroll(n, &cells, in_value, self.cell_chars(cell_w));
        let (_, end) = if in_value { cells.value } else { cells.name };
        let col = from + ((x - cell_x - CELL_PAD).max(0.) / layout.char_width).round() as usize;
        Some(TableHit::Text(Pos::new(n, col.min(end))))
    }

    /// Tab in a table: name → value → the next row (a new one after the
    /// last). Shift-Tab goes back. `false` when there's nowhere to go, so
    /// Tab can leave the table.
    pub fn table_tab(&mut self, forward: bool) -> bool {
        let Some(table) = self.table else { return false };
        let cursor = self.editor.cursor();
        let n = cursor.line;
        let cells = Cells::of(self.editor.buffer.line(n), table.separator);
        let in_value = cells.cursor_in_value(cursor.col) || table.fixed_names;
        let last = self.editor.buffer.last_line();
        let row_end = |pane: &Self, n: usize, value: bool| {
            let c = Cells::of(pane.editor.buffer.line(n), table.separator);
            Pos::new(n, if value { c.value.1 } else { c.name.1 })
        };
        match (forward, in_value) {
            (true, false) => self.start_value(n),
            (true, true) if n < last => {
                let next = row_end(self, n + 1, table.fixed_names);
                self.editor.set_cursor(next);
            }
            (true, true) if !table.fixed_names => self.editor.append_line(""),
            (false, true) if !table.fixed_names && cells.has_separator => self.editor.set_cursor(Pos::new(n, cells.name.1)),
            (false, _) if n > 0 => {
                let prev = row_end(self, n - 1, true);
                self.editor.set_cursor(prev);
            }
            _ => return false,
        }
        true
    }

    /// Put the cursor in row `n`'s value, adding the separator first if the
    /// row has none yet (`name` → `name: `).
    pub fn start_value(&mut self, n: usize) {
        let Some(table) = self.table else { return };
        let line = self.editor.buffer.line(n).to_string();
        if !Cells::of(&line, table.separator).has_separator {
            let separator = if table.separator == ':' { ": " } else { "=" };
            self.editor.set_line(n, &format!("{}{separator}", line.trim_end()));
        }
        self.editor.set_cursor(Pos::new(n, self.editor.buffer.line_len(n)));
    }

    /// A row's checkbox: `# ` in front switches it off.
    pub fn toggle_row(&mut self, n: usize) {
        let line = self.editor.buffer.line(n);
        let trimmed = line.trim_start();
        let toggled = match trimmed.strip_prefix('#') {
            Some(rest) => rest.trim_start().to_string(),
            None if trimmed.is_empty() => return,
            None => format!("# {trimmed}"),
        };
        self.editor.set_line(n, &toggled);
    }

    /// The `{{variable}}` under a window point, if any.
    pub fn variable_at(&self, point: Point<Pixels>) -> Option<String> {
        let pos = self.position_at(point)?;
        let line = self.editor.buffer.line(pos.line);
        let byte = self.editor.buffer.byte_index(pos.line, pos.col);
        // `position_at` lands past the end on short lines; that's no variable.
        if pos.col >= self.editor.buffer.line_len(pos.line) {
            return None;
        }
        self.spans(pos.line)
            .iter()
            .find(|&&(s, e, token)| token == Token::Variable && s <= byte && byte < e)
            .map(|&(s, e, _)| variable_name(&line[s..e]).to_string())
    }

    fn completion_menu(&self, look: &Look, rows: &[(usize, usize)], gutter_chars: usize, char_w: f32) -> Option<Div> {
        let menu = self.editor.completion()?;
        let theme = look.theme;
        let anchor = menu.anchor();
        let anchor_row = if self.wrapping() { anchor.col / self.cols } else { 0 };
        // Just below the row the word being completed is on.
        let row = rows.iter().position(|&r| r == (anchor.line, anchor_row))? + 1;
        let shown = menu.selected().unwrap_or(0);
        let first = shown.saturating_sub(MENU_ROWS - 1);
        let col = anchor.col.saturating_sub(self.row_start(anchor_row));
        let x = (gutter_chars + col) as f32 * char_w + if gutter_chars > 0 { GUTTER_PAD } else { 0. };

        let rows = menu.items().iter().enumerate().skip(first).take(MENU_ROWS).map(|(i, item)| {
            let active = i == shown;
            div()
                .px(px(6.))
                .whitespace_nowrap()
                .when(active, |d| d.bg(rgb(theme.selection)))
                .text_color(rgb(if active { theme.fg } else { theme.muted }))
                .child(item.clone())
        });
        Some(
            div()
                .absolute()
                .top(px(row as f32 * look.line_height))
                .left(px(x))
                .min_w(px(180.))
                .p(px(4.))
                .bg(rgb(theme.surface))
                .border_1()
                .border_color(rgb(theme.strong_border))
                .rounded(px(6.))
                .shadow(theme.popover_shadow())
                .children(rows),
        )
    }
}

enum Piece {
    /// Text with its colour runs (byte lengths, in order).
    Text {
        text: String,
        runs: Vec<Run>,
    },
    Bar,
}

struct Run {
    len: usize,
    fg: u32,
    bg: Option<u32>,
}

fn push_char(pieces: &mut Vec<Piece>, ch: char, fg: u32, bg: Option<u32>) {
    if !matches!(pieces.last(), Some(Piece::Text { .. })) {
        pieces.push(Piece::Text { text: String::new(), runs: Vec::new() });
    }
    let Some(Piece::Text { text, runs }) = pieces.last_mut() else { return };
    let before = text.len();
    // Tabs would collapse to nothing; show them as two spaces.
    if ch == '\t' {
        text.push_str("  ")
    } else {
        text.push(ch)
    }
    let len = text.len() - before;
    match runs.last_mut() {
        Some(run) if run.fg == fg && run.bg == bg => run.len += len,
        _ => runs.push(Run { len, fg, bg }),
    }
}

fn styled_text(text: String, runs: Vec<Run>) -> StyledText {
    let mut start = 0;
    let highlights: Vec<_> = runs
        .into_iter()
        .map(|run| {
            let range = start..start + run.len;
            start = range.end;
            let style =
                HighlightStyle { color: Some(rgb(run.fg).into()), background_color: run.bg.map(|bg| rgb(bg).into()), ..Default::default() };
            (range, style)
        })
        .collect();
    StyledText::new(text).with_highlights(highlights)
}

/// Column ranges of `pattern` in `line`, smart case like the search itself.
fn search_matches(line: &str, pattern: Option<&str>, upto: usize) -> Vec<(usize, usize)> {
    let Some(pattern) = pattern else { return Vec::new() };
    let fold = !pattern.chars().any(char::is_uppercase);
    let norm = |c: char| if fold { c.to_lowercase().next().unwrap_or(c) } else { c };
    let hay: Vec<char> = line.chars().take(upto + pattern.len()).map(norm).collect();
    let needle: Vec<char> = pattern.chars().map(norm).collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        if hay[i..i + needle.len()] == needle[..] {
            found.push((i, i + needle.len()));
            i += needle.len();
        } else {
            i += 1;
        }
    }
    found
}

/// One styled-text element per run of pieces (a few more only around an
/// insert cursor): far less layout work than an element per coloured run.
fn draw_pieces(pieces: Vec<Piece>, look: &Look) -> Div {
    let cursor = look.theme.cursor;
    let height = look.line_height;
    div().flex().flex_row().children(pieces.into_iter().map(move |piece| match piece {
        Piece::Text { text, runs } => styled_text(text, runs).into_any_element(),
        // A zero-width anchor so the bar doesn't push text sideways.
        Piece::Bar => {
            div().relative().w(px(0.)).h(px(height)).child(div().absolute().w(px(2.)).h_full().bg(rgb(cursor))).into_any_element()
        }
    }))
}

/// `{{ token }}` → `token`.
pub fn variable_name(placeholder: &str) -> &str {
    placeholder.trim_start_matches('{').trim_end_matches('}').trim()
}

/// Dynamic values (`$uuid`) always have one.
fn is_known(name: &str, vars: &Vars) -> bool {
    name.starts_with('$') || vars.contains_key(name)
}

fn in_range(range: Option<(Pos, Pos)>, pos: Pos) -> bool {
    range.is_some_and(|(start, end)| start <= pos && pos < end)
}

fn token_color(theme: &Theme, token: Token) -> u32 {
    let s = &theme.syntax;
    match token {
        Token::Plain => theme.fg,
        Token::Key => s.key,
        Token::String => s.string,
        Token::Number => s.number,
        Token::Literal => s.literal,
        Token::Punctuation => s.punctuation,
        Token::Tag => s.tag,
        Token::Attribute => s.attribute,
        Token::Comment => s.comment,
        Token::Variable => s.variable,
    }
}
