//! Insert-mode completion, keyed like blink.cmp's default preset:
//! Ctrl-n / Ctrl-p cycle and insert, Ctrl-y accepts, Ctrl-e cancels,
//! Ctrl-Space opens the menu.
//!
//! Candidates are words from the buffer (nearest lines first) followed by
//! extra words from the UI, such as `{{token}}` or `Content-Type`.

use std::collections::HashSet;

use crate::buffer::{Buffer, Pos};

/// Most items shown in the menu.
const MAX_ITEMS: usize = 50;
/// Lines scanned around the cursor, so huge responses stay fast.
const SCAN_LINES: usize = 5_000;

/// An open completion menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub(crate) items: Vec<String>,
    /// `None` means the typed text is shown; the UI highlights item 0 as
    /// the one Ctrl-y would accept.
    pub(crate) selected: Option<usize>,
    pub(crate) start: Pos,
    pub(crate) typed: String,
}

impl Completion {
    pub fn items(&self) -> &[String] {
        &self.items
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Where the completed word starts; the UI draws the menu below it.
    pub fn anchor(&self) -> Pos {
        self.start
    }

    /// The item Ctrl-y would insert.
    pub(crate) fn current(&self) -> &str {
        &self.items[self.selected.unwrap_or(0)]
    }

    /// Step through the items and back to the typed text, like vim.
    pub(crate) fn step(&mut self, forward: bool) {
        let len = self.items.len();
        self.selected = match (self.selected, forward) {
            (None, true) => Some(0),
            (None, false) => Some(len - 1),
            (Some(i), true) if i + 1 < len => Some(i + 1),
            (Some(i), false) if i > 0 => Some(i - 1),
            _ => None,
        };
    }

    /// Text that belongs between `start` and the cursor.
    pub(crate) fn shown(&self) -> &str {
        match self.selected {
            Some(i) => &self.items[i],
            None => &self.typed,
        }
    }
}

pub(crate) fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

/// The word being typed before `cursor`: word characters and `$`, plus a
/// leading `{{` so `{{to` completes to `{{token}}`.
pub(crate) fn prefix_start(buffer: &Buffer, cursor: Pos) -> Pos {
    let chars: Vec<char> = buffer.line(cursor.line).chars().take(cursor.col).collect();
    let mut start = chars.len();
    while start > 0 && (is_word_char(chars[start - 1]) || chars[start - 1] == '$') {
        start -= 1;
    }
    if start >= 2 && chars[start - 2] == '{' && chars[start - 1] == '{' {
        start -= 2;
    }
    Pos::new(cursor.line, start)
}

/// Open a menu for the word before `cursor`, or `None` if nothing matches.
pub(crate) fn open(buffer: &Buffer, cursor: Pos, extra: &[String]) -> Option<Completion> {
    let start = prefix_start(buffer, cursor);
    let typed = buffer.slice(start, cursor);
    let items = candidates(buffer, cursor, &typed, extra);
    (!items.is_empty()).then_some(Completion { items, selected: None, start, typed })
}

/// Matching words, nearest first, without duplicates. Smart case: an
/// uppercase letter in the prefix makes matching case-sensitive.
fn candidates(buffer: &Buffer, cursor: Pos, prefix: &str, extra: &[String]) -> Vec<String> {
    let case_sensitive = prefix.chars().any(char::is_uppercase);
    let lower = prefix.to_lowercase();
    let matches =
        |word: &str| word != prefix && if case_sensitive { word.starts_with(prefix) } else { word.to_lowercase().starts_with(&lower) };

    let mut seen = HashSet::new();
    let mut items = Vec::new();
    let mut add = |word: &str| {
        if items.len() < MAX_ITEMS && matches(word) && seen.insert(word.to_string()) {
            items.push(word.to_string());
        }
    };

    for line in lines_by_distance(cursor.line, buffer.line_count()) {
        for word in buffer.line(line).split(|c| !is_word_char(c)) {
            // The word under the cursor is the prefix itself; skip it.
            if word.chars().count() >= 2 {
                add(word);
            }
        }
    }
    for word in extra {
        add(word);
    }
    items
}

/// `center, center-1, center+1, center-2, ...` within the buffer.
fn lines_by_distance(center: usize, count: usize) -> impl Iterator<Item = usize> {
    (0..SCAN_LINES.min(count * 2)).filter_map(move |i| {
        let d = i.div_ceil(2);
        let line = if i % 2 == 1 { center.checked_sub(d)? } else { center + d };
        (line < count).then_some(line)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_words_first_and_no_duplicates() {
        let buffer = Buffer::from_text("token_far\nother\ntoken_near tok");
        let menu = open(&buffer, Pos::new(2, 14), &[]).unwrap();
        assert_eq!(menu.items, ["token_near", "token_far"]);
        assert_eq!(menu.typed, "tok");
    }

    #[test]
    fn variables_need_braces_and_come_from_extras() {
        let buffer = Buffer::from_text("Bearer {{to");
        let extra = vec!["{{token}}".to_string(), "{{baseUrl}}".to_string()];
        let menu = open(&buffer, Pos::new(0, 11), &extra).unwrap();
        assert_eq!(menu.items, ["{{token}}"]);
        assert_eq!(menu.start, Pos::new(0, 7));
    }

    #[test]
    fn smart_case() {
        let buffer = Buffer::from_text("Content-Type content x");
        assert_eq!(open(&buffer, Pos::new(0, 22), &[]), None);
        let buffer = Buffer::from_text("Content-Type content\nco");
        assert_eq!(open(&buffer, Pos::new(1, 2), &[]).unwrap().items, ["Content-Type", "content"]);
        let buffer = Buffer::from_text("Content-Type content\nCo");
        assert_eq!(open(&buffer, Pos::new(1, 2), &[]).unwrap().items, ["Content-Type"]);
    }

    #[test]
    fn stepping_wraps_through_the_typed_text() {
        let mut menu = Completion { items: vec!["a".into(), "b".into()], selected: None, start: Pos::default(), typed: String::new() };
        menu.step(true);
        menu.step(true);
        assert_eq!(menu.selected, Some(1));
        menu.step(true);
        assert_eq!(menu.selected, None);
        menu.step(false);
        assert_eq!(menu.selected, Some(1));
    }
}
