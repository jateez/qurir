//! Keys: who gets each key press (picker, command line, settings, leader,
//! the focused editor), and moving between panes and tabs.

use super::*;

impl Qurir {
    pub(super) fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // F-keys aren't vim keys: F2 renames, F6 / Shift-F6 move between panes.
        let modal = self.menu.is_some() || self.picker.is_some() || self.command.is_some() || self.settings_row.is_some();
        match event.keystroke.key.as_str() {
            "f2" if !modal => {
                cx.stop_propagation();
                let id = self.current.clone().unwrap_or_default();
                self.open_command_line(format!("rename {id}"));
                return cx.notify();
            }
            "f6" if !modal => {
                cx.stop_propagation();
                self.cycle_pane(!event.keystroke.modifiers.shift);
                return cx.notify();
            }
            _ => {}
        }
        let Some(key) = to_key_press(&event.keystroke) else { return };
        cx.stop_propagation();
        self.wake_cursor(cx);
        self.hover = None;
        if !matches!(self.overlay, None | Some(overlays::Overlay::QuickLook(_))) || (self.overlay.is_some() && key.key == Key::Esc) {
            // Keys close the shortcut sheet and the cookie list (the quick
            // look stays while you type).
            self.overlay = None;
            if key.key == Key::Esc || key == KeyPress::ctrl('/') {
                return cx.notify();
            }
        }
        if key != KeyPress::ctrl('w') && key != KeyPress::ctrl('t') {
            self.closing_tab = None;
        }

        if self.menu.is_some() {
            self.menu_key(key, window, cx);
        } else if self.picker.is_some() {
            self.picker_key(key, window, cx);
        } else if self.command.is_some() {
            self.command_key(key, window, cx);
        } else if self.settings_row.is_some() {
            self.settings_key(key, window, cx);
        } else if self.env_editor.is_some() {
            self.env_key(key, cx);
        } else if self.find.as_ref().is_some_and(|f| f.pane == self.pane && f.focused) && self.find_key(key) {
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
            let vim = self.settings.vim;
            let typing_vim = vim && self.focused_mode() == Some(Mode::Insert);
            let no_tabs = self.tabs.is_empty();
            match key.key {
                // Nothing open: nothing to send or save.
                Key::Enter | Key::Char('s') if no_tabs => return self.info("No open request: Ctrl-T for a new one"),
                Key::Enter => return self.send(cx),
                Key::Char('s') => return self.run_command("w", window, cx),
                Key::Char('p') if key.shift => return self.open_palette(),
                Key::Char('h') if vim => return self.move_left(),
                Key::Char('l') if vim => return self.move_right(),
                Key::Char('j') if vim => return self.move_down(),
                Key::Char('k') if vim => return self.move_up(),
                // Tabs.
                Key::Char('t') if key.shift => return self.reopen_tab(),
                Key::Char('t') => {
                    self.open_in_tab(None);
                    return self.move_pane(Pane::Url);
                }
                Key::Char('w') if !typing_vim => return self.close_tab(self.active_tab),
                Key::Tab => return self.cycle_tab(true),
                Key::BackTab => return self.cycle_tab(false),
                Key::Char(c @ '1'..='9') => {
                    let n = c as usize - '1' as usize;
                    // Ctrl-9 is the last tab, as in browsers.
                    return self.switch_tab(if c == '9' { self.tabs.len().saturating_sub(1) } else { n });
                }
                // Text size and the shortcut sheet.
                Key::Char('=' | '+') => return self.zoom(1.),
                Key::Char('-') => return self.zoom(-1.),
                Key::Char('0') => return self.zoom(0.),
                Key::Char('/') => return self.toggle_overlay(overlays::Overlay::Shortcuts),
                _ => {}
            }
            if !vim && self.ctrl_shortcut(key, window, cx) {
                return;
            }
        }

        if self.pane == Pane::Sidebar {
            return self.sidebar_key(key, window, cx);
        }
        // No tabs, so no editors: Enter starts a new request, : still works.
        if self.tabs.is_empty() {
            match key.key {
                Key::Enter => {
                    self.open_in_tab(None);
                    self.move_pane(Pane::Url);
                }
                Key::Char(':') if self.settings.vim => self.open_command_line(""),
                _ => {}
            }
            return;
        }

        let pane = self.pane;
        let tab_request = self.request_tab;
        let tab_response = self.response_tab;
        let sending = self.is_active_sending();
        let chain_running = self.chain.is_some();
        let vim = self.settings.vim;
        let Some(text_pane) = self.text_pane_mut(pane, tab_request, tab_response) else { return };
        // Tab moves between a table's cells (with vim: while typing).
        let tabbing = matches!(key.key, Key::Tab | Key::BackTab) && !key.ctrl;
        if tabbing
            && text_pane.table.is_some()
            && (!vim || text_pane.editor.mode() == Mode::Insert)
            && text_pane.table_tab(key.key == Key::Tab)
        {
            return;
        }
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
        // A curl command pasted into the URL bar fills the whole request.
        let pasting = if vim { idle && matches!(key.key, Key::Char('p' | 'P')) && !key.ctrl } else { key == KeyPress::ctrl('v') };
        if pane == Pane::Url && pasting && cx.read_from_clipboard().and_then(|c| c.text()).is_some_and(|t| curl::is_curl(&t)) {
            match self.paste_curl(false, None, cx) {
                Ok(msg) => self.info(msg),
                Err(e) => self.error(format!("{e:#}")),
            }
            return;
        }
        // With vim off, Tab leaves the one-line URL bar (spaces would be junk).
        if pane == Pane::Url && !vim && matches!(key.key, Key::Tab) && !key.ctrl {
            return self.next_tab();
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
            (Key::Tab, _) => self.next_tab(),
            (Key::BackTab, _) => self.prev_tab(),
            // Vim off: Esc with nothing selected stops what's running.
            (Key::Esc, false) if self.is_active_sending() => self.cancel_send(),
            (Key::Esc, false) if self.chain.is_some() => self.cancel_chain(),
            (Key::Esc, false) if self.find.is_some() => self.find = None,
            _ => {}
        }
    }

    /// Vim off: the usual editor shortcuts for things the space leader does
    /// with vim on. Returns whether the key was one of them.
    fn ctrl_shortcut(&mut self, key: KeyPress, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // Ctrl-P cycles an open completion menu instead.
        let (pane, rt, st) = (self.pane, self.request_tab, self.response_tab);
        let completing = self.text_pane_mut(pane, rt, st).is_some_and(|p| p.editor.completion().is_some());
        let in_text = pane != Pane::Sidebar;
        match key.key {
            Key::Char('p') if !completing => self.open_picker(PickerKind::Request),
            Key::Char('e') => self.open_picker(PickerKind::Environment),
            Key::Char('o') => self.open_picker(PickerKind::Workspace),
            Key::Char(',') => self.settings_row = Some(0),
            Key::Char('b') => self.toggle_sidebar(),
            Key::Char('f') if in_text => self.open_find(false),
            Key::Char('h') if in_text => self.open_find(true),
            Key::Char('d') => self.run_command("duplicate", window, cx),
            Key::Char('l') => {
                // Like a browser's address bar: focus it with the URL selected.
                self.move_pane(Pane::Url);
                self.url.editor.select_all();
            }
            _ => return false,
        }
        true
    }

    /// The focused editor's mode, if a text pane has focus.
    pub(super) fn focused_mode(&mut self) -> Option<Mode> {
        let (pane, rt, st) = (self.pane, self.request_tab, self.response_tab);
        self.text_pane_mut(pane, rt, st).map(|p| p.editor.mode())
    }

    /// Ctrl-= / Ctrl-- / Ctrl-0: all text bigger, smaller, or back to the default.
    pub(super) fn zoom(&mut self, step: f32) {
        let defaults = Settings::default();
        let (ui, editor) = if step == 0. {
            (defaults.ui_font_size, defaults.editor_font_size)
        } else {
            (self.settings.ui_font_size + step, self.settings.editor_font_size + step)
        };
        if !(8.0..=40.0).contains(&editor) || !(8.0..=40.0).contains(&ui) {
            return;
        }
        self.settings.ui_font_size = ui;
        self.settings.editor_font_size = editor;
        self.save_settings();
        self.info(format!("Text size {editor}"));
    }

    /// F6: sidebar → URL → request → response, around.
    pub(super) fn cycle_pane(&mut self, forward: bool) {
        let order = [Pane::Sidebar, Pane::Url, Pane::Request, Pane::Response];
        let at = order.iter().position(|p| *p == self.pane).unwrap_or(1);
        for step in 1..=order.len() {
            let i = if forward { (at + step) % order.len() } else { (at + order.len() * 2 - step) % order.len() };
            if order[i] != Pane::Sidebar || self.sidebar_open {
                return self.move_pane(order[i]);
            }
        }
    }

    pub(super) fn toggle_sidebar(&mut self) {
        self.sidebar_open = !self.sidebar_open;
        if !self.sidebar_open && self.pane == Pane::Sidebar {
            self.pane = Pane::Url;
        }
    }

    pub(super) fn sidebar_key(&mut self, key: KeyPress, window: &mut Window, cx: &mut Context<Self>) {
        // Vim off: typing in the list searches it (arrows still move).
        if let (Key::Char(c), false, false) = (key.key, key.ctrl, self.settings.vim) {
            self.open_picker(PickerKind::Request);
            if let Some(picker) = &mut self.picker {
                picker.push(c);
            }
            return;
        }
        // Requests you can land on: not inside a folded folder.
        let visible: Vec<usize> = self
            .sidebar_rows()
            .into_iter()
            .filter_map(|row| match row {
                SidebarRow::Request { index, .. } => Some(index),
                SidebarRow::Folder { .. } => None,
            })
            .collect();
        let at = visible.iter().position(|&i| i == self.sidebar_index);
        let step = |forward: bool| -> Option<usize> {
            match at {
                Some(at) if forward => visible.get(at + 1).copied(),
                Some(at) => at.checked_sub(1).map(|a| visible[a]),
                None => visible.first().copied(),
            }
        };
        match key.key {
            Key::Char('j') | Key::Down => {
                self.sidebar_index = step(true).unwrap_or(self.sidebar_index);
                self.sidebar_follow_selection = true;
            }
            Key::Char('k') | Key::Up => {
                self.sidebar_index = step(false).unwrap_or(self.sidebar_index);
                self.sidebar_follow_selection = true;
            }
            Key::Char('g') | Key::Home => {
                self.sidebar_index = visible.first().copied().unwrap_or(0);
                self.sidebar_follow_selection = true;
            }
            Key::Char('G') | Key::End => {
                self.sidebar_index = visible.last().copied().unwrap_or(0);
                self.sidebar_follow_selection = true;
            }
            // Fold or unfold the selected request's folder.
            Key::Char('h') | Key::Left | Key::Char('z') => {
                if let Some(folder) = self.workspace.requests.get(self.sidebar_index).map(|r| r.folder().to_string()) {
                    if !folder.is_empty() && !self.collapsed.remove(&folder) {
                        self.collapsed.insert(folder);
                    }
                }
            }
            Key::Enter | Key::Char('l') | Key::Char('o') => {
                let id = self.workspace.requests.get(self.sidebar_index).map(|r| r.id.clone());
                if id.is_some() {
                    self.open_in_tab(id);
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
            "fa" => self.open_picker_any(cx),
            "fw" => self.open_picker(PickerKind::Workspace),
            "fe" => self.open_picker(PickerKind::Environment),
            "fv" => self.open_picker(PickerKind::Variable),
            "fh" => self.open_picker(PickerKind::History),
            "fs" => self.open_picker(PickerKind::Sample),
            "fc" => self.open_picker(PickerKind::Chain),
            "," => self.settings_row = Some(0),
            "ft" => self.open_picker(PickerKind::Theme),
            "e" => self.toggle_sidebar(),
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
        let initial = text.into();
        self.command = Some(CommandLine::new(initial.clone()));
        self.command_history_index = None;
        if initial.is_empty() {
            self.command_hints = super::commands::COMMANDS.iter().take(MAX_COMMAND_HINTS).map(|(name, _)| (*name).to_string()).collect();
        } else {
            self.command_hints.clear();
        }
    }

    /// Suggestions above the command line, worked out as you type. Paths
    /// aren't listed (reading folders on each key could stall typing on a
    /// slow drive); Tab still completes them.
    fn refresh_command_hints(&mut self, cx: &App) {
        self.command_hints.clear();
        let Some(command) = self.command.as_ref().filter(|c| c.menu().is_none()) else { return };
        if let crate::cmdline::Target::Arg { command: name, .. } = command.target() {
            if matches!(name, "open" | "import" | "saveas" | "export" | "wsl" | "font") {
                return;
            }
        }
        self.command_hints = command.suggestions(|target| self.complete_command(target, cx));
        self.command_hints.truncate(MAX_COMMAND_HINTS);
    }

    /// Click a suggested command or argument from the floating `:` picker.
    pub(super) fn pick_command_hint(&mut self, item: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(command) = self.command.as_ref() else { return };
        match command.target() {
            crate::cmdline::Target::Command(_) => {
                let needs_arg = matches!(
                    item.as_str(),
                    "auth"
                        | "body"
                        | "browse"
                        | "chain"
                        | "curl"
                        | "delete"
                        | "duplicate"
                        | "env"
                        | "envcolor"
                        | "export"
                        | "font"
                        | "fontsize"
                        | "import"
                        | "let"
                        | "method"
                        | "mode"
                        | "new"
                        | "rename"
                        | "sample"
                        | "saveas"
                        | "setvar"
                        | "unlet"
                        | "wsl"
                );
                if needs_arg {
                    self.command = Some(CommandLine::new(format!("{item} ")));
                    self.refresh_command_hints(cx);
                } else {
                    self.command = None;
                    self.command_hints.clear();
                    self.run_command(&item, window, cx);
                }
            }
            crate::cmdline::Target::Arg { command: cmd_name, .. } => {
                let full = format!("{cmd_name} {item}");
                self.command = None;
                self.command_hints.clear();
                self.run_command(&full, window, cx);
            }
        }
    }

    pub(super) fn command_key(&mut self, key: KeyPress, window: &mut Window, cx: &mut Context<Self>) {
        // When live command hints are open, Ctrl-N / Ctrl-P step right into the completion menu.
        if !self.command_hints.is_empty() && key.ctrl && matches!(key.key, Key::Char('n' | 'p')) {
            if let Some(mut command) = self.command.take() {
                command.complete(key.key == Key::Char('n'), |target| self.complete_command(target, cx));
                self.command = Some(command);
                self.refresh_command_hints(cx);
            }
            return;
        }
        let Some(command) = self.command.as_mut() else { return };
        match command.handle(key) {
            Action::None => self.refresh_command_hints(cx),
            Action::Close => {
                self.command = None;
                self.command_hints.clear();
            }
            Action::Run => {
                self.command_hints.clear();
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
                self.refresh_command_hints(cx);
            }
            Action::Recall(older) => {
                self.recall_command(older);
                self.refresh_command_hints(cx);
            }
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

    pub(super) fn picker_key(&mut self, key: KeyPress, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.picker.as_mut() else { return };
        match (key.key, key.ctrl) {
            (Key::Esc, _) | (Key::Char('c' | '['), true) => {
                let previewing = picker.kind == PickerKind::Theme;
                self.picker = None;
                self.theme_only = None;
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
                    self.pick(kind, item, window, cx);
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
            (Pane::Request, RequestTab::Auth, _) => &mut self.auth,
            (Pane::Response, _, ResponseTab::Body) => &mut self.response,
            (Pane::Response, _, ResponseTab::Headers) => &mut self.response_headers,
            (Pane::Response, _, ResponseTab::Sent) => &mut self.response_sent,
            (Pane::Env, ..) => return self.env_editor.as_mut().map(|e| &mut e.text),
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

    /// A click in a text pane: place the cursor (Shift extends the
    /// selection); a double click selects the word, a triple click the line.
    pub(super) fn click_text(&mut self, pane: Pane, at: gpui::Point<gpui::Pixels>, clicks: usize, shift: bool, cx: &mut Context<Self>) {
        let (rt, st) = (self.request_tab, self.response_tab);
        let Some(p) = self.text_pane_mut(pane, rt, st) else { return };
        let Some(pos) = p.position_at(at) else { return };
        if shift {
            return p.editor.extend_to(pos);
        }
        p.editor.click(pos);
        if !p.editor.is_modal() {
            match clicks {
                2 => p.editor.select_word(),
                3.. => p.editor.select_line(),
                _ => {}
            }
            return;
        }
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
            Pane::Request => self.request_tab = RequestTab::ALL[index.min(RequestTab::ALL.len() - 1)],
            Pane::Response => self.response_tab = ResponseTab::ALL[index.min(ResponseTab::ALL.len() - 1)],
            Pane::Url | Pane::Sidebar | Pane::Env => {}
        }
    }

    /// Shift-Tab: the tab before.
    pub(super) fn prev_tab(&mut self) {
        match self.pane {
            Pane::Request => {
                let len = RequestTab::ALL.len();
                self.pick_tab(Pane::Request, (self.request_tab.index() + len - 1) % len);
            }
            Pane::Response => {
                let len = ResponseTab::ALL.len();
                self.pick_tab(Pane::Response, (self.response_tab.index() + len - 1) % len);
            }
            Pane::Url => self.move_pane(Pane::Sidebar),
            Pane::Sidebar | Pane::Env => {}
        }
    }

    /// Like moving between splits: the response's left neighbour is the
    /// request, and only the left column leads to the sidebar.
    pub(super) fn move_left(&mut self) {
        let next = match self.pane {
            Pane::Response => Pane::Request,
            Pane::Url | Pane::Request | Pane::Sidebar => Pane::Sidebar,
            Pane::Env => Pane::Env,
        };
        self.move_pane(next);
    }

    pub(super) fn move_right(&mut self) {
        let next = match self.pane {
            Pane::Sidebar => Pane::Url,
            Pane::Url | Pane::Request => Pane::Response,
            Pane::Response | Pane::Env => Pane::Response,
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
            Pane::Request => self.request_tab = RequestTab::ALL[(self.request_tab.index() + 1) % RequestTab::ALL.len()],
            Pane::Response => {
                self.response_tab = ResponseTab::ALL[(self.response_tab.index() + 1) % ResponseTab::ALL.len()];
            }
            Pane::Url => self.pane = Pane::Request,
            Pane::Sidebar => self.pane = Pane::Url,
            Pane::Env => {}
        }
    }
}
