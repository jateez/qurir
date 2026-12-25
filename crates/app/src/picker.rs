//! A fuzzy picker, like Telescope or Postman's search: type to filter,
//! Ctrl-n / Ctrl-p to move, Enter to choose, Esc to close.
//!
//! Each word of the query must match, in any order and in any searchable
//! field, so `post login` finds `POST {{base}}/auth/login`. Within a word the
//! letters must appear in order (`lgn` finds `login`). Matches at word
//! starts and in runs rank first; a match in the label beats one only in the
//! URL.

/// What the chosen item is used for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerKind {
    Request,
    /// Requests in every recent workspace.
    AnyRequest,
    Workspace,
    Environment,
    Theme,
    Variable,
    History,
    Sample,
    Chain,
    /// The command palette (Ctrl-Shift-P).
    Command,
}

impl PickerKind {
    pub fn title(self) -> &'static str {
        match self {
            PickerKind::Request => "Requests",
            PickerKind::AnyRequest => "All workspaces",
            PickerKind::Workspace => "Workspaces",
            PickerKind::Environment => "Environments",
            PickerKind::Theme => "Themes",
            PickerKind::Variable => "Variables",
            PickerKind::History => "History",
            PickerKind::Sample => "Samples",
            PickerKind::Chain => "Chains",
            PickerKind::Command => "Commands",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PickerItem {
    /// Shown, matched, and highlighted where it matched.
    pub label: String,
    /// Shown dimmed on the right, and matched too.
    pub detail: String,
    /// More text to match that isn't shown (a full path, a request's name).
    pub hidden: String,
    /// Passed back when chosen (a request id, theme name, ...).
    pub value: String,
}

impl PickerItem {
    pub fn new(label: impl Into<String>, detail: impl Into<String>, value: impl Into<String>) -> Self {
        Self { label: label.into(), detail: detail.into(), hidden: String::new(), value: value.into() }
    }

    pub fn hidden(mut self, text: impl Into<String>) -> Self {
        self.hidden = text.into();
        self
    }
}

struct Match {
    item: usize,
    score: i64,
    /// Char indexes of the label that matched, for highlighting.
    hits: Vec<usize>,
}

pub struct Picker {
    pub kind: PickerKind,
    pub query: String,
    items: Vec<PickerItem>,
    /// What matches `query`, best first.
    matches: Vec<Match>,
    pub selected: usize,
}

/// Rows the picker shows at once.
pub const VISIBLE_ROWS: usize = 12;

impl Picker {
    pub fn new(kind: PickerKind, items: Vec<PickerItem>) -> Self {
        let mut picker = Self { kind, query: String::new(), items, matches: Vec::new(), selected: 0 };
        picker.refilter();
        picker
    }

    /// Append asynchronously loaded items while preserving the user's query
    /// and highlighted item (if still present).
    pub fn extend_items(&mut self, extra: Vec<PickerItem>) {
        if extra.is_empty() {
            return;
        }
        let current_value = self.chosen().map(|i| i.value.clone());
        self.items.extend(extra);
        self.refilter();
        if let Some(val) = current_value {
            self.select(|i| i.value == val);
        }
    }

    pub fn push(&mut self, c: char) {
        self.query.push(c);
        self.refilter();
    }

    pub fn pop(&mut self) {
        self.query.pop();
        self.refilter();
    }

    pub fn clear(&mut self) {
        self.query.clear();
        self.refilter();
    }

    pub fn step(&mut self, forward: bool) {
        let len = self.matches.len();
        if len == 0 {
            return;
        }
        self.selected = if forward { (self.selected + 1) % len } else { (self.selected + len - 1) % len };
    }

    /// Move the selection to the first match `is` accepts, if any.
    pub fn select(&mut self, is: impl Fn(&PickerItem) -> bool) {
        if let Some(i) = self.matches.iter().position(|m| is(&self.items[m.item])) {
            self.selected = i;
        }
    }

    pub fn chosen(&self) -> Option<&PickerItem> {
        self.matches.get(self.selected).map(|m| &self.items[m.item])
    }

    /// The first row isible returns, so a click on row n picks match
    /// irst_visible() + n.
    pub fn first_visible(&self) -> usize {
        self.selected.saturating_sub(VISIBLE_ROWS - 1)
    }

    pub fn select_row(&mut self, row: usize) {
        if row < self.matches.len() {
            self.selected = row;
        }
    }

    pub fn match_count(&self) -> usize {
        self.matches.len()
    }

    /// The rows to draw, scrolled so the selection is visible: each item,
    /// whether it's selected, and which label characters matched.
    pub fn visible(&self) -> impl Iterator<Item = (&PickerItem, bool, &[usize])> {
        let start = self.first_visible();
        self.matches
            .iter()
            .enumerate()
            .skip(start)
            .take(VISIBLE_ROWS)
            .map(|(row, m)| (&self.items[m.item], row == self.selected, m.hits.as_slice()))
    }

    fn refilter(&mut self) {
        let words: Vec<&str> = self.query.split_whitespace().collect();
        self.matches = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| match_item(&words, item).map(|(score, hits)| Match { item: i, score, hits }))
            .collect();
        // Stable sort keeps the original order among equal scores.
        self.matches.sort_by_key(|m| std::cmp::Reverse(m.score));
        self.selected = 0;
    }
}

/// Every word must match the label, the detail or the hidden text.
fn match_item(words: &[&str], item: &PickerItem) -> Option<(i64, Vec<usize>)> {
    let mut total = 0;
    let mut hits = Vec::new();
    for word in words {
        let in_label = fuzzy(word, &item.label);
        let elsewhere = [&item.detail, &item.hidden].into_iter().filter_map(|text| fuzzy(word, text)).map(|(s, _)| s).max();
        // The label counts double: it's what you're looking for.
        match (in_label, elsewhere) {
            (Some((s, h)), other) if other.is_none_or(|o| s * 2 >= o) => {
                total += s * 2;
                hits.extend(h);
            }
            (_, Some(s)) => total += s,
            (_, None) => return None,
        }
    }
    hits.sort_unstable();
    hits.dedup();
    Some((total, hits))
}

/// Score `query` against `text` as a subsequence, ignoring case, and the
/// char indexes that matched. Tries each place the first letter appears
/// and keeps the best, so `login` in `auth/logout-login` lands on `login`.
pub fn fuzzy(query: &str, text: &str) -> Option<(i64, Vec<usize>)> {
    /// Places tried for the first letter, so a long text stays cheap.
    const STARTS: usize = 32;
    let query: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    let Some(&first) = query.first() else { return Some((0, Vec::new())) };
    let text: Vec<char> = text.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect();
    let is_start = |i: usize| i == 0 || matches!(text[i - 1], '/' | ' ' | '-' | '_' | '.' | '{' | '}' | ':' | '?' | '&' | '=');

    (0..text.len())
        .filter(|&i| text[i] == first)
        .take(STARTS)
        .filter_map(|start| {
            let mut hits = vec![start];
            let mut score = if is_start(start) { 10 } else { 2 };
            let mut pos = start + 1;
            for &q in &query[1..] {
                let found = (pos..text.len()).find(|&i| text[i] == q)?;
                score += if found == pos {
                    8 // a run
                } else if is_start(found) {
                    6
                } else {
                    1
                };
                score -= (found - pos).min(10) as i64;
                hits.push(found);
                pos = found + 1;
            }
            // Earlier and in shorter texts is a little better.
            score -= (start / 8) as i64 + (text.len() / 32) as i64;
            Some((score, hits))
        })
        .max_by_key(|(score, _)| *score)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(label: &str) -> PickerItem {
        PickerItem::new(label, "", label)
    }

    fn search(picker: &mut Picker, query: &str) -> Vec<String> {
        picker.clear();
        for c in query.chars() {
            picker.push(c);
        }
        picker.visible().map(|(item, ..)| item.label.clone()).collect()
    }

    #[test]
    fn subsequence_with_word_starts_first() {
        assert!(fuzzy("lgn", "auth/login").is_some());
        assert!(fuzzy("xyz", "auth/login").is_none());
        let mut picker = Picker::new(PickerKind::Request, vec![item("docs/upload"), item("auth/login"), item("orders/list")]);
        assert_eq!(search(&mut picker, "log"), vec!["auth/login"]);
    }

    #[test]
    fn finds_the_best_place_not_the_first() {
        let (_, hits) = fuzzy("login", "auth/logout-login").unwrap();
        assert_eq!(hits, vec![12, 13, 14, 15, 16]);
    }

    #[test]
    fn words_match_any_field_in_any_order() {
        let items = vec![
            PickerItem::new("auth/login", "POST  {{base}}/sessions", "a"),
            PickerItem::new("auth/logout", "POST  {{base}}/auth/logout", "b"),
            PickerItem::new("user/profile", "GET  {{base}}/user/me", "c"),
        ];
        let mut picker = Picker::new(PickerKind::Request, items);
        assert_eq!(search(&mut picker, "post login"), vec!["auth/login"]);
        assert_eq!(search(&mut picker, "login post"), vec!["auth/login"], "order doesn't matter");
        assert_eq!(search(&mut picker, "sessions"), vec!["auth/login"], "the URL is searched");
        assert_eq!(search(&mut picker, "get"), vec!["user/profile"]);
        assert_eq!(search(&mut picker, "me"), vec!["user/profile"], "found by URL only");
    }

    #[test]
    fn label_matches_rank_above_url_matches_and_are_highlighted() {
        let items = vec![PickerItem::new("orders/list", "GET  /api/profile", "a"), PickerItem::new("user/profile", "GET  /api/u", "b")];
        let mut picker = Picker::new(PickerKind::Request, items);
        assert_eq!(search(&mut picker, "profile"), vec!["user/profile", "orders/list"]);
        let hits: Vec<usize> = picker.visible().next().unwrap().2.to_vec();
        assert_eq!(hits, (5..12).collect::<Vec<_>>());
    }

    #[test]
    fn hidden_text_is_searched() {
        let mut picker = Picker::new(PickerKind::Workspace, vec![PickerItem::new("shop", "", "x").hidden("/home/me/work/acme/shop")]);
        assert_eq!(search(&mut picker, "acme"), vec!["shop"]);
    }

    #[test]
    fn stepping_wraps() {
        let mut picker = Picker::new(PickerKind::Theme, vec![item("a"), item("b")]);
        picker.step(false);
        assert_eq!(picker.chosen().unwrap().label, "b");
        picker.step(true);
        assert_eq!(picker.chosen().unwrap().label, "a");
    }
}
