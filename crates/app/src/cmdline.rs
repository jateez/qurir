//! The `:` command line: editing, and Tab completion with a menu.
//!
//! Keys follow vim's command line where it has them:
//! - `←`/`→`, `Home`/`End`, `Ctrl-b`/`Ctrl-e` move
//! - `Ctrl-w` deletes a word, `Ctrl-u` everything before the cursor
//! - `Tab`/`Shift-Tab` complete and cycle; `Ctrl-n`/`Ctrl-p` cycle too while
//!   the menu is open, and recall history otherwise (as do `↑`/`↓`)
//!
//! What to complete is up to the caller (it knows the workspace); this type
//! only edits text and keeps the menu.

use qurir_vim::{Key, KeyPress};

#[derive(Debug, Default)]
pub struct CommandLine {
    text: String,
    /// Byte index into `text`, always on a char boundary.
    cursor: usize,
    menu: Option<Menu>,
}

#[derive(Debug)]
pub struct Menu {
    pub items: Vec<String>,
    /// `None` while what was typed is shown (after cycling past the end).
    pub selected: Option<usize>,
    /// Where the completed word starts in the text.
    start: usize,
    typed: String,
}

/// What the caller should do after a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    None,
    Run,
    Close,
    /// Tab: complete forward (`true`) or back.
    Complete(bool),
    /// Recall history, older (`true`) or newer.
    Recall(bool),
}

/// What is being completed, from the text before the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target<'a> {
    /// The command name itself.
    Command(&'a str),
    /// The argument after `command` (everything after the first space).
    Arg { command: &'a str, arg: &'a str },
}

/// The caller's answer: replace the target from byte `from` (counted within
/// the command name or the argument) with one of `items`.
#[derive(Debug, Default)]
pub struct Candidates {
    pub from: usize,
    pub items: Vec<String>,
}

impl CommandLine {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        Self { cursor: text.len(), text, menu: None }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The text split at the cursor, for drawing.
    pub fn split(&self) -> (&str, &str) {
        self.text.split_at(self.cursor)
    }

    pub fn menu(&self) -> Option<&Menu> {
        self.menu.as_ref()
    }

    pub fn set_text(&mut self, text: String) {
        *self = Self::new(text);
    }

    pub fn handle(&mut self, key: KeyPress) -> Action {
        let menu_open = self.menu.is_some();
        let action = match (key.key, key.ctrl) {
            (Key::Esc, _) | (Key::Char('c' | '['), true) => return Action::Close,
            (Key::Enter, _) => return Action::Run,
            (Key::Tab, false) => return Action::Complete(true),
            (Key::BackTab, _) => return Action::Complete(false),
            (Key::Char('n'), true) if menu_open => return Action::Complete(true),
            (Key::Char('p'), true) if menu_open => return Action::Complete(false),
            (Key::Up, _) | (Key::Char('p'), true) => return Action::Recall(true),
            (Key::Down, _) | (Key::Char('n'), true) => return Action::Recall(false),
            (Key::Backspace, _) | (Key::Char('h'), true) => {
                if self.text.is_empty() {
                    return Action::Close;
                }
                if let Some(prev) = self.prev_boundary() {
                    self.text.replace_range(prev..self.cursor, "");
                    self.cursor = prev;
                }
                Action::None
            }
            (Key::Delete, _) => {
                if let Some(next) = self.next_boundary() {
                    self.text.replace_range(self.cursor..next, "");
                }
                Action::None
            }
            (Key::Left, _) => {
                self.cursor = self.prev_boundary().unwrap_or(0);
                Action::None
            }
            (Key::Right, _) => {
                self.cursor = self.next_boundary().unwrap_or(self.text.len());
                Action::None
            }
            (Key::Home, _) | (Key::Char('b'), true) => {
                self.cursor = 0;
                Action::None
            }
            (Key::End, _) | (Key::Char('e'), true) => {
                self.cursor = self.text.len();
                Action::None
            }
            (Key::Char('w'), true) => {
                let before = &self.text[..self.cursor];
                let trimmed = before.trim_end();
                let start = trimmed.rfind(|c: char| c.is_whitespace() || matches!(c, '/' | '\\')).map_or(0, |i| i + 1);
                // Deleting right after a separator takes the separator too.
                let start = if start == self.cursor { start.saturating_sub(1) } else { start };
                self.text.replace_range(start..self.cursor, "");
                self.cursor = start;
                Action::None
            }
            (Key::Char('u'), true) => {
                self.text.replace_range(..self.cursor, "");
                self.cursor = 0;
                Action::None
            }
            (Key::Char(c), false) => {
                self.text.insert(self.cursor, c);
                self.cursor += c.len_utf8();
                Action::None
            }
            _ => return Action::None,
        };
        // Any edit or move ends a completion.
        self.menu = None;
        action
    }

    /// What Tab would complete now.
    pub fn target(&self) -> Target<'_> {
        let before = &self.text[..self.cursor];
        match before.split_once(char::is_whitespace) {
            None => Target::Command(before),
            Some((command, arg)) => Target::Arg { command, arg: arg.trim_start() },
        }
    }

    /// Tab: open the menu with `candidates()` (asked only when no menu is
    /// open), or move through it. The selected item replaces the word as you
    /// go, like nvim's wildmenu; one match is taken straight away.
    pub fn complete(&mut self, forward: bool, candidates: impl FnOnce(Target<'_>) -> Candidates) {
        if let Some(menu) = &mut self.menu {
            let len = menu.items.len();
            // Cycling passes through "what was typed" between the ends.
            menu.selected = match (menu.selected, forward) {
                (None, true) => Some(0),
                (None, false) => Some(len - 1),
                (Some(i), true) if i + 1 < len => Some(i + 1),
                (Some(i), false) if i > 0 => Some(i - 1),
                _ => None,
            };
            let replacement = menu.selected.map_or(menu.typed.clone(), |i| menu.items[i].clone());
            let start = menu.start;
            self.replace_word(start, &replacement);
            return;
        }

        let target = self.target();
        let base = match target {
            Target::Command(_) => 0,
            Target::Arg { arg, .. } => self.cursor - arg.len(),
        };
        let found = candidates(target);
        let start = (base + found.from).min(self.cursor);
        let typed = self.text[start..self.cursor].to_string();
        let items = matching(found.items, &typed);
        match items.len() {
            0 => {}
            1 => {
                let mut item = items.into_iter().next().unwrap_or_default();
                // A finished command name gets its space; a folder doesn't,
                // so the next Tab looks inside it.
                if matches!(target, Target::Command(_)) {
                    item.push(' ');
                }
                self.replace_word(start, &item);
            }
            _ => {
                self.replace_word(start, &items[0]);
                self.menu = Some(Menu { items, selected: Some(0), start, typed });
            }
        }
    }

    /// What fits what's typed so far, best first, without changing the
    /// text: the suggestions shown while typing. A command typed in full
    /// stays in the list, so its description still shows.
    pub fn suggestions(&self, candidates: impl FnOnce(Target<'_>) -> Candidates) -> Vec<String> {
        let target = self.target();
        let base = match target {
            Target::Command(_) => 0,
            Target::Arg { arg, .. } => self.cursor - arg.len(),
        };
        let found = candidates(target);
        let start = (base + found.from).min(self.cursor);
        let typed = &self.text[start..self.cursor];
        let exact = found.items.iter().find(|i| i.eq_ignore_ascii_case(typed)).cloned();
        let mut items = matching(found.items, typed);
        if let Some(exact) = exact {
            items.insert(0, exact);
        }
        items
    }

    fn replace_word(&mut self, start: usize, with: &str) {
        self.text.replace_range(start..self.cursor, with);
        self.cursor = start + with.len();
    }

    fn prev_boundary(&self) -> Option<usize> {
        self.text[..self.cursor].char_indices().next_back().map(|(i, _)| i)
    }

    fn next_boundary(&self) -> Option<usize> {
        self.text[self.cursor..].chars().next().map(|c| self.cursor + c.len_utf8())
    }
}

/// Items starting with `typed` (ignoring case), then items containing it,
/// without duplicates.
pub fn matching(items: Vec<String>, typed: &str) -> Vec<String> {
    let typed = typed.to_lowercase();
    let (mut starts, mut contains) = (Vec::new(), Vec::new());
    for item in items {
        let lower = item.to_lowercase();
        if lower == typed && !typed.is_empty() && !item.ends_with(['/', '\\']) {
            // Already complete: offer only what's longer.
            continue;
        }
        if lower.starts_with(&typed) {
            starts.push(item);
        } else if lower.contains(&typed) {
            contains.push(item);
        }
    }
    starts.extend(contains);
    let mut seen = std::collections::HashSet::new();
    starts.retain(|i| seen.insert(i.clone()));
    starts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_keys(line: &mut CommandLine, keys: &str) {
        for c in keys.chars() {
            line.handle(KeyPress::char(c));
        }
    }

    fn names(items: &[&str]) -> Candidates {
        Candidates { from: 0, items: items.iter().map(|s| s.to_string()).collect() }
    }

    #[test]
    fn edits_in_the_middle() {
        let mut line = CommandLine::new("");
        type_keys(&mut line, "env dv");
        line.handle(KeyPress::key(Key::Left));
        type_keys(&mut line, "e");
        assert_eq!(line.text(), "env dev");
        line.handle(KeyPress::key(Key::Home));
        line.handle(KeyPress::key(Key::Delete));
        assert_eq!(line.text(), "nv dev");
        line.handle(KeyPress::ctrl('e'));
        line.handle(KeyPress::ctrl('w'));
        assert_eq!(line.text(), "nv ");
        line.handle(KeyPress::ctrl('u'));
        assert_eq!(line.text(), "");
        assert_eq!(line.handle(KeyPress::key(Key::Backspace)), Action::Close);
    }

    #[test]
    fn ctrl_w_stops_at_path_separators() {
        let mut line = CommandLine::new("open /home/me/work");
        line.handle(KeyPress::ctrl('w'));
        assert_eq!(line.text(), "open /home/me/");
        line.handle(KeyPress::ctrl('w'));
        assert_eq!(line.text(), "open /home/me");
    }

    #[test]
    fn handles_multibyte_text() {
        let mut line = CommandLine::new("let x=é");
        line.handle(KeyPress::key(Key::Left));
        line.handle(KeyPress::key(Key::Backspace));
        assert_eq!(line.text(), "let xé");
        assert_eq!(line.split(), ("let x", "é"));
    }

    #[test]
    fn one_command_match_completes_with_a_space() {
        let mut line = CommandLine::new("cha");
        line.complete(true, |t| {
            assert_eq!(t, Target::Command("cha"));
            names(&["chain", "env", "open"])
        });
        assert_eq!(line.text(), "chain ");
        assert!(line.menu().is_none());
    }

    #[test]
    fn several_matches_cycle_through_a_menu_and_back_to_what_was_typed() {
        let mut line = CommandLine::new("env d");
        let envs = || names(&["development", "dev-local", "production"]);
        line.complete(true, |t| {
            assert_eq!(t, Target::Arg { command: "env", arg: "d" });
            envs()
        });
        assert_eq!(line.text(), "env development");
        // Names starting with `d` first, then the one containing it.
        assert_eq!(line.menu().map(|m| m.items.clone()), Some(vec!["development".into(), "dev-local".into(), "production".into()]));
        line.complete(true, |_| unreachable!("the menu is open"));
        assert_eq!(line.text(), "env dev-local");
        line.complete(true, |_| unreachable!());
        line.complete(true, |_| unreachable!());
        assert_eq!(line.text(), "env d", "past the end shows what was typed");
        line.complete(false, |_| unreachable!());
        assert_eq!(line.text(), "env production");
        line.complete(false, |_| unreachable!());
        // Typing closes the menu and keeps the choice.
        type_keys(&mut line, "!");
        assert!(line.menu().is_none());
        assert_eq!(line.text(), "env dev-local!");
    }

    #[test]
    fn completes_only_the_last_part_when_asked() {
        // `:wsl distro Ub` completes just `Ub`.
        let mut line = CommandLine::new("wsl distro Ub");
        line.complete(true, |t| {
            let Target::Arg { arg, .. } = t else { panic!() };
            Candidates { from: arg.rfind(' ').map_or(0, |i| i + 1), items: vec!["Ubuntu".into(), "Ubuntu-24.04".into()] }
        });
        assert_eq!(line.text(), "wsl distro Ubuntu");
    }

    #[test]
    fn suggestions_follow_typing_without_changing_the_text() {
        let line = CommandLine::new("th");
        let commands = |_: Target<'_>| names(&["theme", "tabnew", "table", "with-th"]);
        assert_eq!(line.suggestions(commands), vec!["theme", "with-th"]);
        assert_eq!(line.text(), "th");
        // Typed in full: still listed (its description shows), first.
        assert_eq!(CommandLine::new("table").suggestions(commands), vec!["table"]);
        // An argument: matched against what's typed after the command.
        let envs = |t: Target<'_>| {
            assert_eq!(t, Target::Arg { command: "env", arg: "pr" });
            names(&["dev", "prod", "preview"])
        };
        assert_eq!(CommandLine::new("env pr").suggestions(envs), vec!["prod", "preview"]);
    }

    #[test]
    fn matching_prefers_prefixes_and_ignores_case() {
        let items = vec!["Login".into(), "auth/login".into(), "logout".into(), "other".into()];
        assert_eq!(matching(items, "log"), vec!["Login", "logout", "auth/login"]);
        assert_eq!(matching(vec!["dev".into()], "dev"), Vec::<String>::new(), "nothing longer to offer");
        assert_eq!(matching(vec!["src/".into()], "src/"), vec!["src/"], "a folder can still be entered");
    }
}
