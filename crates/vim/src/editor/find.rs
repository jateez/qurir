//! Find and replace for the find bar (Ctrl-F / Ctrl-H), and the line edits
//! the UI makes itself (a table row's checkbox or delete button).
//!
//! The find bar searches literally with smart case, like `/`, and shares
//! its highlight: what you find is what `n` jumps to with vim on.

use super::*;

/// Matches counted for "3 of 12". Past this the bar says "999+", so a huge
/// response never stalls a frame counting.
pub const MATCH_LIMIT: usize = 999;

impl Editor {
    /// Search for `needle` as typed in a find bar; empty clears the search.
    pub fn set_search(&mut self, needle: &str) {
        self.last_search = (!needle.is_empty()).then(|| (needle.to_string(), true));
    }

    /// Go to the next (or previous) match, wrapping around. With `here`, a
    /// match at the cursor counts, so typing more of the word keeps it.
    pub fn find_next(&mut self, forward: bool, here: bool) -> bool {
        let Some(needle) = self.search_pattern().map(str::to_string) else { return false };
        let at = self.match_start();
        let found = if here && self.match_at(at, &needle) { Some(at) } else { self.buffer.search(at, &needle, forward) };
        let Some(start) = found else { return false };
        self.select_match(start, needle.chars().count());
        true
    }

    /// `(the match at the cursor, counting from 1; how many there are)`.
    /// Both stop at [`MATCH_LIMIT`].
    pub fn match_count(&self) -> (Option<usize>, usize) {
        let Some(needle) = self.search_pattern() else { return (None, 0) };
        let Some(regex) = literal_regex(needle) else { return (None, 0) };
        let at = self.match_start();
        let (mut total, mut current) = (0, None);
        for n in 0..self.buffer.line_count() {
            let line = self.buffer.line(n);
            for m in regex.find_iter(line) {
                total += 1;
                if n == at.line && line[..m.start()].chars().count() == at.col {
                    current = Some(total);
                }
                if total > MATCH_LIMIT {
                    return (current, total);
                }
            }
        }
        (current, total)
    }

    /// Replace the match at the cursor and go to the next one. When the
    /// cursor isn't on a match, only goes to the next one (as VS Code does).
    pub fn replace_match(&mut self, replacement: &str) -> bool {
        let Some(needle) = self.search_pattern().map(str::to_string) else { return false };
        let at = self.match_start();
        if self.read_only || !self.match_at(at, &needle) {
            self.find_next(true, true);
            return false;
        }
        self.save_undo();
        self.buffer.delete(at, Pos::new(at.line, at.col + needle.chars().count()));
        let after = self.buffer.insert(at, replacement);
        self.changed();
        self.reset_selection();
        self.cursor = after;
        let next = if self.match_at(after, &needle) { Some(after) } else { self.buffer.search(after, &needle, true) };
        match next {
            Some(start) => self.select_match(start, needle.chars().count()),
            None => self.clamp(),
        }
        true
    }

    /// Replace every match; returns how many. One undo step.
    pub fn replace_all(&mut self, replacement: &str) -> usize {
        let Some(regex) = self.search_pattern().and_then(literal_regex) else { return 0 };
        if self.read_only {
            return 0;
        }
        let mut count = 0;
        let mut changes = Vec::new();
        for n in 0..self.buffer.line_count() {
            let line = self.buffer.line(n);
            let hits = regex.find_iter(line).count();
            if hits > 0 {
                count += hits;
                changes.push((n, regex.replace_all(line, regex::NoExpand(replacement)).into_owned()));
            }
        }
        if count == 0 {
            return 0;
        }
        self.save_undo();
        // Line by line (from the end, so line numbers stay put), touching
        // only the lines that change.
        for (n, text) in changes.into_iter().rev() {
            self.buffer.replace_lines(n, n, &text);
        }
        self.changed();
        self.reset_selection();
        self.clamp();
        count
    }

    /// Put the cursor at `pos`, as a click would but without selecting.
    pub fn set_cursor(&mut self, pos: Pos) {
        self.reset_selection();
        let line = pos.line.min(self.buffer.last_line());
        self.cursor = Pos::new(line, pos.col.min(self.buffer.line_len(line)));
        if self.modal && self.mode != Mode::Insert {
            self.clamp();
        }
        self.keep_cursor_visible();
    }

    /// Replace line `n` (a table's checkbox). One undo step.
    pub fn set_line(&mut self, n: usize, text: &str) {
        if self.read_only || n > self.buffer.last_line() || self.buffer.line(n) == text || text.contains('\n') {
            return;
        }
        self.save_undo();
        self.buffer.replace_line(n, text.to_string());
        self.changed();
        self.clamp();
    }

    /// Remove line `n` (a table row's delete button). One undo step.
    pub fn remove_line(&mut self, n: usize) {
        if self.read_only || n > self.buffer.last_line() {
            return;
        }
        self.save_undo();
        if self.buffer.line_count() == 1 {
            self.buffer.replace_line(0, String::new());
        } else {
            self.buffer.delete_lines(n, n);
        }
        self.changed();
        self.reset_selection();
        self.clamp();
    }

    /// Add a line after the last one and put the cursor on it (a table's
    /// "add" row). Reuses a last line that is already empty.
    pub fn append_line(&mut self, text: &str) {
        if self.read_only {
            return;
        }
        let last = self.buffer.last_line();
        let line = if self.buffer.line(last).is_empty() {
            last
        } else {
            self.save_undo();
            self.buffer.insert_lines(last + 1, text);
            self.changed();
            last + 1
        };
        self.reset_selection();
        if self.modal && self.mode != Mode::Insert {
            self.mode = Mode::Insert;
        }
        self.cursor = Pos::new(line, self.buffer.line_len(line));
    }

    /// Where the current match starts: the selection's start with vim off
    /// (a found match is selected), else the cursor.
    fn match_start(&self) -> Pos {
        match self.selection() {
            Some((start, _)) if !self.modal => start,
            _ => self.cursor,
        }
    }

    fn match_at(&self, p: Pos, needle: &str) -> bool {
        let rest: String = self.buffer.line(p.line).chars().skip(p.col).take(needle.chars().count()).collect();
        if needle.chars().any(char::is_uppercase) {
            rest == needle
        } else {
            rest.to_lowercase() == needle.to_lowercase()
        }
    }

    /// Show a match: selected with vim off, the cursor on its start with vim on.
    fn select_match(&mut self, start: Pos, len: usize) {
        if self.modal {
            if matches!(self.mode, Mode::Visual | Mode::VisualLine) {
                self.mode = Mode::Normal;
            }
            self.jump_to(start);
            self.clamp();
        } else {
            self.select_from = Some(start);
            self.cursor = Pos::new(start.line, start.col + len);
            self.group = plain::Group::None;
        }
        self.keep_cursor_visible();
    }

    fn reset_selection(&mut self) {
        if self.modal {
            if matches!(self.mode, Mode::Visual | Mode::VisualLine) {
                self.mode = Mode::Normal;
            }
        } else {
            self.select_from = None;
            self.group = plain::Group::None;
        }
    }
}

/// `needle` as a literal regex with smart case (`None` if it can't build,
/// which an escaped literal under the size limit never does).
fn literal_regex(needle: &str) -> Option<regex::Regex> {
    let ignore_case = !needle.chars().any(char::is_uppercase);
    regex::RegexBuilder::new(&regex::escape(needle)).case_insensitive(ignore_case).size_limit(1 << 20).build().ok()
}
