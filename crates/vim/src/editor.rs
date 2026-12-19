//! Modes, keys and commands on top of [`Buffer`].

use std::collections::{HashMap, VecDeque};

use crate::buffer::{Buffer, Edit, Pos};
use crate::complete::{self, Completion};

mod find;
mod plain;

pub use find::MATCH_LIMIT;

/// Caps that keep memory and work bounded no matter what is typed.
const UNDO_LIMIT: usize = 200;
const JUMP_LIMIT: usize = 100;
const MACRO_DEPTH_LIMIT: usize = 20;
/// Keys a single top-level key press may replay through `.` and macros
/// (stops `qa@aq@a`-style infinite loops).
const REPLAY_BUDGET: usize = 100_000;
/// Columns of context kept left and right of the cursor.
const SIDE_SCROLL_OFF: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Insert,
    Visual,
    VisualLine,
    /// Typing a `/` or `?` search.
    Search {
        forward: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Esc,
    Enter,
    Backspace,
    Delete,
    Tab,
    /// Shift-Tab.
    BackTab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyPress {
    pub key: Key,
    pub ctrl: bool,
    /// Shift on a named key (Shift+arrow selects when vim is off). Letters
    /// arrive already shifted, with this false.
    pub shift: bool,
}

impl KeyPress {
    pub fn char(c: char) -> Self {
        Self { key: Key::Char(c), ctrl: false, shift: false }
    }
    pub fn ctrl(c: char) -> Self {
        Self { key: Key::Char(c), ctrl: true, shift: false }
    }
    pub fn key(key: Key) -> Self {
        Self { key, ctrl: false, shift: false }
    }
    pub fn with_ctrl(self) -> Self {
        Self { ctrl: true, ..self }
    }
    pub fn with_shift(self) -> Self {
        Self { shift: true, ..self }
    }
}

/// The system clipboard, supplied by the UI. The unnamed register syncs with
/// it (like `clipboard=unnamedplus`), so `yy` here pastes in Windows.
pub trait Clipboard {
    fn read(&mut self) -> Option<String>;
    fn write(&mut self, text: &str);
}

/// A clipboard that is only a string, for tests and headless use.
#[derive(Default)]
pub struct MemoryClipboard(pub Option<String>);

impl Clipboard for MemoryClipboard {
    fn read(&mut self) -> Option<String> {
        self.0.clone()
    }
    fn write(&mut self, text: &str) {
        self.0 = Some(text.to_string());
    }
}

/// Things the editor asks the UI to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// `gx` on a URL.
    OpenUrl(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Handled by the editor.
    Handled,
    /// Not an editor key (e.g. `:` or Ctrl+Enter); the UI should handle it.
    Unhandled,
}

/// Formats text for `=`, e.g. pretty JSON. Returns `None` if it can't.
pub type Formatter = Box<dyn Fn(&str) -> Option<String>>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Register {
    text: String,
    linewise: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operator {
    Delete,
    Change,
    Yank,
    Indent,
    Outdent,
    Format,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    None,
    G,
    Z,
    Find { forward: bool, before: bool },
    Replace,
    Register,
    Object { around: bool },
    MacroRecord,
    MacroPlay,
}

/// Where a motion lands and how an operator treats the range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Span {
    /// End excluded (`w`, `b`, `h`, `l`, `0`).
    Exclusive(Pos),
    /// End included (`e`, `$`, `f`, `%`).
    Inclusive(Pos),
    /// Whole lines (`j`, `k`, `gg`, `G`).
    Lines(usize),
    /// Waiting for another key; nothing to do yet.
    Wait,
}

/// A text object's range.
enum Object {
    Chars(Pos, Pos),
    Lines(usize, usize),
}

/// One undo step: the buffer edits one command made, and where the cursor
/// was before it. Holds only the lines those edits replaced, so undo costs
/// the same on a 5 MB body as on a short one.
#[derive(Debug, Clone)]
struct Step {
    edits: Vec<Edit>,
    cursor: Pos,
}

pub struct Editor {
    pub buffer: Buffer,
    cursor: Pos,
    mode: Mode,
    anchor: Pos,
    read_only: bool,

    count: Option<usize>,
    operator: Option<Operator>,
    operator_count: Option<usize>,
    pending: Pending,
    register: Option<char>,
    registers: HashMap<char, Register>,
    last_find: Option<(char, bool, bool)>,
    search: String,
    last_search: Option<(String, bool)>,
    last_visual: Option<(Pos, Pos)>,

    undo: VecDeque<Step>,
    redo: Vec<Step>,
    /// Where the cursor was when the open undo step began.
    step_cursor: Pos,
    version: u64,
    want_col: usize,
    yanked: Option<(Pos, Pos)>,
    effects: Vec<Effect>,
    formatter: Option<Formatter>,

    // `.` repeat: keys of the change being typed, and of the last one.
    change_keys: Vec<KeyPress>,
    change_start: u64,
    last_change: Vec<KeyPress>,

    // Macros.
    recording: Option<(char, Vec<KeyPress>)>,
    macros: HashMap<char, Vec<KeyPress>>,
    last_macro: Option<char>,
    replay_depth: usize,
    replay_budget: usize,

    // Jumps.
    jumps: Vec<Pos>,
    jump_index: usize,
    is_jump: bool,

    // Insert-mode completion.
    completion: Option<Completion>,
    completion_words: Vec<String>,
    auto_complete: bool,

    // Vim off: a normal editor (see plain.rs).
    modal: bool,
    select_from: Option<Pos>,
    group: plain::Group,

    // Viewport, set by the UI.
    scroll_top: usize,
    view_lines: usize,
    scroll_off: usize,
    scroll_left: usize,
    view_cols: usize,
    scrolled: bool,
}

impl Editor {
    pub fn new(text: &str) -> Self {
        Self {
            buffer: Buffer::from_text(text),
            cursor: Pos::default(),
            mode: Mode::Normal,
            anchor: Pos::default(),
            read_only: false,
            count: None,
            operator: None,
            operator_count: None,
            pending: Pending::None,
            register: None,
            registers: HashMap::new(),
            last_find: None,
            search: String::new(),
            last_search: None,
            last_visual: None,
            undo: VecDeque::new(),
            redo: Vec::new(),
            step_cursor: Pos::default(),
            version: 0,
            want_col: 0,
            yanked: None,
            effects: Vec::new(),
            formatter: None,
            change_keys: Vec::new(),
            change_start: 0,
            last_change: Vec::new(),
            recording: None,
            macros: HashMap::new(),
            last_macro: None,
            replay_depth: 0,
            replay_budget: REPLAY_BUDGET,
            jumps: Vec::new(),
            jump_index: 0,
            is_jump: false,
            completion: None,
            completion_words: Vec::new(),
            auto_complete: false,
            modal: true,
            select_from: None,
            group: plain::Group::None,
            scroll_top: 0,
            view_lines: 40,
            scroll_off: 8,
            scroll_left: 0,
            view_cols: 200,
            scrolled: false,
        }
    }

    /// A buffer you can move around, select and yank in, but not change.
    pub fn read_only(text: &str) -> Self {
        let mut editor = Self { read_only: true, ..Self::new(text) };
        editor.buffer.set_recording(false);
        editor
    }

    /// Set what `=` uses to format (e.g. pretty JSON).
    pub fn set_formatter(&mut self, formatter: Formatter) {
        self.formatter = Some(formatter);
    }

    /// Extra completion words after the buffer's own, e.g. `{{token}}`
    /// for environment variables or header names.
    pub fn set_completion_words(&mut self, words: Vec<String>) {
        self.completion_words = words;
    }

    /// Show the menu while typing. Ctrl-n / Ctrl-p work either way.
    pub fn set_auto_complete(&mut self, on: bool) {
        self.auto_complete = on;
    }

    /// The open completion menu, for the UI to draw.
    pub fn completion(&self) -> Option<&Completion> {
        self.completion.as_ref()
    }

    // ================================================================ state

    pub fn text(&self) -> String {
        self.buffer.text()
    }

    /// Same as `self.text() == text`, without building the string.
    pub fn text_equals(&self, text: &str) -> bool {
        self.buffer.text_equals(text)
    }

    /// Replace all text (e.g. a new response). Clears undo and jumps.
    pub fn set_text(&mut self, text: &str) {
        self.buffer = Buffer::from_text(text);
        self.cursor = Pos::default();
        self.undo.clear();
        self.redo.clear();
        self.buffer.set_recording(!self.read_only);
        self.jumps.clear();
        self.jump_index = 0;
        self.scroll_top = 0;
        self.scroll_left = 0;
        self.completion = None;
        self.mode = if self.modal { Mode::Normal } else { Mode::Insert };
        self.select_from = None;
        self.group = plain::Group::None;
        self.reset_pending();
        self.changed();
    }

    pub fn cursor(&self) -> Pos {
        self.cursor
    }
    pub fn mode(&self) -> Mode {
        self.mode
    }
    /// Changes on every text change. Equal versions mean identical text (unique across all editors), so
    /// it is safe as a cache key.
    pub fn version(&self) -> u64 {
        self.buffer.stamp()
    }
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }
    pub fn search_input(&self) -> &str {
        &self.search
    }
    /// Register being recorded into, for the status line (`recording @a`).
    pub fn recording(&self) -> Option<char> {
        self.recording.as_ref().map(|(r, _)| *r)
    }

    /// First visible line.
    pub fn scroll_top(&self) -> usize {
        self.scroll_top
    }

    /// The last `/`, `?`, `*` or `#` search, for highlighting matches.
    pub fn search_pattern(&self) -> Option<&str> {
        self.last_search.as_ref().map(|(needle, _)| needle.as_str()).filter(|n| !n.is_empty())
    }

    /// First visible column.
    pub fn scroll_left(&self) -> usize {
        self.scroll_left
    }

    /// Tell the editor how many columns fit, so long lines scroll sideways.
    pub fn set_view_cols(&mut self, cols: usize) {
        self.view_cols = cols.max(1);
        self.keep_cursor_visible();
    }

    pub fn view_cols(&self) -> usize {
        self.view_cols
    }

    /// Scroll sideways by `cols` (horizontal wheel or Shift+wheel).
    pub fn scroll_cols(&mut self, cols: isize) {
        self.scroll_left = (self.scroll_left as isize + cols).max(0) as usize;
        // Keep the cursor inside the view (clamp() then keeps it on the line).
        let last = self.scroll_left + self.view_cols - 1;
        self.cursor.col = self.cursor.col.clamp(self.scroll_left, last);
        self.clamp();
    }

    /// Lines that fit in the view, as last set by the UI.
    pub fn view_lines(&self) -> usize {
        self.view_lines
    }

    /// Tell the editor how many lines fit, so paging and `H`/`M`/`L` work.
    pub fn set_view_lines(&mut self, lines: usize) {
        self.view_lines = lines.max(1);
        self.scroll_off = self.scroll_off.min(self.view_lines.saturating_sub(1) / 2);
        self.keep_cursor_visible();
    }

    /// Scroll by `lines` (mouse wheel), keeping the cursor on screen.
    pub fn scroll_by(&mut self, lines: isize) {
        let max_top = self.buffer.last_line();
        self.scroll_top = (self.scroll_top as isize + lines).clamp(0, max_top as isize) as usize;
        self.cursor_into_view();
    }

    /// Visual selection `[start, end)`; whole lines for `V`.
    pub fn selection(&self) -> Option<(Pos, Pos)> {
        if !self.modal {
            return self.select_from.filter(|&from| from != self.cursor).map(|from| order(from, self.cursor));
        }
        match self.mode {
            Mode::Visual => {
                let (a, b) = order(self.anchor, self.cursor);
                Some((a, Pos::new(b.line, b.col + 1)))
            }
            Mode::VisualLine => {
                let (a, b) = order(self.anchor, self.cursor);
                Some((Pos::new(a.line, 0), Pos::new(b.line, self.buffer.line_len(b.line))))
            }
            _ => None,
        }
    }

    /// The range just yanked, returned once, for a short highlight.
    pub fn take_yank_highlight(&mut self) -> Option<(Pos, Pos)> {
        self.yanked.take()
    }

    /// Requests for the UI (open a URL, ...), returned once.
    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// Half-typed command for the status line, e.g. `"a2d`.
    pub fn pending_keys(&self) -> String {
        let mut s = String::new();
        if let Some(r) = self.register {
            s.push('"');
            s.push(r);
        }
        if let Some(n) = self.operator_count {
            s.push_str(&n.to_string());
        }
        if let Some(op) = self.operator {
            s.push(match op {
                Operator::Delete => 'd',
                Operator::Change => 'c',
                Operator::Yank => 'y',
                Operator::Indent => '>',
                Operator::Outdent => '<',
                Operator::Format => '=',
            });
        }
        if let Some(n) = self.count {
            s.push_str(&n.to_string());
        }
        match self.pending {
            Pending::G => s.push('g'),
            Pending::Z => s.push('z'),
            Pending::MacroRecord => s.push('q'),
            Pending::MacroPlay => s.push('@'),
            _ => {}
        }
        s
    }

    // ================================================================ input

    pub fn handle(&mut self, press: KeyPress, clipboard: &mut dyn Clipboard) -> Outcome {
        if !self.modal {
            let outcome = self.plain_key(press, clipboard);
            self.keep_cursor_visible();
            return outcome;
        }
        let top_level = self.replay_depth == 0;
        if top_level {
            self.replay_budget = REPLAY_BUDGET;
            if let Some((_, keys)) = &mut self.recording {
                keys.push(press);
            }
            if self.mode == Mode::Normal && self.is_idle() {
                self.change_keys.clear();
                self.change_start = self.version;
            }
            self.change_keys.push(press);
        }

        let outcome = self.dispatch(press, clipboard);

        if top_level {
            if self.mode == Mode::Normal && self.is_idle() {
                self.finish_change();
            }
            if self.scrolled {
                self.scrolled = false;
                self.cursor_into_view();
            } else {
                self.keep_cursor_visible();
            }
        }
        outcome
    }

    /// Insert text as if typed (IME input and paste from the UI).
    pub fn type_text(&mut self, text: &str) {
        if !self.modal {
            self.plain_insert(text);
            return;
        }
        if self.mode == Mode::Insert && !self.read_only {
            self.cursor = self.buffer.insert(self.cursor, text);
            self.changed();
        }
    }

    fn is_idle(&self) -> bool {
        self.pending == Pending::None && self.operator.is_none() && self.count.is_none() && self.register.is_none()
    }

    /// A finished command that changed text becomes the `.` change.
    fn finish_change(&mut self) {
        let keys = std::mem::take(&mut self.change_keys);
        let repeatable = !matches!(
            keys.first(),
            Some(KeyPress { key: Key::Char('u' | '.' | '@' | 'q'), ctrl: false, .. })
                | Some(KeyPress { key: Key::Char('r'), ctrl: true, .. })
        );
        if self.version != self.change_start && repeatable {
            self.last_change = keys;
        }
    }

    fn dispatch(&mut self, press: KeyPress, clipboard: &mut dyn Clipboard) -> Outcome {
        match self.mode {
            Mode::Insert => self.insert_key(press),
            Mode::Search { forward } => self.search_key(press, forward),
            Mode::Normal | Mode::Visual | Mode::VisualLine => self.normal_key(press, clipboard),
        }
    }

    /// Feed recorded keys back in (for `.` and `@`).
    fn replay(&mut self, keys: &[KeyPress], clipboard: &mut dyn Clipboard) {
        if self.replay_depth >= MACRO_DEPTH_LIMIT {
            return;
        }
        self.replay_depth += 1;
        for &press in keys {
            if self.replay_budget == 0 {
                break;
            }
            self.replay_budget -= 1;
            self.dispatch(press, clipboard);
        }
        self.replay_depth -= 1;
    }

    /// Insert mode: completion keys first, then editing. Any other key
    /// closes the menu, keeping what is shown.
    fn insert_key(&mut self, press: KeyPress) -> Outcome {
        let menu_open = self.completion.is_some();
        if press.ctrl {
            match press.key {
                Key::Char('n') => return self.cycle_completion(true),
                Key::Char('p') => return self.cycle_completion(false),
                Key::Char(' ') => {
                    self.completion = complete::open(&self.buffer, self.cursor, &self.completion_words);
                    return Outcome::Handled;
                }
                Key::Char('y') if menu_open => {
                    if let Some(menu) = self.completion.take() {
                        let text = menu.current().to_string();
                        self.replace_typed(menu.start, &text);
                    }
                    return Outcome::Handled;
                }
                Key::Char('e') if menu_open => {
                    if let Some(menu) = self.completion.take() {
                        self.replace_typed(menu.start, &menu.typed);
                    }
                    return Outcome::Handled;
                }
                _ => {}
            }
        }
        self.completion = None;
        let outcome = self.insert_edit(press);

        // Keep the menu in step with typing, like blink.cmp.
        let typing = match press.key {
            Key::Char(c) if !press.ctrl => complete::is_word_char(c) || c == '$' || c == '{',
            Key::Backspace => menu_open,
            _ => false,
        };
        if typing && self.mode == Mode::Insert && (self.auto_complete || menu_open) {
            let start = complete::prefix_start(&self.buffer, self.cursor);
            if start != self.cursor {
                self.completion = complete::open(&self.buffer, self.cursor, &self.completion_words);
            }
        }
        outcome
    }

    fn cycle_completion(&mut self, forward: bool) -> Outcome {
        if self.completion.is_none() {
            self.completion = complete::open(&self.buffer, self.cursor, &self.completion_words);
        }
        if let Some(mut menu) = self.completion.take() {
            menu.step(forward);
            let text = menu.shown().to_string();
            self.replace_typed(menu.start, &text);
            self.completion = Some(menu);
        }
        Outcome::Handled
    }

    /// Replace the text between `start` and the cursor.
    fn replace_typed(&mut self, start: Pos, text: &str) {
        self.buffer.delete(start, self.cursor);
        self.cursor = self.buffer.insert(start, text);
        self.changed();
    }

    fn insert_edit(&mut self, press: KeyPress) -> Outcome {
        if press.ctrl {
            match press.key {
                Key::Char('w') => {
                    let start = self.buffer.word_back(self.cursor, false);
                    if start.line == self.cursor.line {
                        self.buffer.delete(start, self.cursor);
                        self.cursor = start;
                        self.changed();
                    }
                }
                Key::Char('u') => {
                    let start = Pos::new(self.cursor.line, 0);
                    self.buffer.delete(start, self.cursor);
                    self.cursor = start;
                    self.changed();
                }
                Key::Char('[' | 'c') => self.leave_insert(),
                _ => return Outcome::Unhandled,
            }
            return Outcome::Handled;
        }
        match press.key {
            Key::Esc => self.leave_insert(),
            Key::Char(c) => self.type_text(&c.to_string()),
            Key::Tab => self.type_text("  "),
            Key::BackTab => return Outcome::Unhandled,
            Key::Enter => {
                let indent = self.indent_of(self.cursor.line);
                self.type_text(&format!("\n{indent}"));
            }
            Key::Backspace => {
                let start = if self.cursor.col > 0 {
                    Pos::new(self.cursor.line, self.cursor.col - 1)
                } else if self.cursor.line > 0 {
                    Pos::new(self.cursor.line - 1, self.buffer.line_len(self.cursor.line - 1))
                } else {
                    return Outcome::Handled;
                };
                self.buffer.delete(start, self.cursor);
                self.cursor = start;
                self.changed();
            }
            Key::Delete => {
                let end = self.char_right_or_newline(self.cursor);
                if end != self.cursor {
                    self.buffer.delete(self.cursor, end);
                    self.changed();
                }
            }
            Key::Left => self.cursor.col = self.cursor.col.saturating_sub(1),
            Key::Right => self.cursor.col = (self.cursor.col + 1).min(self.buffer.line_len(self.cursor.line)),
            Key::Up | Key::Down | Key::PageUp | Key::PageDown => {
                let delta: isize = match press.key {
                    Key::Up => -1,
                    Key::Down => 1,
                    Key::PageUp => -(self.view_lines as isize),
                    _ => self.view_lines as isize,
                };
                let line = (self.cursor.line as isize + delta).clamp(0, self.buffer.last_line() as isize) as usize;
                self.cursor = Pos::new(line, self.cursor.col.min(self.buffer.line_len(line)));
            }
            Key::Home => self.cursor.col = 0,
            Key::End => self.cursor.col = self.buffer.line_len(self.cursor.line),
        }
        Outcome::Handled
    }

    fn leave_insert(&mut self) {
        self.mode = Mode::Normal;
        self.cursor.col = self.cursor.col.saturating_sub(1);
        self.clamp();
    }

    fn search_key(&mut self, press: KeyPress, forward: bool) -> Outcome {
        match press.key {
            Key::Esc => {
                self.search.clear();
                self.mode = Mode::Normal;
            }
            Key::Enter => {
                let needle = std::mem::take(&mut self.search);
                self.mode = Mode::Normal;
                if !needle.is_empty() {
                    self.last_search = Some((needle, forward));
                }
                if let Some((needle, forward)) = self.last_search.clone() {
                    if let Some(p) = self.buffer.search(self.cursor, &needle, forward) {
                        self.jump_to(p);
                    }
                }
            }
            Key::Backspace => {
                if self.search.pop().is_none() {
                    self.mode = Mode::Normal;
                }
            }
            Key::Char(c) if !press.ctrl => self.search.push(c),
            _ => {}
        }
        Outcome::Handled
    }

    fn take_count(&mut self) -> usize {
        let n = self.count.take().unwrap_or(1) * self.operator_count.take().unwrap_or(1);
        n.max(1)
    }

    fn reset_pending(&mut self) {
        self.count = None;
        self.operator = None;
        self.operator_count = None;
        self.pending = Pending::None;
        self.register = None;
    }

    fn normal_key(&mut self, press: KeyPress, clipboard: &mut dyn Clipboard) -> Outcome {
        if press.ctrl {
            return self.ctrl_key(press.key);
        }
        let visual = matches!(self.mode, Mode::Visual | Mode::VisualLine);

        let c = match press.key {
            Key::Char(c) => c,
            Key::Esc => {
                self.escape();
                return Outcome::Handled;
            }
            Key::Left | Key::Backspace => 'h',
            Key::Right => 'l',
            Key::Up => 'k',
            Key::Down => 'j',
            Key::Home => '0',
            Key::End => '$',
            Key::PageUp => return self.ctrl_key(Key::Char('b')),
            Key::PageDown => return self.ctrl_key(Key::Char('f')),
            Key::Enter if self.operator.is_none() && !visual => return Outcome::Unhandled,
            Key::Enter => 'j',
            Key::Delete => 'x',
            Key::Tab | Key::BackTab => return Outcome::Unhandled,
        };

        if self.pending != Pending::None {
            return self.finish_pending(c, clipboard);
        }

        // Counts (a leading 0 is the motion).
        if c.is_ascii_digit() && (c != '0' || self.count.is_some()) {
            let digit = c.to_digit(10).unwrap_or(0) as usize;
            self.count = Some(self.count.unwrap_or(0).saturating_mul(10).saturating_add(digit).min(100_000));
            return Outcome::Handled;
        }

        if let Some(op) = operator_for(c) {
            if visual {
                self.visual_operator(op, clipboard);
                return Outcome::Handled;
            }
            if self.operator == Some(op) {
                // `dd`, `yy`, `cc`, `>>`, `==`: whole lines.
                let n = self.take_count();
                let last = (self.cursor.line + n - 1).min(self.buffer.last_line());
                self.apply_motion(Span::Lines(last), clipboard);
                return Outcome::Handled;
            }
            if self.read_only && op != Operator::Yank {
                return Outcome::Handled;
            }
            self.operator = Some(op);
            self.operator_count = self.count.take();
            return Outcome::Handled;
        }

        // `i`/`a` start a text object after an operator or in visual mode.
        if (self.operator.is_some() || visual) && (c == 'i' || c == 'a') {
            self.pending = Pending::Object { around: c == 'a' };
            return Outcome::Handled;
        }

        if let Some(span) = self.motion(c) {
            self.apply_motion(span, clipboard);
            return Outcome::Handled;
        }

        let outcome = self.command(c, clipboard);
        if self.pending == Pending::None {
            self.count = None;
        }
        outcome
    }

    fn ctrl_key(&mut self, key: Key) -> Outcome {
        let half = (self.view_lines / 2).max(1) as isize;
        let page = self.view_lines.saturating_sub(2).max(1) as isize;
        match key {
            Key::Char('r') => self.redo_change(),
            Key::Char('d') => self.scroll_with_cursor(half),
            Key::Char('u') => self.scroll_with_cursor(-half),
            Key::Char('f') => self.scroll_page(page),
            Key::Char('b') => self.scroll_page(-page),
            Key::Char('e') => self.scroll_view(1),
            Key::Char('y') => self.scroll_view(-1),
            Key::Char('o') => self.jump_back(),
            Key::Char('i') => self.jump_forward(),
            Key::Char('[' | 'c') => self.escape(),
            _ => return Outcome::Unhandled,
        }
        self.reset_pending();
        Outcome::Handled
    }

    fn finish_pending(&mut self, c: char, clipboard: &mut dyn Clipboard) -> Outcome {
        let pending = std::mem::replace(&mut self.pending, Pending::None);
        match pending {
            Pending::None => {}
            Pending::G => match c {
                'g' => {
                    let line = self.count.take().map(|n| n.saturating_sub(1)).unwrap_or(0).min(self.buffer.last_line());
                    self.is_jump = true;
                    self.apply_motion(Span::Lines(line), clipboard);
                }
                'e' => {
                    let mut p = self.cursor;
                    for _ in 0..self.take_count() {
                        p = self.word_end_back(p);
                    }
                    self.apply_motion(Span::Inclusive(p), clipboard);
                }
                'J' => self.join_lines(false),
                'x' => {
                    if let Some(url) = self.buffer.url_at(self.cursor) {
                        self.effects.push(Effect::OpenUrl(url));
                    }
                    self.reset_pending();
                }
                _ => self.reset_pending(),
            },
            Pending::Z => {
                // Like vim with `scrolloff`: `zt`/`zb` keep the margin.
                let line = self.cursor.line;
                let top = match c {
                    'z' => line.saturating_sub(self.view_lines / 2),
                    't' => line.saturating_sub(self.scroll_off),
                    'b' => (line + self.scroll_off + 1).saturating_sub(self.view_lines),
                    _ => self.scroll_top,
                };
                self.scroll_top = top.min(self.max_scroll_top());
                self.scrolled = true;
                self.reset_pending();
            }
            Pending::Find { forward, before } => {
                self.last_find = Some((c, forward, before));
                self.do_find(c, forward, before, clipboard);
            }
            Pending::Replace => self.replace_chars(c),
            Pending::Register => self.register = Some(c),
            Pending::Object { around } => self.text_object(c, around, clipboard),
            Pending::MacroRecord => {
                if c.is_ascii_alphanumeric() {
                    self.recording = Some((c.to_ascii_lowercase(), Vec::new()));
                }
                self.reset_pending();
            }
            Pending::MacroPlay => {
                let name = if c == '@' { self.last_macro } else { Some(c.to_ascii_lowercase()) };
                let n = self.take_count();
                self.reset_pending();
                if let Some(keys) = name.and_then(|r| self.macros.get(&r).cloned()) {
                    self.last_macro = name;
                    for _ in 0..n {
                        self.replay(&keys, clipboard);
                    }
                }
            }
        }
        Outcome::Handled
    }

    /// A mouse click: put the cursor at `pos`, ending a selection.
    pub fn click(&mut self, pos: Pos) {
        if !self.modal {
            self.select_from = None;
            self.group = plain::Group::None;
        }
        self.escape();
        self.cursor = pos;
        self.clamp();
        self.keep_cursor_visible();
    }

    /// Dragging after a click: select from the click to `pos`, like vim with
    /// `mouse=a`.
    pub fn drag_to(&mut self, pos: Pos) {
        if !self.modal {
            if self.select_from.is_none() {
                self.select_from = Some(self.cursor);
            }
            self.group = plain::Group::None;
            self.cursor = pos;
            self.clamp();
            self.keep_cursor_visible();
            return;
        }
        if !matches!(self.mode, Mode::Visual | Mode::VisualLine) {
            if self.mode == Mode::Insert {
                return;
            }
            self.reset_pending();
            self.anchor = self.cursor;
            self.mode = Mode::Visual;
        }
        self.cursor = pos;
        self.clamp();
        self.keep_cursor_visible();
    }

    fn escape(&mut self) {
        self.reset_pending();
        if matches!(self.mode, Mode::Visual | Mode::VisualLine) {
            self.leave_visual();
        }
    }

    fn leave_visual(&mut self) {
        self.last_visual = Some(order(self.anchor, self.cursor));
        self.mode = Mode::Normal;
    }

    /// Motions that need no extra key. `None` if `c` is not a motion.
    fn motion(&mut self, c: char) -> Option<Span> {
        let b = &self.buffer;
        let p = self.cursor;
        let n = self.count.unwrap_or(1).max(1) * self.operator_count.unwrap_or(1).max(1);
        let repeat = |start: Pos, step: &dyn Fn(Pos) -> Pos| (0..n).fold(start, |q, _| step(q));
        let screen_line = |offset: usize| (self.scroll_top + offset).min(b.last_line());

        let span = match c {
            'h' => Span::Exclusive(Pos::new(p.line, p.col.saturating_sub(n))),
            'l' | ' ' => Span::Exclusive(Pos::new(p.line, (p.col + n).min(b.line_len(p.line)))),
            'j' => Span::Lines((p.line + n).min(b.last_line())),
            'k' => Span::Lines(p.line.saturating_sub(n)),
            'w' | 'W' => {
                let big = c == 'W';
                if self.operator == Some(Operator::Change) && !b.char_at(p).is_some_and(char::is_whitespace) {
                    // `cw` acts like `ce`; on a word's last letter it changes just that letter.
                    let first = if b.is_word_end(p, big) { p } else { b.word_end(p, big) };
                    Span::Inclusive((1..n).fold(first, |q, _| b.word_end(q, big)))
                } else {
                    let target = repeat(p, &|q| b.word_forward(q, big));
                    // `dw` on a line's last word stops at the line end.
                    if self.operator.is_some() && target.line > p.line {
                        Span::Exclusive(Pos::new(p.line, b.line_len(p.line)))
                    } else {
                        Span::Exclusive(target)
                    }
                }
            }
            'b' | 'B' => Span::Exclusive(repeat(p, &|q| b.word_back(q, c == 'B'))),
            'e' | 'E' => Span::Inclusive(repeat(p, &|q| b.word_end(q, c == 'E'))),
            '0' => Span::Exclusive(Pos::new(p.line, 0)),
            '^' => Span::Exclusive(Pos::new(p.line, b.first_non_blank(p.line))),
            '$' => {
                let line = (p.line + n - 1).min(b.last_line());
                Span::Inclusive(Pos::new(line, b.line_len(line).saturating_sub(1)))
            }
            'G' => {
                self.is_jump = true;
                Span::Lines(self.count.map(|n| n.saturating_sub(1)).unwrap_or(b.last_line()).min(b.last_line()))
            }
            'H' => {
                self.is_jump = true;
                Span::Lines(screen_line(self.scroll_off.max(n - 1)))
            }
            'M' => {
                self.is_jump = true;
                let visible = (b.last_line() - self.scroll_top.min(b.last_line())).min(self.view_lines.saturating_sub(1));
                Span::Lines(screen_line(visible / 2))
            }
            'L' => {
                self.is_jump = true;
                let bottom = self.view_lines.saturating_sub(1 + self.scroll_off.max(n - 1));
                Span::Lines(screen_line(bottom))
            }
            '}' => {
                self.is_jump = true;
                Span::Exclusive(repeat(p, &|q| Pos::new(b.paragraph_forward(q.line + 1).min(b.last_line()), 0)))
            }
            '{' => {
                self.is_jump = true;
                Span::Exclusive(repeat(p, &|q| Pos::new(b.paragraph_back(q.line.saturating_sub(1)), 0)))
            }
            '%' => {
                self.is_jump = true;
                Span::Inclusive(b.matching_bracket(p)?)
            }
            'n' | 'N' => {
                let (needle, forward) = self.last_search.clone()?;
                self.is_jump = true;
                Span::Exclusive(b.search(p, &needle, forward == (c == 'n'))?)
            }
            '*' | '#' => {
                let (s, e) = b.word_object(p, false);
                let word = b.slice(s, e);
                let found = b.search(p, &word, c == '*')?;
                self.last_search = Some((word, c == '*'));
                self.is_jump = true;
                Span::Exclusive(found)
            }
            ';' | ',' => {
                let (target, forward, before) = self.last_find?;
                let forward = if c == ',' { !forward } else { forward };
                let found = b.find_in_line(p, target, forward, before)?;
                if forward {
                    Span::Inclusive(found)
                } else {
                    Span::Exclusive(found)
                }
            }
            'f' | 't' | 'F' | 'T' => {
                self.pending = Pending::Find { forward: c.is_lowercase(), before: c == 't' || c == 'T' };
                Span::Wait
            }
            'g' => {
                self.pending = Pending::G;
                Span::Wait
            }
            'z' => {
                self.pending = Pending::Z;
                Span::Wait
            }
            _ => return None,
        };
        Some(span)
    }

    fn do_find(&mut self, target: char, forward: bool, before: bool, clipboard: &mut dyn Clipboard) {
        let mut p = self.cursor;
        for _ in 0..self.take_count() {
            match self.buffer.find_in_line(p, target, forward, before) {
                Some(found) => p = found,
                None => {
                    self.reset_pending();
                    return;
                }
            }
        }
        let span = if forward { Span::Inclusive(p) } else { Span::Exclusive(p) };
        self.apply_motion(span, clipboard);
    }

    /// `ge`: end of the previous word.
    fn word_end_back(&self, p: Pos) -> Pos {
        let start = self.buffer.word_back(p, false);
        let prev = self.buffer.word_back(start, false);
        if prev == start {
            return start;
        }
        let end = self.buffer.word_end(prev, false);
        if end >= p {
            start
        } else {
            end
        }
    }

    /// Move, or apply the pending operator over the motion.
    fn apply_motion(&mut self, span: Span, clipboard: &mut dyn Clipboard) {
        if span == Span::Wait {
            return;
        }
        let jump = std::mem::take(&mut self.is_jump);
        let Some(op) = self.operator.take() else {
            let target = match span {
                Span::Exclusive(p) | Span::Inclusive(p) => p,
                Span::Lines(line) => Pos::new(line, self.want_col.min(self.buffer.line_len(line).saturating_sub(1))),
                Span::Wait => return,
            };
            if jump {
                self.jump_to(target);
            } else {
                self.cursor = target;
            }
            if !matches!(span, Span::Lines(_)) {
                self.want_col = self.cursor.col;
            }
            self.count = None;
            self.operator_count = None;
            self.clamp();
            return;
        };
        let from = self.cursor;
        match span {
            Span::Lines(line) => self.line_operator(op, from.line.min(line), from.line.max(line), clipboard),
            Span::Exclusive(to) => {
                let (a, b) = order(from, to);
                self.char_operator(op, a, b, clipboard);
            }
            Span::Inclusive(to) => {
                let (a, b) = order(from, to);
                let end = Pos::new(b.line, (b.col + 1).min(self.buffer.line_len(b.line)));
                self.char_operator(op, a, end, clipboard);
            }
            Span::Wait => {}
        }
        self.reset_pending();
    }

    fn object_range(&self, c: char, around: bool) -> Option<Object> {
        let b = &self.buffer;
        let p = self.cursor;
        let chars = |range: Option<(Pos, Pos)>| range.map(|(s, e)| Object::Chars(s, e));
        match c {
            'w' | 'W' => chars(Some(b.word_object(p, around))),
            '"' | '\'' | '`' => chars(b.quote_object(p, c, around)),
            '(' | ')' | 'b' => chars(b.bracket_object(p, '(', ')', around)),
            '[' | ']' => chars(b.bracket_object(p, '[', ']', around)),
            '{' | '}' | 'B' => chars(b.bracket_object(p, '{', '}', around)),
            '<' | '>' => chars(b.bracket_object(p, '<', '>', around)),
            't' => chars(b.tag_object(p, around)),
            'p' => {
                let (first, last) = b.paragraph_object(p.line, around);
                Some(Object::Lines(first, last))
            }
            _ => None,
        }
    }

    fn text_object(&mut self, c: char, around: bool, clipboard: &mut dyn Clipboard) {
        let Some(object) = self.object_range(c, around) else {
            self.reset_pending();
            return;
        };
        if matches!(self.mode, Mode::Visual | Mode::VisualLine) {
            match object {
                Object::Chars(start, end) => {
                    self.mode = Mode::Visual;
                    self.anchor = start;
                    self.cursor = self.before(end);
                }
                Object::Lines(first, last) => {
                    self.mode = Mode::VisualLine;
                    self.anchor = Pos::new(first, 0);
                    self.cursor = Pos::new(last, 0);
                }
            }
            return;
        }
        if let Some(op) = self.operator.take() {
            match object {
                Object::Chars(start, end) => self.char_operator(op, start, end, clipboard),
                Object::Lines(first, last) => self.line_operator(op, first, last, clipboard),
            }
        }
        self.reset_pending();
    }

    /// The position just before `p` (end of the previous line at column 0).
    fn before(&self, p: Pos) -> Pos {
        if p.col > 0 {
            Pos::new(p.line, p.col - 1)
        } else if p.line > 0 {
            Pos::new(p.line - 1, self.buffer.line_len(p.line - 1).saturating_sub(1))
        } else {
            p
        }
    }

    fn visual_operator(&mut self, op: Operator, clipboard: &mut dyn Clipboard) {
        let linewise = self.mode == Mode::VisualLine;
        let (a, b) = order(self.anchor, self.cursor);
        self.leave_visual();
        if linewise {
            self.line_operator(op, a.line, b.line, clipboard);
        } else {
            let end = Pos::new(b.line, (b.col + 1).min(self.buffer.line_len(b.line)));
            self.char_operator(op, a, end, clipboard);
        }
        self.reset_pending();
    }

    fn char_operator(&mut self, op: Operator, start: Pos, end: Pos, clipboard: &mut dyn Clipboard) {
        match op {
            Operator::Yank => {
                let text = self.buffer.slice(start, end);
                self.store(text, false, true, clipboard);
                self.yanked = Some((start, end));
                self.cursor = start;
            }
            Operator::Delete | Operator::Change => {
                if self.read_only {
                    return;
                }
                self.save_undo();
                let text = self.buffer.delete(start, end);
                self.store(text, false, false, clipboard);
                self.cursor = start;
                self.changed();
                if op == Operator::Change {
                    self.mode = Mode::Insert;
                } else {
                    self.clamp();
                }
            }
            Operator::Indent | Operator::Outdent | Operator::Format => {
                self.line_operator(op, start.line, end.line, clipboard);
            }
        }
    }

    fn line_operator(&mut self, op: Operator, first: usize, last: usize, clipboard: &mut dyn Clipboard) {
        let last = last.min(self.buffer.last_line());
        match op {
            Operator::Yank => {
                let text = self.buffer.lines_text(first, last);
                self.store(text, true, true, clipboard);
                self.yanked = Some((Pos::new(first, 0), Pos::new(last, self.buffer.line_len(last))));
                self.cursor = Pos::new(first, self.cursor.col);
                self.clamp();
            }
            _ if self.read_only => {}
            Operator::Delete => {
                self.save_undo();
                let text = self.buffer.delete_lines(first, last);
                self.store(text, true, false, clipboard);
                let line = first.min(self.buffer.last_line());
                self.cursor = Pos::new(line, self.buffer.first_non_blank(line));
                self.changed();
                self.clamp();
            }
            Operator::Change => {
                self.save_undo();
                let indent = self.indent_of(first);
                let text = self.buffer.lines_text(first, last);
                self.store(text, true, false, clipboard);
                if last > first {
                    self.buffer.delete_lines(first + 1, last);
                }
                self.buffer.replace_line(first, indent.clone());
                self.cursor = Pos::new(first, indent.chars().count());
                self.mode = Mode::Insert;
                self.changed();
            }
            Operator::Indent | Operator::Outdent => self.shift_lines(first, last, op == Operator::Indent),
            Operator::Format => self.format_lines(first, last),
        }
    }

    fn shift_lines(&mut self, first: usize, last: usize, indent: bool) {
        self.save_undo();
        for n in first..=last {
            let line = self.buffer.line(n).to_string();
            let shifted = if indent {
                if line.is_empty() {
                    line
                } else {
                    format!("  {line}")
                }
            } else {
                let strip = line.chars().take(2).take_while(|c| *c == ' ').count();
                line[strip..].to_string()
            };
            self.buffer.replace_line(n, shifted);
        }
        self.cursor = Pos::new(first, self.buffer.first_non_blank(first));
        self.changed();
    }

    /// `=`: run the formatter over whole lines. Unformattable text is left alone.
    fn format_lines(&mut self, first: usize, last: usize) {
        let Some(format) = &self.formatter else { return };
        let original = self.buffer.lines_text(first, last);
        let original = original.strip_suffix('\n').unwrap_or(&original);
        let Some(formatted) = format(original) else { return };
        if formatted == original {
            return;
        }
        self.save_undo();
        self.buffer.replace_lines(first, last, formatted.strip_suffix('\n').unwrap_or(&formatted));
        self.cursor = Pos::new(first, self.buffer.first_non_blank(first));
        self.changed();
    }

    /// Commands that are not motions or operators.
    fn command(&mut self, c: char, clipboard: &mut dyn Clipboard) -> Outcome {
        let visual = matches!(self.mode, Mode::Visual | Mode::VisualLine);
        let editing = !self.read_only;
        match c {
            'v' => self.toggle_visual(Mode::Visual),
            'V' => self.toggle_visual(Mode::VisualLine),
            'o' if visual => std::mem::swap(&mut self.anchor, &mut self.cursor),
            'x' if visual => self.visual_operator(Operator::Delete, clipboard),
            's' if visual => self.visual_operator(Operator::Change, clipboard),
            'p' | 'P' if visual && editing => self.replace_selection(clipboard),
            '/' => self.start_search(true),
            '?' => self.start_search(false),
            '"' => self.pending = Pending::Register,
            'q' => match self.recording.take() {
                Some((name, mut keys)) => {
                    keys.pop(); // the `q` that stopped recording
                    self.macros.insert(name, keys);
                }
                None => self.pending = Pending::MacroRecord,
            },
            '@' => self.pending = Pending::MacroPlay,
            '.' if editing => {
                let keys = self.last_change.clone();
                for _ in 0..self.take_count() {
                    self.replay(&keys, clipboard);
                }
            }
            'u' if editing => self.undo_change(),
            'i' if editing => self.enter_insert(self.cursor),
            'a' if editing => {
                self.enter_insert(Pos::new(self.cursor.line, (self.cursor.col + 1).min(self.buffer.line_len(self.cursor.line))))
            }
            'I' if editing => self.enter_insert(Pos::new(self.cursor.line, self.buffer.first_non_blank(self.cursor.line))),
            'A' if editing => self.enter_insert(Pos::new(self.cursor.line, self.buffer.line_len(self.cursor.line))),
            'o' | 'O' if editing => self.open_line(c == 'o'),
            'x' | 'X' | 's' | 'D' | 'C' if editing => {
                let n = self.count.take().unwrap_or(1);
                let line = self.cursor.line;
                let len = self.buffer.line_len(line);
                let (start, end, op) = match c {
                    'x' => (self.cursor, Pos::new(line, (self.cursor.col + n).min(len)), Operator::Delete),
                    'X' => (Pos::new(line, self.cursor.col.saturating_sub(n)), self.cursor, Operator::Delete),
                    's' => (self.cursor, Pos::new(line, (self.cursor.col + n).min(len)), Operator::Change),
                    'D' => (self.cursor, Pos::new(line, len), Operator::Delete),
                    _ => (self.cursor, Pos::new(line, len), Operator::Change),
                };
                self.char_operator(op, start, end, clipboard);
            }
            'S' if editing => self.line_operator(Operator::Change, self.cursor.line, self.cursor.line, clipboard),
            'Y' => self.line_operator(Operator::Yank, self.cursor.line, self.cursor.line, clipboard),
            'p' | 'P' if editing => {
                // `3p` is one paste of three copies: one undo step, like vim.
                let mut paste = self.read_register(clipboard);
                let times = self.count.take().unwrap_or(1).min(10_000);
                paste.text = paste.text.repeat(times);
                self.put(paste, c == 'P');
            }
            'J' if editing => self.join_lines(true),
            'r' if editing => self.pending = Pending::Replace,
            '~' if editing => self.toggle_case(),
            // Editing keys do nothing in read-only buffers.
            _ if !editing && "iaIAoOxXsSDCpPJr~u.".contains(c) => {}
            _ => {
                self.reset_pending();
                return Outcome::Unhandled;
            }
        }
        Outcome::Handled
    }

    /// Visual `p`: replace the selection with the register, pasting where
    /// the selection started.
    fn replace_selection(&mut self, clipboard: &mut dyn Clipboard) {
        let paste = self.read_register(clipboard);
        let lines_selected = self.mode == Mode::VisualLine;
        let (start, _) = order(self.anchor, self.cursor);
        // Deleting the selection must not overwrite what we are about to paste.
        self.register = Some('_');
        self.visual_operator(Operator::Delete, clipboard);

        if paste.linewise || lines_selected {
            self.put(paste, true);
            return;
        }
        let end = self.buffer.insert(start, &paste.text);
        self.cursor = self.before(end);
        self.changed();
        self.clamp();
    }

    fn toggle_visual(&mut self, mode: Mode) {
        if self.mode == mode {
            self.leave_visual();
        } else {
            if self.mode == Mode::Normal {
                self.anchor = self.cursor;
            }
            self.mode = mode;
        }
    }

    fn start_search(&mut self, forward: bool) {
        self.search.clear();
        self.mode = Mode::Search { forward };
    }

    fn enter_insert(&mut self, at: Pos) {
        self.save_undo();
        self.cursor = at;
        self.mode = Mode::Insert;
    }

    fn open_line(&mut self, below: bool) {
        self.save_undo();
        let indent = self.indent_of(self.cursor.line);
        let line = if below { self.cursor.line + 1 } else { self.cursor.line };
        self.buffer.insert_lines(line, &indent);
        self.cursor = Pos::new(line, indent.chars().count());
        self.mode = Mode::Insert;
        self.changed();
    }

    fn indent_of(&self, line: usize) -> String {
        self.buffer.line(line).chars().take_while(|c| c.is_whitespace()).collect()
    }

    fn put(&mut self, reg: Register, before: bool) {
        if reg.text.is_empty() {
            return;
        }
        self.save_undo();
        if reg.linewise {
            let line = if before { self.cursor.line } else { self.cursor.line + 1 };
            self.buffer.insert_lines(line, &reg.text);
            self.cursor = Pos::new(line, self.buffer.first_non_blank(line));
        } else {
            let at = if before || self.buffer.line_len(self.cursor.line) == 0 {
                self.cursor
            } else {
                Pos::new(self.cursor.line, self.cursor.col + 1)
            };
            let end = self.buffer.insert(at, &reg.text);
            self.cursor = self.before(end);
        }
        self.changed();
        self.clamp();
    }

    fn join_lines(&mut self, with_space: bool) {
        let n = self.take_count().max(2) - 1;
        self.save_undo();
        for _ in 0..n {
            let line = self.cursor.line;
            if line >= self.buffer.last_line() {
                break;
            }
            let next = self.buffer.line(line + 1).trim_start().to_string();
            let mut current = self.buffer.line(line).trim_end().to_string();
            let col = current.chars().count();
            if with_space && !current.is_empty() && !next.is_empty() && !next.starts_with(')') {
                current.push(' ');
            }
            current.push_str(&next);
            self.buffer.replace_line(line, current);
            self.buffer.delete_lines(line + 1, line + 1);
            self.cursor = Pos::new(line, col);
        }
        self.changed();
    }

    fn replace_chars(&mut self, c: char) {
        if self.read_only {
            return;
        }
        let n = self.take_count();
        let end = self.cursor.col + n;
        if end > self.buffer.line_len(self.cursor.line) {
            return;
        }
        self.save_undo();
        let start = self.cursor;
        self.buffer.delete(start, Pos::new(start.line, end));
        self.buffer.insert(start, &c.to_string().repeat(n));
        self.cursor = Pos::new(start.line, end - 1);
        self.changed();
    }

    fn toggle_case(&mut self) {
        let n = self.take_count();
        let line = self.cursor.line;
        let end = (self.cursor.col + n).min(self.buffer.line_len(line));
        if end == self.cursor.col {
            return;
        }
        self.save_undo();
        let start = self.cursor;
        let text = self.buffer.delete(start, Pos::new(line, end));
        let flipped: String = text
            .chars()
            .flat_map(|c| if c.is_uppercase() { c.to_lowercase().collect::<Vec<_>>() } else { c.to_uppercase().collect() })
            .collect();
        self.buffer.insert(start, &flipped);
        self.cursor = Pos::new(line, end);
        self.changed();
        self.clamp();
    }

    fn char_right_or_newline(&self, p: Pos) -> Pos {
        if p.col < self.buffer.line_len(p.line) {
            Pos::new(p.line, p.col + 1)
        } else if p.line < self.buffer.last_line() {
            Pos::new(p.line + 1, 0)
        } else {
            p
        }
    }

    // ================================================================ scrolling

    /// `Ctrl-d` / `Ctrl-u`: move view and cursor together.
    fn scroll_with_cursor(&mut self, delta: isize) {
        let last = self.buffer.last_line() as isize;
        self.scroll_top = (self.scroll_top as isize + delta).clamp(0, last) as usize;
        let line = (self.cursor.line as isize + delta).clamp(0, last) as usize;
        self.cursor = Pos::new(line, self.cursor.col);
        self.clamp();
        self.scrolled = true;
    }

    /// `Ctrl-f` / `Ctrl-b`: a page, cursor follows.
    fn scroll_page(&mut self, delta: isize) {
        let max = self.max_scroll_top() as isize;
        self.scroll_top = (self.scroll_top as isize + delta).clamp(0, max) as usize;
        self.scrolled = true;
    }

    /// `Ctrl-e` / `Ctrl-y`: move only the view.
    fn scroll_view(&mut self, delta: isize) {
        self.scroll_by(delta);
        self.scrolled = true;
    }

    /// After a scroll, pull the cursor back inside the view.
    fn cursor_into_view(&mut self) {
        let top = self.scroll_top + if self.scroll_top == 0 { 0 } else { self.scroll_off };
        let bottom = (self.scroll_top + self.view_lines.saturating_sub(1 + self.scroll_off)).min(self.buffer.last_line());
        if self.cursor.line < top {
            self.cursor.line = top.min(self.buffer.last_line());
        } else if self.cursor.line > bottom && bottom >= top {
            self.cursor.line = bottom;
        }
        self.clamp();
    }

    /// After a move, scroll so the cursor stays `scroll_off` lines from the
    /// edges, never scrolling past the end of the text.
    fn keep_cursor_visible(&mut self) {
        let line = self.cursor.line;
        let off = self.scroll_off;
        if line < self.scroll_top + off {
            self.scroll_top = line.saturating_sub(off);
        } else if line + off >= self.scroll_top + self.view_lines {
            self.scroll_top = (line + off + 1).saturating_sub(self.view_lines);
        }
        self.scroll_top = self.scroll_top.min(self.max_scroll_top());

        // Horizontally, keep a few columns of context (like `sidescrolloff`).
        let col = self.cursor.col;
        let side = SIDE_SCROLL_OFF.min(self.view_cols.saturating_sub(1) / 2);
        if col < self.scroll_left + side {
            self.scroll_left = col.saturating_sub(side);
        } else if col + side >= self.scroll_left + self.view_cols {
            self.scroll_left = (col + side + 1).saturating_sub(self.view_cols);
        }
    }

    /// The last line can sit at the bottom of the view, not above it.
    fn max_scroll_top(&self) -> usize {
        self.buffer.line_count().saturating_sub(self.view_lines)
    }

    // ================================================================ jumps

    fn jump_to(&mut self, target: Pos) {
        self.jumps.truncate(self.jump_index);
        self.jumps.retain(|p| p.line != self.cursor.line);
        self.jumps.push(self.cursor);
        if self.jumps.len() > JUMP_LIMIT {
            self.jumps.remove(0);
        }
        self.jump_index = self.jumps.len();
        self.cursor = target;
    }

    fn jump_back(&mut self) {
        if self.jump_index == self.jumps.len() {
            // Remember where we are so Ctrl-i can come back.
            self.jumps.push(self.cursor);
        }
        if self.jump_index > 0 {
            self.jump_index -= 1;
            self.cursor = self.jumps[self.jump_index];
            self.clamp();
        }
    }

    fn jump_forward(&mut self) {
        if self.jump_index + 1 < self.jumps.len() {
            self.jump_index += 1;
            self.cursor = self.jumps[self.jump_index];
            self.clamp();
        }
    }

    // ================================================================ ex

    /// Run an ex command typed after `:`. Handles line numbers and `s`;
    /// anything else is `Err` so the UI can handle it (`:w`, `:send`, ...).
    ///
    /// `:s/pat/rep/[gi]` uses Rust regex syntax; `&` and `\1` work in the
    /// replacement. Ranges: none (current line), `%`, `'<,'>`, `N,M`.
    pub fn ex(&mut self, command: &str) -> Result<String, String> {
        let command = command.trim().trim_start_matches(':');
        if let Ok(line) = command.parse::<usize>() {
            let line = line.saturating_sub(1).min(self.buffer.last_line());
            self.jump_to(Pos::new(line, self.buffer.first_non_blank(line)));
            self.keep_cursor_visible();
            return Ok(String::new());
        }
        let (range, rest) = self.parse_range(command);
        let Some(sub) = rest.strip_prefix("s").filter(|s| s.chars().next().is_some_and(|c| !c.is_alphanumeric())) else {
            return Err(format!("not an editor command: {command}"));
        };
        if self.read_only {
            return Err("this text is read-only".into());
        }
        let (first, last) = range.unwrap_or((self.cursor.line, self.cursor.line));
        self.substitute(first, last, sub).map(|n| format!("{n} substitution{}", if n == 1 { "" } else { "s" }))
    }

    fn parse_range<'a>(&self, command: &'a str) -> (Option<(usize, usize)>, &'a str) {
        if let Some(rest) = command.strip_prefix('%') {
            return (Some((0, self.buffer.last_line())), rest);
        }
        if let Some(rest) = command.strip_prefix("'<,'>") {
            let range = self.last_visual.map(|(a, b)| (a.line, b.line));
            return (range, rest);
        }
        let digits_end = command.find(|c: char| !c.is_ascii_digit() && c != ',').unwrap_or(0);
        if let Some((a, b)) = command[..digits_end].split_once(',') {
            if let (Ok(a), Ok(b)) = (a.parse::<usize>(), b.parse::<usize>()) {
                let last = self.buffer.last_line();
                return (Some((a.saturating_sub(1).min(last), b.saturating_sub(1).min(last))), &command[digits_end..]);
            }
        }
        (None, command)
    }

    fn substitute(&mut self, first: usize, last: usize, spec: &str) -> Result<usize, String> {
        let mut chars = spec.chars();
        let delim = chars.next().ok_or("empty substitute")?;
        let parts = split_unescaped(chars.as_str(), delim);
        let pattern = parts.first().filter(|p| !p.is_empty()).ok_or("missing pattern")?;
        let replacement = parts.get(1).cloned().unwrap_or_default();
        let flags = parts.get(2).cloned().unwrap_or_default();

        let ignore_case = flags.contains('i') || (!flags.contains('I') && !pattern.chars().any(char::is_uppercase));
        let regex = regex::RegexBuilder::new(pattern)
            .case_insensitive(ignore_case)
            .size_limit(1 << 20)
            .build()
            .map_err(|e| format!("bad pattern: {e}"))?;
        let replacement = vim_replacement(&replacement);
        let global = flags.contains('g');

        let mut count = 0;
        let mut new_lines = Vec::new();
        for n in first..=last.min(self.buffer.last_line()) {
            let line = self.buffer.line(n);
            let hits = if global { regex.find_iter(line).count() } else { usize::from(regex.is_match(line)) };
            count += hits;
            let replaced = if global { regex.replace_all(line, replacement.as_str()) } else { regex.replace(line, replacement.as_str()) };
            new_lines.push(replaced.into_owned());
        }
        if count == 0 {
            return Err(format!("pattern not found: {pattern}"));
        }
        self.save_undo();
        // A replacement may contain newlines, which become new lines.
        let last = first + new_lines.len() - 1;
        self.buffer.replace_lines(first, last, &new_lines.join("\n"));
        self.changed();
        self.clamp();
        Ok(count)
    }

    // ================================================================ registers

    /// Store yanked/deleted text. The unnamed register mirrors the system
    /// clipboard; `"_` discards; `"a`-`"z` are kept in memory.
    fn store(&mut self, text: String, linewise: bool, yank: bool, clipboard: &mut dyn Clipboard) {
        let reg = Register { text, linewise };
        match self.register.take() {
            Some('_') => {}
            Some(name) if name.is_ascii_alphabetic() => {
                self.registers.insert(name.to_ascii_lowercase(), reg);
            }
            _ => {
                clipboard.write(&reg.text);
                if yank {
                    self.registers.insert('0', reg.clone());
                }
                self.registers.insert('"', reg);
            }
        }
    }

    fn read_register(&mut self, clipboard: &mut dyn Clipboard) -> Register {
        match self.register.take() {
            Some(name) if name.is_ascii_alphanumeric() => self.registers.get(&name.to_ascii_lowercase()).cloned().unwrap_or_default(),
            _ => {
                // Text copied in another app wins over our own register.
                let ours = self.registers.get(&'"').cloned().unwrap_or_default();
                match clipboard.read() {
                    Some(text) if text != ours.text => Register { linewise: text.ends_with('\n'), text },
                    _ => ours,
                }
            }
        }
    }

    // ================================================================ undo

    /// Called as a change begins: close the previous step.
    fn save_undo(&mut self) {
        if self.read_only {
            return;
        }
        self.close_step();
        self.step_cursor = self.cursor;
        self.redo.clear();
    }

    /// Turn the buffer's edits since the last step into one undo step.
    /// Returns whether there were any (a change that changed nothing leaves
    /// no step).
    fn close_step(&mut self) -> bool {
        let edits = self.buffer.take_journal();
        if edits.is_empty() {
            return false;
        }
        self.undo.push_back(Step { edits, cursor: self.step_cursor });
        if self.undo.len() > UNDO_LIMIT {
            self.undo.pop_front();
        }
        true
    }

    fn undo_change(&mut self) {
        self.close_step();
        let Some(step) = self.undo.pop_back() else { return };
        let back = self.revert(step);
        self.redo.push(back);
    }

    fn redo_change(&mut self) {
        // Edits since the last undo make the redo history stale.
        if self.close_step() {
            self.redo.clear();
        }
        let Some(step) = self.redo.pop() else { return };
        let back = self.revert(step);
        self.undo.push_back(back);
    }

    /// Reverse a step; returns the step that reverses it again.
    fn revert(&mut self, step: Step) -> Step {
        let edits = self.buffer.revert(step.edits);
        let back = Step { edits, cursor: self.cursor };
        self.cursor = step.cursor;
        self.step_cursor = step.cursor;
        self.changed();
        self.clamp();
        back
    }

    fn changed(&mut self) {
        self.version = self.version.wrapping_add(1);
    }

    /// Keep the cursor on a character (in insert mode, up to the line end).
    fn clamp(&mut self) {
        let line = self.cursor.line.min(self.buffer.last_line());
        let len = self.buffer.line_len(line);
        let max = if self.mode == Mode::Insert { len } else { len.saturating_sub(1) };
        self.cursor = Pos::new(line, self.cursor.col.min(max));
    }
}

fn operator_for(c: char) -> Option<Operator> {
    match c {
        'd' => Some(Operator::Delete),
        'c' => Some(Operator::Change),
        'y' => Some(Operator::Yank),
        '>' => Some(Operator::Indent),
        '<' => Some(Operator::Outdent),
        '=' => Some(Operator::Format),
        _ => None,
    }
}

fn order(a: Pos, b: Pos) -> (Pos, Pos) {
    if a <= b {
        (a, b)
    } else {
        (b, a)
    }
}

/// Split on `delim`, honouring `\delim` escapes.
fn split_unescaped(text: &str, delim: char) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&delim) {
            parts.last_mut().unwrap().push(delim);
            chars.next();
        } else if c == delim {
            parts.push(String::new());
        } else {
            parts.last_mut().unwrap().push(c);
        }
    }
    parts
}

/// Vim replacement (`&`, `\0`-`\9`, `\&`, `\n`) to regex crate syntax.
fn vim_replacement(rep: &str) -> String {
    let mut out = String::new();
    let mut chars = rep.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '&' => out.push_str("${0}"),
            '$' => out.push_str("$$"),
            '\\' => match chars.next() {
                Some(d @ '0'..='9') => out.push_str(&format!("${{{d}}}")),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('&') => out.push('&'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            },
            _ => out.push(c),
        }
    }
    out
}
