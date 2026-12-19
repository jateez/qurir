//! Text storage and the motions over it.
//!
//! Positions are `(line, col)` with `col` counted in chars, not bytes, so
//! multi-byte text (Indonesian names, emoji in JSON) moves correctly.

use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}

impl Pos {
    pub fn new(line: usize, col: usize) -> Self {
        Self { line, col }
    }
}

/// One line of text. Shared (`Rc`) between the buffer and the undo history,
/// so recording an edit never copies text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Line {
    text: String,
    /// All ASCII: char columns are byte offsets, so lookups are O(1).
    ascii: bool,
}

impl Line {
    fn new(text: String) -> Rc<Self> {
        let ascii = text.is_ascii();
        Rc::new(Self { text, ascii })
    }
}

/// One recorded edit: `count` lines at `start` replaced what is in `old`.
#[derive(Debug, Clone)]
pub(crate) struct Edit {
    start: usize,
    old: Vec<Rc<Line>>,
    count: usize,
}

#[derive(Debug, Clone)]
pub struct Buffer {
    lines: Vec<Rc<Line>>,
    /// Changes on every edit, and is never reused by any buffer in the
    /// process: equal stamps mean identical text, so callers can cache.
    stamp: u64,
    /// Edits since the last [`Buffer::take_journal`], for undo. Costs only
    /// the lines each edit replaced, however large the text is.
    journal: Vec<Edit>,
    recording: bool,
}

impl PartialEq for Buffer {
    fn eq(&self, other: &Self) -> bool {
        self.lines == other.lines
    }
}

impl Eq for Buffer {}

fn next_stamp() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl Default for Buffer {
    fn default() -> Self {
        Self::from_text("")
    }
}

/// How characters group into words for `w`, `b`, `e`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Punct,
    Word,
}

fn class(c: Option<char>, big_word: bool) -> Class {
    match c {
        None => Class::Space, // end of line counts as whitespace
        Some(c) if c.is_whitespace() => Class::Space,
        Some(_) if big_word => Class::Word,
        Some(c) if c.is_alphanumeric() || c == '_' => Class::Word,
        Some(_) => Class::Punct,
    }
}

impl Buffer {
    pub fn from_text(text: &str) -> Self {
        let lines = text.split('\n').map(|l| Line::new(l.trim_end_matches('\r').to_string())).collect();
        Self { lines, stamp: next_stamp(), journal: Vec::new(), recording: true }
    }

    pub fn text(&self) -> String {
        let mut out = String::with_capacity(self.lines.iter().map(|l| l.text.len() + 1).sum());
        for (i, line) in self.lines.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(&line.text);
        }
        out
    }

    /// Same as `self.text() == text`, without building the string.
    pub fn text_equals(&self, text: &str) -> bool {
        let mut theirs = text.split('\n');
        self.lines.iter().all(|line| theirs.next() == Some(line.text.as_str())) && theirs.next().is_none()
    }

    pub fn line(&self, n: usize) -> &str {
        self.lines.get(n).map_or("", |l| l.text.as_str())
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Length of a line in chars.
    pub fn line_len(&self, n: usize) -> usize {
        match self.lines.get(n) {
            Some(l) if l.ascii => l.text.len(),
            Some(l) => l.text.chars().count(),
            None => 0,
        }
    }

    pub fn char_at(&self, p: Pos) -> Option<char> {
        let line = self.lines.get(p.line)?;
        if line.ascii {
            line.text.as_bytes().get(p.col).map(|&b| b as char)
        } else {
            line.text.chars().nth(p.col)
        }
    }

    /// Byte offset of char column `col` (the line length past the end).
    pub fn byte_index(&self, line: usize, col: usize) -> usize {
        match self.lines.get(line) {
            Some(l) if l.ascii => col.min(l.text.len()),
            Some(l) => l.text.char_indices().nth(col).map_or(l.text.len(), |(i, _)| i),
            None => 0,
        }
    }

    /// The one place lines change: put `new` in place of `count` lines at
    /// `start`, record what was there, and stamp the buffer. Every edit goes
    /// through here, so undo and caching can't miss one.
    fn replace(&mut self, start: usize, count: usize, mut new: Vec<Rc<Line>>) {
        // A buffer always has at least one line.
        if new.is_empty() && count == self.lines.len() {
            new.push(Line::new(String::new()));
        }
        let added = new.len();
        let old: Vec<_> = self.lines.splice(start..start + count, new).collect();
        if self.recording {
            self.journal.push(Edit { start, old, count: added });
        }
        self.stamp = next_stamp();
    }

    /// See the `stamp` field.
    pub fn stamp(&self) -> u64 {
        self.stamp
    }

    // ------------------------------------------------------------ undo support

    /// Read-only text keeps no history.
    pub(crate) fn set_recording(&mut self, on: bool) {
        self.recording = on;
        self.journal.clear();
    }

    /// The edits since the last call, oldest first.
    pub(crate) fn take_journal(&mut self) -> Vec<Edit> {
        std::mem::take(&mut self.journal)
    }

    /// Reverse `edits` (newest first) and return the edits that redo them.
    /// Not recorded in the journal.
    pub(crate) fn revert(&mut self, edits: Vec<Edit>) -> Vec<Edit> {
        let mut inverse = Vec::with_capacity(edits.len());
        for edit in edits.into_iter().rev() {
            let count = edit.old.len();
            let old = self.lines.splice(edit.start..edit.start + edit.count, edit.old).collect();
            inverse.push(Edit { start: edit.start, old, count });
        }
        self.stamp = next_stamp();
        inverse
    }

    pub fn first_non_blank(&self, line: usize) -> usize {
        self.line(line).chars().take_while(|c| c.is_whitespace()).count()
    }

    pub fn last_line(&self) -> usize {
        self.lines.len().saturating_sub(1)
    }

    // ------------------------------------------------------------ editing

    pub fn insert(&mut self, at: Pos, text: &str) -> Pos {
        let byte = self.byte_index(at.line, at.col);
        let current = self.line(at.line);
        let (head, tail) = current.split_at(byte);
        // All new lines go in with one edit (a line at a time would be
        // quadratic when pasting a big body).
        let mut new: Vec<String> = text.split('\n').map(str::to_string).collect();
        let last = new.len() - 1;
        let col = if last == 0 { at.col + new[0].chars().count() } else { new[last].chars().count() };
        new[0].insert_str(0, head);
        new[last].push_str(tail);
        self.replace(at.line, 1, new.into_iter().map(Line::new).collect());
        Pos::new(at.line + last, col)
    }

    /// Delete `[start, end)` and return the removed text.
    pub fn delete(&mut self, start: Pos, end: Pos) -> String {
        let (start, end) = if start <= end { (start, end) } else { (end, start) };
        let removed = self.slice(start, end);
        let mut joined = self.line(start.line)[..self.byte_index(start.line, start.col)].to_string();
        joined.push_str(&self.line(end.line)[self.byte_index(end.line, end.col)..]);
        self.replace(start.line, end.line - start.line + 1, vec![Line::new(joined)]);
        removed
    }

    /// Text in `[start, end)`.
    pub fn slice(&self, start: Pos, end: Pos) -> String {
        let (start, end) = if start <= end { (start, end) } else { (end, start) };
        if start.line == end.line {
            let a = self.byte_index(start.line, start.col);
            let b = self.byte_index(end.line, end.col);
            return self.line(start.line)[a..b].to_string();
        }
        let mut out = self.line(start.line)[self.byte_index(start.line, start.col)..].to_string();
        for n in start.line + 1..end.line {
            out.push('\n');
            out.push_str(self.line(n));
        }
        out.push('\n');
        out.push_str(&self.line(end.line)[..self.byte_index(end.line, end.col)]);
        out
    }

    /// Remove whole lines `first..=last`; returns them joined with a trailing newline.
    pub fn delete_lines(&mut self, first: usize, last: usize) -> String {
        let removed = self.lines_text(first, last);
        let last = last.min(self.last_line());
        self.replace(first, last - first + 1, Vec::new());
        removed
    }

    /// Replace lines `first..=last` with `text` (split on `\n`).
    pub fn replace_lines(&mut self, first: usize, last: usize, text: &str) {
        let last = last.min(self.last_line());
        let new = text.split('\n').map(|l| Line::new(l.to_string())).collect();
        self.replace(first, last - first + 1, new);
    }

    pub fn lines_text(&self, first: usize, last: usize) -> String {
        let last = last.min(self.last_line());
        let mut out = String::new();
        for line in &self.lines[first..=last] {
            out.push_str(&line.text);
            out.push('\n');
        }
        out
    }

    /// Insert whole lines before line `at` (`at == line_count` appends).
    pub fn insert_lines(&mut self, at: usize, text: &str) {
        let text = text.strip_suffix('\n').unwrap_or(text);
        let new = text.split('\n').map(|l| Line::new(l.to_string())).collect();
        self.replace(at, 0, new);
    }

    pub fn replace_line(&mut self, n: usize, text: String) {
        self.replace(n, 1, vec![Line::new(text)]);
    }

    // ------------------------------------------------------------ stepping

    /// Next position, crossing into the next line. An empty line is one
    /// position (col 0) so motions can stop on it.
    fn next(&self, p: Pos) -> Option<Pos> {
        if p.col + 1 < self.line_len(p.line) {
            Some(Pos::new(p.line, p.col + 1))
        } else if p.line < self.last_line() {
            Some(Pos::new(p.line + 1, 0))
        } else {
            None
        }
    }

    fn prev(&self, p: Pos) -> Option<Pos> {
        if p.col > 0 {
            Some(Pos::new(p.line, p.col - 1))
        } else if p.line > 0 {
            Some(Pos::new(p.line - 1, self.line_len(p.line - 1).saturating_sub(1)))
        } else {
            None
        }
    }

    fn is_empty_line(&self, line: usize) -> bool {
        self.line_len(line) == 0
    }

    // ------------------------------------------------------------ motions

    /// `w` / `W`: start of the next word.
    pub fn word_forward(&self, mut p: Pos, big: bool) -> Pos {
        let start_class = class(self.char_at(p), big);
        let start_line = p.line;
        // Leave the current word; at the end of the buffer, land past the last char.
        loop {
            let Some(n) = self.next(p) else { return Pos::new(p.line, self.line_len(p.line)) };
            let left_word = n.line != p.line || class(self.char_at(n), big) != start_class || start_class == Class::Space;
            p = n;
            if left_word {
                break;
            }
        }
        // Skip whitespace, but stop on an empty line.
        while class(self.char_at(p), big) == Class::Space {
            if self.is_empty_line(p.line) && p.line != start_line {
                break;
            }
            match self.next(p) {
                Some(n) => p = n,
                None => return Pos::new(p.line, self.line_len(p.line)),
            }
        }
        p
    }

    /// `e` / `E`: end of the current or next word.
    pub fn word_end(&self, p: Pos, big: bool) -> Pos {
        let Some(mut p) = self.next(p) else { return p };
        while class(self.char_at(p), big) == Class::Space {
            match self.next(p) {
                Some(n) => p = n,
                None => return p,
            }
        }
        let c = class(self.char_at(p), big);
        while let Some(n) = self.next(p) {
            if n.line != p.line || class(self.char_at(n), big) != c {
                break;
            }
            p = n;
        }
        p
    }

    /// True when `p` is the last char of a word (the next char differs).
    pub fn is_word_end(&self, p: Pos, big: bool) -> bool {
        let here = class(self.char_at(p), big);
        let next = class(self.char_at(Pos::new(p.line, p.col + 1)), big);
        here != Class::Space && here != next
    }

    /// `b` / `B`: start of the current or previous word.
    pub fn word_back(&self, p: Pos, big: bool) -> Pos {
        let Some(mut p) = self.prev(p) else { return p };
        while class(self.char_at(p), big) == Class::Space && !self.is_empty_line(p.line) {
            match self.prev(p) {
                Some(n) => p = n,
                None => return p,
            }
        }
        let c = class(self.char_at(p), big);
        while let Some(n) = self.prev(p) {
            if n.line != p.line || class(self.char_at(n), big) != c {
                break;
            }
            p = n;
        }
        p
    }

    /// `}`: next empty line (or end of buffer).
    pub fn paragraph_forward(&self, line: usize) -> usize {
        let mut n = line;
        while n < self.last_line() && self.is_empty_line(n) {
            n += 1;
        }
        while n < self.last_line() && !self.is_empty_line(n) {
            n += 1;
        }
        n
    }

    /// `{`: previous empty line (or start of buffer).
    pub fn paragraph_back(&self, line: usize) -> usize {
        let mut n = line;
        while n > 0 && self.is_empty_line(n) {
            n -= 1;
        }
        while n > 0 && !self.is_empty_line(n) {
            n -= 1;
        }
        n
    }

    /// `f`/`t`/`F`/`T` on the current line.
    pub fn find_in_line(&self, p: Pos, target: char, forward: bool, before: bool) -> Option<Pos> {
        let chars: Vec<char> = self.line(p.line).chars().collect();
        if forward {
            let start = p.col + 1 + usize::from(before); // `t` must skip an adjacent match
            let i = (start.min(chars.len())..chars.len()).find(|&i| chars[i] == target)?;
            Some(Pos::new(p.line, if before { i - 1 } else { i }))
        } else {
            let end = p.col.saturating_sub(usize::from(before));
            let i = (0..end).rev().find(|&i| chars[i] == target)?;
            Some(Pos::new(p.line, if before { i + 1 } else { i }))
        }
    }

    /// `%`: the bracket matching the one at or after the cursor on this line.
    pub fn matching_bracket(&self, p: Pos) -> Option<Pos> {
        let chars: Vec<char> = self.line(p.line).chars().collect();
        let col = (p.col..chars.len()).find(|&i| "()[]{}".contains(chars[i]))?;
        let c = chars[col];
        let (open, close, forward) = match c {
            '(' => ('(', ')', true),
            '[' => ('[', ']', true),
            '{' => ('{', '}', true),
            ')' => ('(', ')', false),
            ']' => ('[', ']', false),
            _ => ('{', '}', false),
        };
        self.find_pair(Pos::new(p.line, col), open, close, forward)
    }

    /// Walk from `from` to the bracket that balances it.
    fn find_pair(&self, from: Pos, open: char, close: char, forward: bool) -> Option<Pos> {
        let mut depth = 0i32;
        let mut p = from;
        loop {
            match self.char_at(p) {
                Some(c) if c == open => depth += if forward { 1 } else { -1 },
                Some(c) if c == close => depth += if forward { -1 } else { 1 },
                _ => {}
            }
            if depth == 0 {
                return Some(p);
            }
            p = if forward { self.next(p)? } else { self.prev(p)? };
        }
    }

    // ------------------------------------------------------------ text objects

    /// `iw` / `aw`: returns `[start, end)`.
    pub fn word_object(&self, p: Pos, around: bool) -> (Pos, Pos) {
        let chars: Vec<char> = self.line(p.line).chars().collect();
        if chars.is_empty() {
            return (p, p);
        }
        let col = p.col.min(chars.len() - 1);
        let c = class(Some(chars[col]), false);
        let mut start = col;
        while start > 0 && class(Some(chars[start - 1]), false) == c {
            start -= 1;
        }
        let mut end = col + 1;
        while end < chars.len() && class(Some(chars[end]), false) == c {
            end += 1;
        }
        if around {
            let trailing = end;
            while end < chars.len() && chars[end].is_whitespace() {
                end += 1;
            }
            // No trailing space: take leading space instead, like vim.
            if end == trailing {
                while start > 0 && chars[start - 1].is_whitespace() {
                    start -= 1;
                }
            }
        }
        (Pos::new(p.line, start), Pos::new(p.line, end))
    }

    /// `i"` / `a"` (and `'`, `` ` ``) on the current line.
    pub fn quote_object(&self, p: Pos, quote: char, around: bool) -> Option<(Pos, Pos)> {
        let chars: Vec<char> = self.line(p.line).chars().collect();
        let quotes: Vec<usize> = (0..chars.len()).filter(|&i| chars[i] == quote && (i == 0 || chars[i - 1] != '\\')).collect();
        // The pair around the cursor, or the first pair after it.
        let pair = quotes.chunks(2).filter(|c| c.len() == 2).find(|c| p.col <= c[1]).map(|c| (c[0], c[1]))?;
        let (open, close) = pair;
        Some(if around {
            // Like vim: include trailing whitespace, or leading if there is none.
            let mut start = open;
            let mut end = close + 1;
            while end < chars.len() && chars[end].is_whitespace() {
                end += 1;
            }
            if end == close + 1 {
                while start > 0 && chars[start - 1].is_whitespace() {
                    start -= 1;
                }
            }
            (Pos::new(p.line, start), Pos::new(p.line, end))
        } else {
            (Pos::new(p.line, open + 1), Pos::new(p.line, close))
        })
    }

    /// `i(` / `a(` and friends, across lines and nesting.
    pub fn bracket_object(&self, p: Pos, open: char, close: char, around: bool) -> Option<(Pos, Pos)> {
        // Find the enclosing open bracket by walking back.
        let mut depth = 0i32;
        let mut q = p;
        let start = loop {
            match self.char_at(q) {
                Some(c) if c == close && q != p => depth += 1,
                Some(c) if c == open => {
                    if depth == 0 {
                        break q;
                    }
                    depth -= 1;
                }
                _ => {}
            }
            q = self.prev(q)?;
        };
        let end = self.find_pair(start, open, close, true)?;
        Some(if around { (start, Pos::new(end.line, end.col + 1)) } else { (Pos::new(start.line, start.col + 1), end) })
    }

    /// `ip` / `ap`: lines of the paragraph (or blank block) under `line`.
    /// `ap` also takes the blank lines after it, or before it at the end.
    pub fn paragraph_object(&self, line: usize, around: bool) -> (usize, usize) {
        let blank = self.is_blank(line);
        let mut first = line;
        while first > 0 && self.is_blank(first - 1) == blank {
            first -= 1;
        }
        let mut last = line;
        while last < self.last_line() && self.is_blank(last + 1) == blank {
            last += 1;
        }
        if around {
            let before = last;
            while last < self.last_line() && self.is_blank(last + 1) != blank {
                last += 1;
            }
            if last == before {
                while first > 0 && self.is_blank(first - 1) != blank {
                    first -= 1;
                }
            }
        }
        (first, last)
    }

    fn is_blank(&self, line: usize) -> bool {
        self.line(line).trim().is_empty()
    }

    /// `it` / `at`: the innermost HTML/XML element around `p`.
    pub fn tag_object(&self, p: Pos, around: bool) -> Option<(Pos, Pos)> {
        let text = self.text();
        let cursor = self.offset(p);
        let chars: Vec<char> = text.chars().collect();

        // Pair open and close tags with a stack, keeping those around the cursor.
        let mut stack: Vec<(String, usize, usize)> = Vec::new();
        let mut best: Option<(usize, usize, usize, usize)> = None;
        let mut i = 0;
        while i < chars.len() {
            if chars[i] != '<' {
                i += 1;
                continue;
            }
            let Some(end) = chars[i..].iter().position(|&c| c == '>').map(|e| i + e + 1) else { break };
            let tag: String = chars[i..end].iter().collect();
            let closing = tag.starts_with("</");
            let skip = tag.starts_with("<!") || tag.starts_with("<?") || tag.ends_with("/>");
            let name: String = tag
                .trim_start_matches('<')
                .trim_start_matches('/')
                .chars()
                .take_while(|c| !c.is_whitespace() && *c != '>' && *c != '/')
                .collect::<String>()
                .to_ascii_lowercase();
            if closing {
                if let Some(at) = stack.iter().rposition(|(n, _, _)| *n == name) {
                    let (_, open_start, open_end) = stack[at].clone();
                    stack.truncate(at);
                    let contains = open_start <= cursor && cursor < end;
                    let smaller = best.is_none_or(|(s, _, _, e)| open_start >= s && end <= e);
                    if contains && smaller {
                        best = Some((open_start, open_end, i, end));
                    }
                }
            } else if !skip && !name.is_empty() {
                stack.push((name, i, end));
            }
            i = end;
        }
        let (open_start, open_end, close_start, close_end) = best?;
        Some(if around { (self.pos_at(open_start), self.pos_at(close_end)) } else { (self.pos_at(open_end), self.pos_at(close_start)) })
    }

    /// Char offset of a position in the whole text (lines joined by `\n`).
    pub fn offset(&self, p: Pos) -> usize {
        let before: usize = (0..p.line.min(self.lines.len())).map(|n| self.line_len(n) + 1).sum();
        before + p.col
    }

    /// Position of a char offset.
    pub fn pos_at(&self, mut offset: usize) -> Pos {
        for n in 0..self.lines.len() {
            let len = self.line_len(n);
            if offset <= len {
                return Pos::new(n, offset);
            }
            offset -= len + 1;
        }
        Pos::new(self.last_line(), self.line_len(self.last_line()))
    }

    /// The non-whitespace run under `p`, trimmed of quotes and brackets;
    /// used by `gx` to find a URL.
    pub fn url_at(&self, p: Pos) -> Option<String> {
        let chars: Vec<char> = self.line(p.line).chars().collect();
        if chars.is_empty() {
            return None;
        }
        let col = p.col.min(chars.len() - 1);
        let stop = |c: char| c.is_whitespace() || "\"'<>()[]{},".contains(c);
        let mut start = col;
        while start > 0 && !stop(chars[start - 1]) {
            start -= 1;
        }
        let mut end = col;
        while end < chars.len() && !stop(chars[end]) {
            end += 1;
        }
        let word: String = chars[start..end].iter().collect();
        let lower = word.to_ascii_lowercase();
        (lower.starts_with("http://") || lower.starts_with("https://")).then_some(word)
    }

    // ------------------------------------------------------------ search

    /// Next match of `needle` after (or before) `p`, wrapping around.
    /// Smart case: case-insensitive unless the needle has an uppercase letter.
    pub fn search(&self, p: Pos, needle: &str, forward: bool) -> Option<Pos> {
        if needle.is_empty() {
            return None;
        }
        let ignore_case = !needle.chars().any(char::is_uppercase);
        let norm = |s: &str| if ignore_case { s.to_lowercase() } else { s.to_string() };
        let needle = norm(needle);

        let matches_in = |line: usize| -> Vec<usize> {
            let text = norm(self.line(line));
            text.match_indices(&needle).map(|(byte, _)| text[..byte].chars().count()).collect()
        };

        let total = self.line_count();
        for step in 0..=total {
            let line = if forward { (p.line + step) % total } else { (p.line + total - step % total) % total };
            let found = matches_in(line);
            let hit = if forward {
                found.into_iter().find(|&c| step > 0 || c > p.col)
            } else {
                found.into_iter().rev().find(|&c| step > 0 || c < p.col)
            };
            if let Some(col) = hit {
                return Some(Pos::new(line, col));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_and_delete_across_lines() {
        let mut b = Buffer::from_text("hello world");
        let end = b.insert(Pos::new(0, 5), ",\nbig");
        assert_eq!(b.text(), "hello,\nbig world");
        assert_eq!(end, Pos::new(1, 3));
        let removed = b.delete(Pos::new(0, 5), Pos::new(1, 3));
        assert_eq!(removed, ",\nbig");
        assert_eq!(b.text(), "hello world");
    }

    #[test]
    fn word_motions() {
        let b = Buffer::from_text("foo.bar baz\n\nqux");
        assert_eq!(b.word_forward(Pos::new(0, 0), false), Pos::new(0, 3));
        assert_eq!(b.word_forward(Pos::new(0, 0), true), Pos::new(0, 8));
        assert_eq!(b.word_forward(Pos::new(0, 8), false), Pos::new(1, 0));
        assert_eq!(b.word_end(Pos::new(0, 0), false), Pos::new(0, 2));
        assert_eq!(b.word_back(Pos::new(0, 8), false), Pos::new(0, 4));
    }

    #[test]
    fn multibyte_text() {
        let mut b = Buffer::from_text("héllo wörld");
        assert_eq!(b.word_forward(Pos::new(0, 0), false), Pos::new(0, 6));
        b.delete(Pos::new(0, 0), Pos::new(0, 6));
        assert_eq!(b.text(), "wörld");
    }

    #[test]
    fn objects_and_brackets() {
        let b = Buffer::from_text(r#"{"name": "a b", "list": [1, (2)]}"#);
        let (s, e) = b.quote_object(Pos::new(0, 11), '"', false).unwrap();
        assert_eq!(b.slice(s, e), "a b");
        let (s, e) = b.bracket_object(Pos::new(0, 26), '[', ']', false).unwrap();
        assert_eq!(b.slice(s, e), "1, (2)");
        let (s, e) = b.bracket_object(Pos::new(0, 3), '{', '}', true).unwrap();
        assert_eq!(b.slice(s, e), r#"{"name": "a b", "list": [1, (2)]}"#);
        assert_eq!(b.matching_bracket(Pos::new(0, 0)), Some(Pos::new(0, 32)));
    }

    #[test]
    fn tag_objects() {
        let b = Buffer::from_text("<div>\n  <p class=\"x\">hi <b>there</b></p>\n</div>");
        let (s, e) = b.tag_object(Pos::new(1, 16), false).unwrap();
        assert_eq!(b.slice(s, e), "hi <b>there</b>");
        let (s, e) = b.tag_object(Pos::new(1, 20), false).unwrap();
        assert_eq!(b.slice(s, e), "there");
        let (s, e) = b.tag_object(Pos::new(1, 20), true).unwrap();
        assert_eq!(b.slice(s, e), "<b>there</b>");
        let (s, e) = b.tag_object(Pos::new(0, 1), false).unwrap();
        assert_eq!(b.slice(s, e), "\n  <p class=\"x\">hi <b>there</b></p>\n");
    }

    #[test]
    fn paragraph_objects() {
        let b = Buffer::from_text("a\nb\n\n\nc\nd");
        assert_eq!(b.paragraph_object(0, false), (0, 1));
        assert_eq!(b.paragraph_object(0, true), (0, 3));
        assert_eq!(b.paragraph_object(5, true), (2, 5));
        assert_eq!(b.paragraph_object(2, false), (2, 3));
    }

    #[test]
    fn urls_and_offsets() {
        let b = Buffer::from_text("x\n\"url\": \"https://api.dev/a?b=1\",");
        assert_eq!(b.url_at(Pos::new(1, 15)).as_deref(), Some("https://api.dev/a?b=1"));
        assert_eq!(b.url_at(Pos::new(1, 1)), None);
        assert_eq!(b.pos_at(b.offset(Pos::new(1, 4))), Pos::new(1, 4));
    }

    #[test]
    fn smart_case_search_wraps() {
        let b = Buffer::from_text("Token\nid\ntoken");
        assert_eq!(b.search(Pos::new(0, 0), "token", true), Some(Pos::new(2, 0)));
        assert_eq!(b.search(Pos::new(2, 0), "token", true), Some(Pos::new(0, 0)));
        assert_eq!(b.search(Pos::new(0, 0), "Token", true), Some(Pos::new(0, 0)));
    }
}
