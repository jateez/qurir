//! Vim off: a normal editor, like VS Code or Zed without vim mode.
//!
//! Always typing. Shift+arrows select, Ctrl+arrows move by word, Ctrl-C/X/V
//! copy, cut and paste, Ctrl-Z/Y undo and redo, Ctrl-A selects all. Typing or
//! pasting replaces the selection. Keys it doesn't use (Ctrl-Enter, Ctrl-S,
//! ...) go back to the UI.

use super::*;

/// What the open undo step is made of. A word typed is one step; a space,
/// a move, or switching between typing and deleting starts the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Group {
    None,
    Typing,
    Deleting,
}

impl Editor {
    /// Vim on, or off for a normal editor that is always typing.
    pub fn set_modal(&mut self, on: bool) {
        if on == self.modal {
            return;
        }
        self.modal = on;
        self.reset_pending();
        self.completion = None;
        self.select_from = None;
        self.group = Group::None;
        self.mode = if on { Mode::Normal } else { Mode::Insert };
        self.clamp();
    }

    pub fn is_modal(&self) -> bool {
        self.modal
    }

    /// Select the word under the cursor (double-click with vim off).
    pub fn select_word(&mut self) {
        let len = self.buffer.line_len(self.cursor.line);
        if len == 0 {
            return;
        }
        self.cursor.col = self.cursor.col.min(len - 1);
        if let Some(Object::Chars(start, end)) = self.object_range('w', false) {
            self.select_from = Some(start);
            self.cursor = end;
            self.group = Group::None;
        }
    }

    /// Select the cursor's line, with its line break (triple-click).
    pub fn select_line(&mut self) {
        let line = self.cursor.line;
        self.select_from = Some(Pos::new(line, 0));
        self.cursor = if line < self.buffer.last_line() { Pos::new(line + 1, 0) } else { Pos::new(line, self.buffer.line_len(line)) };
        self.group = Group::None;
    }

    pub fn select_all(&mut self) {
        let last = self.buffer.last_line();
        self.select_from = Some(Pos::default());
        self.cursor = Pos::new(last, self.buffer.line_len(last));
        self.group = Group::None;
    }

    /// Shift-click: extend the selection to `pos`.
    pub fn extend_to(&mut self, pos: Pos) {
        if self.modal {
            self.drag_to(pos);
            return;
        }
        if self.select_from.is_none() {
            self.select_from = Some(self.cursor);
        }
        self.cursor = pos;
        self.clamp();
        self.keep_cursor_visible();
    }

    /// The selected text, if any.
    pub fn selected_text(&self) -> Option<String> {
        self.selection().map(|(a, b)| self.buffer.slice(a, b))
    }

    // Menu and toolbar actions: the same in both modes.

    /// Copy the selection (with vim off and nothing selected: the line).
    pub fn menu_copy(&mut self, clipboard: &mut dyn Clipboard) {
        if !self.modal {
            return self.copy(clipboard, false);
        }
        if let Some((a, b)) = self.selection() {
            let text = self.buffer.slice(a, b);
            clipboard.write(&text);
            self.registers.insert('"', Register { text, linewise: self.mode == Mode::VisualLine });
            self.yanked = Some((a, b));
            self.escape();
        }
    }

    pub fn menu_cut(&mut self, clipboard: &mut dyn Clipboard) {
        if !self.modal {
            return self.copy(clipboard, true);
        }
        if self.read_only {
            return self.menu_copy(clipboard);
        }
        if let Some((a, b)) = self.selection() {
            let text = self.buffer.slice(a, b);
            clipboard.write(&text);
            self.registers.insert('"', Register { text, linewise: self.mode == Mode::VisualLine });
            self.save_undo();
            self.buffer.delete(a, b);
            self.escape();
            self.cursor = a;
            self.changed();
            self.clamp();
        }
    }

    /// Paste at the cursor, replacing the selection.
    pub fn menu_paste(&mut self, clipboard: &mut dyn Clipboard) {
        let text = self.read_register(clipboard).text;
        if !self.modal {
            return self.insert_text(&text, Group::None);
        }
        if self.read_only || text.is_empty() {
            return;
        }
        self.save_undo();
        if let Some((a, b)) = self.selection() {
            self.buffer.delete(a, b);
            self.escape();
            self.cursor = a;
        }
        let end = self.buffer.insert(self.cursor, &text);
        self.cursor = if self.mode == Mode::Insert { end } else { self.before(end) };
        self.changed();
        self.clamp();
    }

    pub fn menu_select_all(&mut self) {
        if !self.modal {
            return self.select_all();
        }
        self.reset_pending();
        self.mode = Mode::VisualLine;
        self.anchor = Pos::default();
        self.cursor = Pos::new(self.buffer.last_line(), 0);
    }

    /// Paste or type `text` from the UI (a menu's Paste, IME input).
    pub(super) fn plain_insert(&mut self, text: &str) {
        self.insert_text(text, Group::None);
    }

    pub(super) fn plain_key(&mut self, press: KeyPress, clipboard: &mut dyn Clipboard) -> Outcome {
        if let Some(outcome) = self.plain_completion(press) {
            return outcome;
        }
        let KeyPress { key, ctrl, shift } = press;
        if ctrl {
            match key {
                Key::Char('a') => self.select_all(),
                Key::Char('c') => self.copy(clipboard, false),
                Key::Char('x') => self.copy(clipboard, true),
                Key::Char('v') => {
                    let text = self.read_register(clipboard).text;
                    self.insert_text(&text, Group::None);
                }
                Key::Char('z') if shift => self.plain_undo(false),
                Key::Char('z') => self.plain_undo(true),
                Key::Char('y') => self.plain_undo(false),
                Key::Left => self.move_to(self.buffer.word_back(self.cursor, false), shift),
                Key::Right => self.move_to(self.word_right(), shift),
                Key::Home => self.move_to(Pos::default(), shift),
                Key::End => {
                    let last = self.buffer.last_line();
                    self.move_to(Pos::new(last, self.buffer.line_len(last)), shift);
                }
                Key::Backspace => {
                    if !self.delete_selection() {
                        let start = self.buffer.word_back(self.cursor, false);
                        self.delete_range(start, self.cursor);
                    }
                }
                Key::Delete => {
                    if !self.delete_selection() {
                        let end = self.word_right();
                        self.delete_range(self.cursor, end);
                    }
                }
                _ => return Outcome::Unhandled,
            }
            return Outcome::Handled;
        }

        match key {
            Key::Char(c) => {
                self.insert_text(&c.to_string(), Group::Typing);
                if c.is_whitespace() {
                    self.group = Group::None;
                }
                self.auto_complete_after(c);
            }
            Key::Enter => {
                let indent = self.indent_of(self.cursor.line);
                self.insert_text(&format!("\n{indent}"), Group::None);
            }
            Key::Tab => self.insert_text("  ", Group::None),
            Key::BackTab => return Outcome::Unhandled,
            Key::Backspace => {
                if !self.delete_selection() {
                    let start = self.before_cursor();
                    self.delete_range(start, self.cursor);
                }
            }
            Key::Delete => {
                if !self.delete_selection() {
                    let end = self.char_right_or_newline(self.cursor);
                    self.delete_range(self.cursor, end);
                }
            }
            Key::Esc => {
                if self.select_from.take().is_none() {
                    return Outcome::Unhandled;
                }
            }
            Key::Left => match self.selection() {
                Some((start, _)) if !shift => self.move_to(start, false),
                _ => self.move_to(self.before_cursor(), shift),
            },
            Key::Right => match self.selection() {
                Some((_, end)) if !shift => self.move_to(end, false),
                _ => self.move_to(self.char_right_or_newline(self.cursor), shift),
            },
            Key::Up => self.move_lines(-1, shift),
            Key::Down => self.move_lines(1, shift),
            Key::PageUp => self.move_lines(-(self.view_lines as isize), shift),
            Key::PageDown => self.move_lines(self.view_lines as isize, shift),
            Key::Home => {
                // First press: after the indent; again: column 0.
                let indent = self.buffer.first_non_blank(self.cursor.line);
                let col = if self.cursor.col == indent { 0 } else { indent };
                self.move_to(Pos::new(self.cursor.line, col), shift);
            }
            Key::End => self.move_to(Pos::new(self.cursor.line, self.buffer.line_len(self.cursor.line)), shift),
        }
        Outcome::Handled
    }

    /// The menu's keys while it's open (arrows, Enter, Tab, Esc), and
    /// Ctrl-n / Ctrl-p / Ctrl-Space to open it.
    fn plain_completion(&mut self, press: KeyPress) -> Option<Outcome> {
        let open = self.completion.is_some();
        let key = (press.key, press.ctrl);
        let outcome = match key {
            (Key::Char('n'), true) | (Key::Down, false) if open || press.ctrl => self.cycle_completion(true),
            (Key::Char('p'), true) | (Key::Up, false) if open || press.ctrl => self.cycle_completion(false),
            (Key::Char(' '), true) => {
                self.completion = complete::open(&self.buffer, self.cursor, &self.completion_words);
                Outcome::Handled
            }
            (Key::Enter | Key::Tab, false) | (Key::Char('y'), true) if open => {
                if let Some(menu) = self.completion.take() {
                    let text = menu.current().to_string();
                    self.replace_typed(menu.start, &text);
                }
                Outcome::Handled
            }
            (Key::Esc, false) | (Key::Char('e'), true) if open => {
                if let Some(menu) = self.completion.take() {
                    self.replace_typed(menu.start, &menu.typed);
                }
                Outcome::Handled
            }
            _ => {
                self.completion = None;
                return None;
            }
        };
        Some(outcome)
    }

    /// Keep the menu in step with typing, as in vim's insert mode.
    fn auto_complete_after(&mut self, c: char) {
        let word = complete::is_word_char(c) || c == '$' || c == '{';
        if word && self.auto_complete {
            let start = complete::prefix_start(&self.buffer, self.cursor);
            if start != self.cursor {
                self.completion = complete::open(&self.buffer, self.cursor, &self.completion_words);
            }
        }
    }

    fn move_to(&mut self, target: Pos, extend: bool) {
        if extend {
            if self.select_from.is_none() {
                self.select_from = Some(self.cursor);
            }
        } else {
            self.select_from = None;
        }
        self.cursor = target;
        self.want_col = target.col;
        self.group = Group::None;
    }

    /// Up and down keep the column you were on, like every editor.
    fn move_lines(&mut self, delta: isize, extend: bool) {
        let last = self.buffer.last_line() as isize;
        let line = self.cursor.line as isize + delta;
        let target = if line < 0 {
            Pos::default()
        } else if line > last {
            Pos::new(last as usize, self.buffer.line_len(last as usize))
        } else {
            let line = line as usize;
            Pos::new(line, self.want_col.min(self.buffer.line_len(line)))
        };
        let want = self.want_col;
        self.move_to(target, extend);
        if (0..=last).contains(&line) {
            self.want_col = want;
        }
    }

    fn before_cursor(&self) -> Pos {
        if self.cursor.col > 0 {
            Pos::new(self.cursor.line, self.cursor.col - 1)
        } else if self.cursor.line > 0 {
            Pos::new(self.cursor.line - 1, self.buffer.line_len(self.cursor.line - 1))
        } else {
            self.cursor
        }
    }

    /// Ctrl-Right: the end of this word, or the next one's.
    fn word_right(&self) -> Pos {
        let p = self.cursor;
        if p.col >= self.buffer.line_len(p.line) {
            return self.char_right_or_newline(p);
        }
        let next = self.buffer.word_forward(p, false);
        if next.line != p.line {
            Pos::new(p.line, self.buffer.line_len(p.line))
        } else {
            next
        }
    }

    fn insert_text(&mut self, text: &str, group: Group) {
        if self.read_only || text.is_empty() {
            return;
        }
        let had_selection = self.selection().is_some();
        if group == Group::None || self.group != group || had_selection {
            self.save_undo();
        }
        self.group = group;
        if let Some((a, b)) = self.selection() {
            self.buffer.delete(a, b);
            self.cursor = a;
        }
        self.select_from = None;
        self.cursor = self.buffer.insert(self.cursor, text);
        self.want_col = self.cursor.col;
        self.changed();
    }

    fn delete_selection(&mut self) -> bool {
        match self.selection() {
            Some((a, b)) => {
                self.group = Group::None;
                self.delete_range(a, b);
                true
            }
            None => {
                self.select_from = None;
                false
            }
        }
    }

    fn delete_range(&mut self, start: Pos, end: Pos) {
        if self.read_only || start == end {
            return;
        }
        if self.group != Group::Deleting {
            self.save_undo();
            self.group = Group::Deleting;
        }
        self.buffer.delete(start, end);
        self.cursor = order(start, end).0;
        self.select_from = None;
        self.want_col = self.cursor.col;
        self.changed();
    }

    /// Ctrl-C / Ctrl-X: the selection, or the whole line when nothing is
    /// selected (as VS Code and Zed do).
    fn copy(&mut self, clipboard: &mut dyn Clipboard, cut: bool) {
        let line = self.cursor.line;
        let (start, end, text) = match self.selection() {
            Some((a, b)) => (a, b, self.buffer.slice(a, b)),
            None => {
                let text = format!("{}\n", self.buffer.line(line));
                if line < self.buffer.last_line() {
                    (Pos::new(line, 0), Pos::new(line + 1, 0), text)
                } else if line > 0 {
                    (Pos::new(line - 1, self.buffer.line_len(line - 1)), Pos::new(line, self.buffer.line_len(line)), text)
                } else {
                    (Pos::default(), Pos::new(0, self.buffer.line_len(0)), text)
                }
            }
        };
        clipboard.write(&text);
        self.registers.insert('"', Register { text, linewise: false });
        self.yanked = Some((start, end));
        if cut && !self.read_only {
            self.group = Group::None;
            self.delete_range(start, end);
            self.group = Group::None;
            if self.selection().is_none() {
                self.cursor.col = self.cursor.col.min(self.buffer.line_len(self.cursor.line));
            }
        }
    }

    fn plain_undo(&mut self, undo: bool) {
        if undo {
            self.undo_change();
        } else {
            self.redo_change();
        }
        self.select_from = None;
        self.group = Group::None;
        self.clamp();
    }
}
