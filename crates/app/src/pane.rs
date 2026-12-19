//! A text area driven by the vim engine. Only the visible lines are laid
//! out, so a 10 MB response scrolls as fast as a short one.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{canvas, div, prelude::*, px, rgb, Bounds, Div, HighlightStyle, Pixels, Point, SharedString, StyledText};
use qurir_core::highlight::{highlight_line, Language, LineState, Spans, Token};
use qurir_vim::{Editor, Mode, Pos};

use crate::theme::Theme;

/// Characters drawn per line. Longer lines are cut, which keeps a minified
/// one-line body from stalling a frame.
const MAX_COLS: usize = 2_000;
/// Completion rows shown at once.
const MENU_ROWS: usize = 8;
/// Monospace advance as a share of the font size (Lilex, Consolas, Cascadia ≈ 0.6).
const CHAR_WIDTH: f32 = 0.6;

pub struct TextPane {
    pub editor: Editor,
    pub language: Language,
    /// No gutter, no line wrapping of Enter (the URL bar).
    pub single_line: bool,
    /// Long lines continue on the next rows instead of scrolling sideways.
    pub wrap: bool,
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
}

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
            cols: 80,
            top_row: 0,
            top_line: 0,
            highlights: RefCell::default(),
            layout: Rc::default(),
        }
    }

    fn wrapping(&self) -> bool {
        self.wrap && !self.single_line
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
                (true, _) => line.child(div().flex_shrink_0().w(px(gutter_chars as f32 * char_w + 8.))),
            };
            line.child(self.line_text(n, row, look))
        });

        // Record where the text lands, for mouse clicks. Costs one cached
        // font lookup per frame.
        let layout = self.layout.clone();
        let (font, font_size, line_height) = (look.font.clone(), look.font_size, look.line_height);
        let text_left = if gutter { gutter_chars as f32 * char_w + 8. } else { 0. };
        let measure = canvas(
            move |bounds, window, _| {
                let text = window.text_system();
                let id = text.resolve_font(&gpui::font(font));
                let char_width = text.advance(id, px(font_size), 'm').map_or(font_size * CHAR_WIDTH, |s| f32::from(s.width));
                layout.set(Some(Layout { bounds, text_left, line_height, char_width }));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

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
        let (label, color) = if n == cursor_line || !look.relative_numbers {
            (n + 1, if n == cursor_line { look.theme.fg } else { look.theme.muted })
        } else {
            (n.abs_diff(cursor_line), look.theme.muted)
        };
        div()
            .flex_shrink_0()
            .w(px(width as f32 * char_w + 8.))
            .pr(px(8.))
            .flex()
            .justify_end()
            .text_color(rgb(color))
            .child(label.to_string())
    }

    /// One screen row of line `n` (`row` > 0 only when wrapping) as runs of
    /// same-styled text, plus the cursor.
    fn line_text(&self, n: usize, row: usize, look: &Look) -> Div {
        let theme = look.theme;
        let editor = &self.editor;
        let line = editor.buffer.line(n);
        let spans = self.spans(n);
        let mode = editor.mode();
        let cursor = editor.cursor();
        let show_cursor = look.focused && look.cursor_on;
        let selection = editor.selection();
        let bar_cursor = matches!(mode, Mode::Insert);
        let left = self.row_start(row);
        let width = self.cols.min(MAX_COLS);
        let wrapping = self.wrapping();
        // Unwrapped, one more character is drawn so a cut glyph shows at the edge.
        let drawn = if wrapping { width } else { width + 1 };
        // Only the visible slice is walked, however long the line is.
        let start = editor.buffer.byte_index(n, left);
        let visible = &line[start..];
        let matches = search_matches(visible, editor.search_pattern(), width);

        let mut pieces: Vec<Piece> = Vec::new();
        let mut span = spans.partition_point(|s| s.1 <= start).min(spans.len().saturating_sub(1));
        for (i, (offset, ch)) in visible.char_indices().take(drawn).enumerate() {
            let (col, byte) = (left + i, start + offset);
            while span + 1 < spans.len() && spans[span].1 <= byte {
                span += 1;
            }
            let token = spans.get(span).map_or(Token::Plain, |s| s.2);
            let pos = Pos::new(n, col);
            let mut fg = token_color(theme, token);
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
            if show_cursor && !bar_cursor && pos == cursor {
                bg = Some(theme.cursor);
                fg = theme.bg;
            }
            if show_cursor && bar_cursor && pos == cursor {
                pieces.push(Piece::Bar);
            }
            push_char(&mut pieces, ch, fg, bg);
        }

        // The cursor or a line selection past the last character.
        let len = editor.buffer.line_len(n);
        let end_visible = if wrapping { row + 1 == self.rows_of(n) } else { (left..=left + width).contains(&len) };
        if show_cursor && end_visible && cursor == Pos::new(n, len) {
            if bar_cursor {
                pieces.push(Piece::Bar);
            } else {
                push_char(&mut pieces, ' ', theme.bg, Some(theme.cursor));
            }
        } else if len == 0 && in_range(selection, Pos::new(n, 0)) {
            push_char(&mut pieces, ' ', theme.fg, Some(theme.selection));
        }

        // One styled-text element per line (a few more only around an insert
        // cursor): far less layout work than an element per coloured run.
        div().flex().flex_row().children(pieces.into_iter().map(|piece| {
            match piece {
                Piece::Text { text, runs } => styled_text(text, runs).into_any_element(),
                // A zero-width anchor so the bar doesn't push text sideways.
                Piece::Bar => div()
                    .relative()
                    .w(px(0.))
                    .h(px(look.line_height))
                    .child(div().absolute().w(px(2.)).h_full().bg(rgb(theme.cursor)))
                    .into_any_element(),
            }
        }))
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
        let x = (gutter_chars + col) as f32 * char_w + if gutter_chars > 0 { 8. } else { 0. };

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
                .min_w(px(160.))
                .py(px(2.))
                .bg(rgb(theme.surface))
                .border_1()
                .border_color(rgb(theme.border))
                .rounded(px(4.))
                .shadow_md()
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
