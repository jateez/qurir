//! Keys: who gets each key press (picker, command line, settings, leader,
//! the focused editor), and moving between panes and tabs.

use super::*;

impl Qurir {
    pub(super) fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = to_key_press(&event.keystroke) else { return };
        cx.stop_propagation();
        self.wake_cursor(cx);

        if self.picker.is_some() {
            self.picker_key(key, cx);
        } else if self.command.is_some() {
            self.command_key(key, window, cx);
        } else if self.settings_row.is_some() {
            self.settings_key(key, window, cx);
        } else if let Some(keys) = self.leader.take() {
            self.leader_key(keys, key, cx);
        } else {
            self.normal_key(key, window, cx);
        }
        cx.notify();
    }

    pub(super) fn normal_key(&mut self, key: KeyPress, window: &mut Window, cx: &mut Context<Self>) {
        // Shortcuts that work in every mode.
        if key.ctrl {
            match key.key {
                Key::Enter => return self.send(cx),
                Key::Char('s') => return self.run_command("w", window, cx),
                Key::Char('h') => return self.move_left(),
                Key::Char('l') => return self.move_right(),
                Key::Char('j') => return self.move_down(),
                Key::Char('k') => return self.move_up(),
                _ => {}
            }
        }

        if self.pane == Pane::Sidebar {
            return self.sidebar_key(key, window, cx);
        }

        let pane = self.pane;
        let tab_request = self.request_tab;
        let tab_response = self.response_tab;
        let sending = self.sending.is_some();
        let chain_running = self.chain.is_some();
        let Some(text_pane) = self.text_pane_mut(pane, tab_request, tab_response) else { return };
        let editor = &mut text_pane.editor;
        let idle = editor.mode() == Mode::Normal && editor.pending_keys().is_empty();

        if idle && key == KeyPress::char(' ') {
            self.leader = Some(String::new());
            return;
        }
        if idle && key.key == Key::Esc && sending {
            return self.cancel_send();
        }
        if idle && key.key == Key::Esc && chain_running {
            return self.cancel_chain();
        }
        // The URL bar is one line: Enter sends instead of breaking it.
        if pane == Pane::Url && key == KeyPress::key(Key::Enter) {
            if editor.mode() != Mode::Normal {
                editor.handle(KeyPress::key(Key::Esc), &mut SystemClipboard(cx));
            }
            return self.send(cx);
        }

        let outcome = editor.handle(key, &mut SystemClipboard(cx));
        let yanked = editor.take_yank_highlight();
        let effects = editor.take_effects();

        if let Some((start, end)) = yanked {
            self.flash_yank(pane, start, end, cx);
        }
        for effect in effects {
            match effect {
                Effect::OpenUrl(url) => self.open_url(&url, cx),
            }
        }
        if outcome == Outcome::Unhandled {
            self.app_key(key, window, cx);
        }
    }

    /// Keys the editor passed on.
    pub(super) fn app_key(&mut self, key: KeyPress, _window: &mut Window, cx: &mut Context<Self>) {
        match (key.key, key.ctrl) {
            (Key::Char(':'), false) => self.open_command_line(""),
            (Key::Enter, _) => self.send(cx),
            (Key::Tab, false) => self.next_tab(),
            (Key::BackTab, _) => self.prev_tab(),
            _ => {}
        }
    }

    pub(super) fn sidebar_key(&mut self, key: KeyPress, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.workspace.requests.len();
        match key.key {
            Key::Char('j') | Key::Down => self.sidebar_index = (self.sidebar_index + 1).min(count.saturating_sub(1)),
            Key::Char('k') | Key::Up => self.sidebar_index = self.sidebar_index.saturating_sub(1),
            Key::Char('g') => self.sidebar_index = 0,
            Key::Char('G') => self.sidebar_index = count.saturating_sub(1),
            Key::Enter | Key::Char('l') | Key::Char('o') => {
                let id = self.workspace.requests.get(self.sidebar_index).map(|r| r.id.clone());
                if id.is_some() {
                    self.open_request(id);
                    self.pane = Pane::Url;
                }
            }
            Key::Char('/') => self.open_picker(PickerKind::Request),
            Key::Char(':') => self.open_command_line(""),
            Key::Char(' ') => self.leader = Some(String::new()),
            Key::Tab => self.pane = Pane::Url,
            Key::Esc => {}
            _ => {
                let _ = (window, cx);
            }
        }
    }

    pub(super) fn leader_key(&mut self, mut keys: String, key: KeyPress, cx: &mut Context<Self>) {
        let Key::Char(c) = key.key else { return };
        if key.ctrl {
            return;
        }
        keys.push(c);
        let Some(&(action, _)) = LEADER.iter().find(|(k, _)| *k == keys) else {
            if LEADER.iter().any(|(k, _)| k.starts_with(&keys)) {
                self.leader = Some(keys);
            }
            return;
        };
        match action {
            "ff" => self.open_picker(PickerKind::Request),
            "fa" => self.open_picker(PickerKind::AnyRequest),
            "fw" => self.open_picker(PickerKind::Workspace),
            "fe" => self.open_picker(PickerKind::Environment),
            "fv" => self.open_picker(PickerKind::Variable),
            "fh" => self.open_picker(PickerKind::History),
            "fs" => self.open_picker(PickerKind::Sample),
            "fc" => self.open_picker(PickerKind::Chain),
            "," => self.settings_row = Some(0),
            "ft" => self.open_picker(PickerKind::Theme),
            "e" => {
                self.sidebar_open = !self.sidebar_open;
                if !self.sidebar_open && self.pane == Pane::Sidebar {
                    self.pane = Pane::Url;
                }
            }
            "x" => self.send(cx),
            "w" => match self.save(None) {
                Ok(msg) => self.info(msg),
                Err(e) => self.error(format!("{e:#}")),
            },
            "yc" => self.copy_curl(cx),
            "yr" => {
                cx.write_to_clipboard(ClipboardItem::new_string(self.response.text()));
                self.info("Copied the response");
            }
            _ => {}
        }
    }

    /// Open the `:` line, optionally with text already in it.
    pub(super) fn open_command_line(&mut self, text: impl Into<String>) {
        self.command = Some(CommandLine::new(text));
        self.command_history_index = None;
    }

    pub(super) fn command_key(&mut self, key: KeyPress, window: &mut Window, cx: &mut Context<Self>) {
        let Some(command) = self.command.as_mut() else { return };
        match command.handle(key) {
            Action::None => {}
            Action::Close => self.command = None,
            Action::Run => {
                let line = self.command.take().map(|c| c.text().trim().to_string()).unwrap_or_default();
                if !line.is_empty() {
                    self.command_history.retain(|c| c != &line);
                    self.command_history.push(line.clone());
                    if self.command_history.len() > COMMAND_HISTORY {
                        self.command_history.remove(0);
                    }
                }
                self.run_command(&line, window, cx);
            }
            Action::Complete(forward) => {
                // Taken out while completing: finding candidates reads `self`.
                let Some(mut command) = self.command.take() else { return };
                command.complete(forward, |target| self.complete_command(target, cx));
                self.command = Some(command);
            }
            Action::Recall(older) => self.recall_command(older),
        }
    }

    pub(super) fn recall_command(&mut self, older: bool) {
        let len = self.command_history.len();
        if len == 0 {
            return;
        }
        let index = match (self.command_history_index, older) {
            (None, true) => Some(len - 1),
            (Some(i), true) => Some(i.saturating_sub(1)),
            (Some(i), false) if i + 1 < len => Some(i + 1),
            _ => None,
        };
        self.command_history_index = index;
        if let Some(command) = &mut self.command {
            command.set_text(index.map(|i| self.command_history[i].clone()).unwrap_or_default());
        }
    }

    pub(super) fn picker_key(&mut self, key: KeyPress, cx: &mut Context<Self>) {
        let Some(picker) = self.picker.as_mut() else { return };
        match (key.key, key.ctrl) {
            (Key::Esc, _) | (Key::Char('c' | '['), true) => {
                let previewing = picker.kind == PickerKind::Theme;
                self.picker = None;
                if previewing {
                    // Back to the saved theme.
                    self.apply_theme(cx.window_appearance());
                }
                return;
            }
            (Key::Enter, _) => {
                let chosen = picker.chosen().cloned();
                let kind = picker.kind;
                self.picker = None;
                if let Some(item) = chosen {
                    self.pick(kind, item, cx);
                }
                return;
            }
            (Key::Down, _) | (Key::Char('n' | 'j'), true) | (Key::Tab, false) => picker.step(true),
            (Key::Up, _) | (Key::Char('p' | 'k'), true) | (Key::BackTab, _) => picker.step(false),
            (Key::Backspace, _) => picker.pop(),
            (Key::Char('u'), true) => picker.clear(),
            (Key::Char(c), false) => picker.push(c),
            _ => {}
        }
        self.preview_theme();
    }

    /// While the theme picker is open, show the highlighted theme, like Zed.
    /// Nothing is saved until Enter.
    pub(super) fn preview_theme(&mut self) {
        let Some(picker) = self.picker.as_ref().filter(|p| p.kind == PickerKind::Theme) else { return };
        let Some(name) = picker.chosen().map(|item| item.value.clone()) else { return };
        if let Some(palette) = self.palettes.iter().find(|p| p.name == name) {
            self.theme = Theme::from_palette(palette);
        }
    }

    pub(super) fn text_pane_mut(&mut self, pane: Pane, request: RequestTab, response: ResponseTab) -> Option<&mut TextPane> {
        Some(match (pane, request, response) {
            (Pane::Url, ..) => &mut self.url,
            (Pane::Request, RequestTab::Body, _) => &mut self.body,
            (Pane::Request, RequestTab::Headers, _) => &mut self.headers,
            (Pane::Request, RequestTab::Params, _) => &mut self.params,
            (Pane::Response, _, ResponseTab::Body) => &mut self.response,
            (Pane::Response, _, ResponseTab::Headers) => &mut self.response_headers,
            (Pane::Sidebar, ..) => return None,
        })
    }

    pub(super) fn move_pane(&mut self, pane: Pane) {
        if pane == Pane::Sidebar && !self.sidebar_open {
            return;
        }
        if pane != self.pane {
            self.leave_insert();
        }
        self.pane = pane;
    }

    /// A click in a text pane: place the cursor; a double click selects the
    /// word (`viw`), a triple click the line (`V`).
    pub(super) fn click_text(&mut self, pane: Pane, at: gpui::Point<gpui::Pixels>, clicks: usize, cx: &mut Context<Self>) {
        let (rt, st) = (self.request_tab, self.response_tab);
        let Some(p) = self.text_pane_mut(pane, rt, st) else { return };
        let Some(pos) = p.position_at(at) else { return };
        p.editor.click(pos);
        let keys = match clicks {
            2 => "viw",
            3 => "V",
            _ => "",
        };
        if !keys.is_empty() && p.editor.mode() == Mode::Insert {
            p.editor.handle(KeyPress::key(Key::Esc), &mut SystemClipboard(cx));
            p.editor.click(pos);
        }
        for c in keys.chars() {
            p.editor.handle(KeyPress::char(c), &mut SystemClipboard(cx));
        }
    }

    /// Clicking a tab under the request or the response.
    pub(super) fn pick_tab(&mut self, pane: Pane, index: usize) {
        self.move_pane(pane);
        self.leave_insert();
        match pane {
            Pane::Request => self.request_tab = [RequestTab::Body, RequestTab::Headers, RequestTab::Params][index.min(2)],
            Pane::Response => self.response_tab = [ResponseTab::Body, ResponseTab::Headers][index.min(1)],
            Pane::Url | Pane::Sidebar => {}
        }
    }

    /// Shift-Tab: the tab before.
    pub(super) fn prev_tab(&mut self) {
        match self.pane {
            Pane::Request => {
                let i =
                    [RequestTab::Body, RequestTab::Headers, RequestTab::Params].iter().position(|t| *t == self.request_tab).unwrap_or(0);
                self.pick_tab(Pane::Request, (i + 2) % 3);
            }
            Pane::Response => {
                let i = usize::from(self.response_tab == ResponseTab::Headers);
                self.pick_tab(Pane::Response, (i + 1) % 2);
            }
            Pane::Url => self.move_pane(Pane::Sidebar),
            Pane::Sidebar => {}
        }
    }

    /// Like moving between splits: the response's left neighbour is the
    /// request, and only the left column leads to the sidebar.
    pub(super) fn move_left(&mut self) {
        let next = match self.pane {
            Pane::Response => Pane::Request,
            Pane::Url | Pane::Request | Pane::Sidebar => Pane::Sidebar,
        };
        self.move_pane(next);
    }

    pub(super) fn move_right(&mut self) {
        let next = match self.pane {
            Pane::Sidebar => Pane::Url,
            Pane::Url | Pane::Request => Pane::Response,
            Pane::Response => Pane::Response,
        };
        self.move_pane(next);
    }

    pub(super) fn move_down(&mut self) {
        if self.pane == Pane::Url {
            self.move_pane(Pane::Request);
        }
    }

    pub(super) fn move_up(&mut self) {
        if matches!(self.pane, Pane::Request | Pane::Response) {
            self.move_pane(Pane::Url);
        }
    }

    /// Leaving a pane in insert mode would leave a stray insert cursor.
    pub(super) fn leave_insert(&mut self) {
        let (pane, rt, st) = (self.pane, self.request_tab, self.response_tab);
        if let Some(p) = self.text_pane_mut(pane, rt, st) {
            if p.editor.mode() != Mode::Normal {
                p.editor.handle(KeyPress::key(Key::Esc), &mut qurir_vim::MemoryClipboard::default());
            }
        }
    }

    pub(super) fn next_tab(&mut self) {
        self.leave_insert();
        match self.pane {
            Pane::Request => {
                self.request_tab = match self.request_tab {
                    RequestTab::Body => RequestTab::Headers,
                    RequestTab::Headers => RequestTab::Params,
                    RequestTab::Params => RequestTab::Body,
                }
            }
            Pane::Response => {
                self.response_tab = match self.response_tab {
                    ResponseTab::Body => ResponseTab::Headers,
                    ResponseTab::Headers => ResponseTab::Body,
                }
            }
            Pane::Url => self.pane = Pane::Request,
            Pane::Sidebar => self.pane = Pane::Url,
        }
    }
}
