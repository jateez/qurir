//! Things shown over the window: the shortcut sheet (Ctrl-/), the
//! environment quick look (the eye in the top bar), the cookie manager,
//! the tip that shows a `{{variable}}`'s value on hover, and "Set as
//! variable" from the response.

use super::*;
use qurir_core::http::CookieInfo;
use qurir_core::json_at;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Overlay {
    Shortcuts,
    /// The environment's values, under the eye icon at this point.
    QuickLook(gpui::Point<gpui::Pixels>),
    Cookies,
}

/// Secret values never show; this does instead.
const MASKED: &str = "••••••";
/// Long values are cut in lists and tips.
const SHOWN_CHARS: usize = 80;

const SHORTCUTS: &[(&str, &[(&str, &str)])] = &[
    (
        "Requests",
        &[
            ("Ctrl-Enter", "send"),
            ("Ctrl-S", "save"),
            ("Ctrl-P", "find a request"),
            ("Ctrl-Shift-P", "all commands"),
            ("Ctrl-D", "duplicate (vim off)"),
            ("F2", "rename"),
            ("Ctrl-L", "go to the URL (vim off)"),
            ("Esc", "cancel a send"),
        ],
    ),
    (
        "Tabs",
        &[
            ("Ctrl-T", "new tab"),
            ("Ctrl-W", "close tab"),
            ("Ctrl-Shift-T", "reopen closed tab"),
            ("Ctrl-Tab", "next tab  (Shift: previous)"),
            ("Ctrl-1 … 9", "go to tab"),
            ("Middle-click", "close a tab"),
        ],
    ),
    (
        "Editing",
        &[
            ("Ctrl-F", "find (vim off; with vim: /)"),
            ("Ctrl-H", "find and replace (vim off; with vim: :%s)"),
            ("Ctrl-Z / Ctrl-Y", "undo / redo (vim off)"),
            ("Ctrl-Space", "complete a word or {{variable}}"),
            ("Right-click", "copy, paste, set as variable…"),
        ],
    ),
    (
        "Window",
        &[
            ("Ctrl-E", "switch environment (vim off)"),
            ("Ctrl-B", "show or hide the sidebar (vim off)"),
            ("Ctrl-,", "settings"),
            ("Ctrl-= / Ctrl--", "bigger / smaller text"),
            ("Ctrl-0", "default text size"),
            ("Ctrl-/", "this sheet"),
            ("Ctrl-h/j/k/l", "move between panes (vim)"),
        ],
    ),
];

impl Qurir {
    pub(super) fn toggle_overlay(&mut self, overlay: Overlay) {
        self.overlay = if self.overlay.as_ref().is_some_and(|o| std::mem::discriminant(o) == std::mem::discriminant(&overlay)) {
            None
        } else {
            Some(overlay)
        };
        // Saved cookies load with the client: make it, so they show before
        // the first send.
        if matches!(self.overlay, Some(Overlay::Cookies)) {
            if let Err(e) = self.client() {
                self.error(format!("{e:#}"));
            }
        }
    }

    pub(super) fn render_overlay(&self, window_size: gpui::Size<gpui::Pixels>, cx: &mut Context<Self>) -> Option<Div> {
        let panel = match self.overlay.as_ref()? {
            Overlay::Shortcuts => self.render_help(window_size, cx),
            Overlay::QuickLook(at) => self.render_quick_look(*at, window_size, cx),
            Overlay::Cookies => self.render_cookies(window_size, cx),
        };
        let centred = !matches!(self.overlay, Some(Overlay::QuickLook(_)));
        let layer = if centred {
            menus::backdrop_scrim(cx, self.theme.scrim(), |this, _| this.overlay = None).flex().items_center().justify_center()
        } else {
            menus::backdrop(cx, |this, _| this.overlay = None)
        };
        Some(layer.child(panel.on_mouse_down(MouseButton::Left, cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()))))
    }

    /// The popups' common frame: a title bar (icon, title, an optional
    /// button on the right), then whatever the caller adds.
    pub(super) fn panel_with(&self, title: impl Into<SharedString>, icon: Icon, width: f32, right: Option<Stateful<Div>>) -> Div {
        let t = &self.theme;
        div()
            .w(px(width))
            .flex()
            .flex_col()
            .bg(rgb(t.surface))
            .border_1()
            .border_color(rgb(t.strong_border))
            .rounded(px(10.))
            .shadow(t.elevated_shadow())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(16.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(rgb(t.border))
                    .child(icon.draw(self.settings.ui_font_size, t.focus_ring))
                    .child(div().flex_1().font_weight(gpui::FontWeight::SEMIBOLD).child(title.into()))
                    .children(right),
            )
    }

    /// `:help` and Ctrl-/: every shortcut and every command, scrolling when
    /// the window is short.
    fn render_help(&self, window_size: gpui::Size<gpui::Pixels>, cx: &mut Context<Self>) -> Div {
        let window_height = f32::from(window_size.height);
        let width = (f32::from(window_size.width) - 32.).clamp(320., 720.);
        let t = &self.theme;
        let key_row = |keys: String, what: String| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .py(px(1.))
                .child(
                    div().w(px(136.)).flex_shrink_0().flex().child(
                        div()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .bg(rgb(t.panel))
                            .border_1()
                            .border_color(rgb(t.border))
                            .font_family(self.editor_font.clone())
                            .text_size(px(11.5))
                            .text_color(rgb(t.fg))
                            .child(keys),
                    ),
                )
                .child(div().min_w(px(0.)).text_color(rgb(t.muted)).child(what))
        };
        let group = |title: &str, rows: Vec<Div>| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .w(px(330.))
                .child(div().pb(px(2.)).text_color(rgb(t.muted)).child(title.to_string()))
                .children(rows)
        };
        let mut groups: Vec<Div> = SHORTCUTS
            .iter()
            .map(|(title, keys)| group(title, keys.iter().map(|(k, w)| key_row(k.to_string(), w.to_string())).collect()))
            .collect();
        if self.settings.vim {
            groups.push(group("Space leader (vim)", LEADER.iter().map(|(k, w)| key_row(format!("Space {k}"), w.to_string())).collect()));
        }
        let commands = super::commands::COMMANDS.iter().map(|(name, what)| {
            div()
                .flex()
                .gap(px(10.))
                .child(div().w(px(130.)).flex_shrink_0().text_color(rgb(t.accent)).child(format!(":{name}")))
                .child(div().flex_1().min_w(px(0.)).text_color(rgb(t.fg)).child(what.to_string()))
        });
        let hint = if self.settings.vim {
            "Vim keys are on. Tab completes commands; Esc closes"
        } else {
            "Vim keys are off; turn them on in settings (Ctrl-,). Esc closes"
        };
        let close = self.icon_button(Icon::X, "Close  Esc", cx, |this, _, _, _| this.overlay = None);
        self.panel_with("Help", Icon::Keyboard, width, Some(close))
            .child(
                div()
                    .id("help")
                    .max_h(px((window_height - 120.).max(160.)))
                    .overflow_y_scroll()
                    .child(div().p(px(14.)).flex().flex_wrap().gap(px(16.)).children(groups))
                    .child(div().px(px(14.)).pb(px(4.)).text_color(rgb(t.muted)).child("Commands (type : first)"))
                    .child(div().px(px(14.)).pb(px(12.)).flex().flex_col().gap(px(2.)).children(commands)),
            )
            .child(div().px(px(14.)).py(px(8.)).border_t_1().border_color(rgb(t.border)).text_color(rgb(t.muted)).child(hint))
    }

    /// The variables in use: from the environment, and any set this session.
    fn render_quick_look(&self, at: gpui::Point<gpui::Pixels>, window_size: gpui::Size<gpui::Pixels>, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let file = self.environment_file();
        let title = self.environment.clone().unwrap_or_else(|| "No environment".into());
        let mut names: Vec<&String> = self.vars.keys().collect();
        names.sort();
        let secret = |name: &str| file.is_some_and(|f| f.variables.iter().any(|v| v.name == name && v.is_secret()));
        let session_only = |name: &str| file.is_none_or(|f| !f.variables.iter().any(|v| v.name == name));
        let rows = names.into_iter().map(|name| {
            let value = if secret(name) { MASKED.to_string() } else { truncate(&self.vars[name], SHOWN_CHARS) };
            div()
                .flex()
                .gap(px(10.))
                .px(px(12.))
                .py(px(2.))
                .child(div().w(px(150.)).flex_shrink_0().truncate().text_color(rgb(t.syntax.variable)).child(name.clone()))
                .child(div().flex_1().min_w(px(0.)).truncate().text_color(rgb(t.fg)).font_family(self.editor_font.clone()).child(value))
                .when(session_only(name), |d| d.child(div().text_color(rgb(t.muted)).child("session")))
        });
        let rows: Vec<Div> = rows.collect();
        let empty = rows.is_empty();
        let has_env = self.environment.is_some();
        let width = 460.;
        let x = (f32::from(at.x) - 200.).clamp(8., (f32::from(window_size.width) - width - 8.).max(8.));
        let y = f32::from(at.y).clamp(8., (f32::from(window_size.height) - 200.).max(8.));
        let close = self.icon_button(Icon::X, "Close  Esc", cx, |this, _, _, _| this.overlay = None);
        self.panel_with(title, Icon::Eye, width, Some(close))
            .rounded(px(8.))
            .shadow(t.popover_shadow())
            .absolute()
            .top(px(y))
            .left(px(x))
            .child(
                div()
                    .id("quick-look")
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .py(px(6.))
                    .when(empty, |d| d.child(div().px(px(12.)).text_color(rgb(t.muted)).child("No variables yet.")))
                    .children(rows),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .px(px(8.))
                    .py(px(6.))
                    .border_t_1()
                    .border_color(rgb(t.border))
                    .when(has_env, |d| {
                        d.child(self.labeled(Icon::Pencil, "Edit", toolbar::Style::Plain, cx, |this, _, window, cx| {
                            this.overlay = None;
                            this.run_command("env edit", window, cx);
                        }))
                    })
                    .child(self.labeled(Icon::Plus, "New environment…", toolbar::Style::Flat, cx, |this, _, _, _| {
                        this.overlay = None;
                        this.open_command_line("env new ");
                    })),
            )
    }

    /// The current environment's cookie session (cookies are per
    /// environment, and kept until Qurir closes).
    pub(super) fn current_cookies(&self) -> Vec<CookieInfo> {
        let key = self.environment.clone().unwrap_or_default();
        self.clients.get(&key).map(|c| c.list_cookies()).unwrap_or_default()
    }

    fn render_cookies(&self, window_size: gpui::Size<gpui::Pixels>, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let width = (f32::from(window_size.width) - 32.).clamp(320., 760.);
        let max_h = (f32::from(window_size.height) - 140.).clamp(140., 420.);
        let cookies = self.current_cookies();
        let env = self.environment.clone().unwrap_or_else(|| "no environment".into());
        let rows: Vec<Div> = cookies
            .into_iter()
            .map(|c| {
                let flags = [(c.http_only, "HttpOnly"), (c.secure, "Secure"), (!c.persistent, "session")]
                    .iter()
                    .filter(|(on, _)| *on)
                    .map(|(_, f)| *f)
                    .collect::<Vec<_>>()
                    .join(" · ");
                let cookie = c.clone();
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(3.))
                    .hover(|d| d.bg(rgb(t.selection)))
                    .child(div().w(px(160.)).flex_shrink_0().truncate().text_color(rgb(t.muted)).child(format!("{}{}", c.domain, c.path)))
                    .child(div().w(px(120.)).flex_shrink_0().truncate().text_color(rgb(t.syntax.key)).child(c.name.clone()))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .font_family(self.editor_font.clone())
                            .child(truncate(&c.value, SHOWN_CHARS)),
                    )
                    .child(div().text_color(rgb(t.muted)).child(flags))
                    .child(self.icon_button(Icon::Trash, "Remove this cookie", cx, move |this, _, _, _| {
                        let key = this.environment.clone().unwrap_or_default();
                        if let Some(client) = this.clients.get(&key) {
                            client.remove_cookie(&cookie);
                        }
                        this.save_cookies();
                    }))
            })
            .collect();
        let empty = rows.is_empty();
        let close = self.icon_button(Icon::X, "Close  Esc", cx, |this, _, _, _| this.overlay = None);
        self.panel_with(format!("Cookies  ·  {env}"), Icon::Cookie, width, Some(close))
            .child(
                div()
                    .id("cookies")
                    .max_h(px(max_h))
                    .overflow_y_scroll()
                    .py(px(6.))
                    .when(empty, |d| {
                        d.child(div().px(px(12.)).text_color(rgb(t.muted)).child("No cookies. They appear here when a response sets one."))
                    })
                    .children(rows),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(6.))
                    .border_t_1()
                    .border_color(rgb(t.border))
                    .child(div().flex_1().text_color(rgb(t.muted)).child(if self.settings.remember_cookies {
                        "Each environment has its own cookies, kept encrypted after Qurir closes."
                    } else {
                        "Each environment has its own cookies, kept until Qurir closes."
                    }))
                    .when(!empty, |d| {
                        d.child(self.labeled(Icon::Trash, "Clear all", toolbar::Style::Plain, cx, |this, _, _, _| {
                            let key = this.environment.clone().unwrap_or_default();
                            if let Some(client) = this.clients.get(&key) {
                                client.clear_cookies();
                            }
                            this.save_cookies();
                            this.info("Cookies cleared");
                        }))
                    }),
            )
    }

    /// The value of the `{{variable}}` under the mouse, near the mouse, clamped to the window.
    pub(super) fn render_variable_tip(&self, window_size: gpui::Size<gpui::Pixels>) -> Option<Div> {
        let (name, at) = self.hover.as_ref()?;
        let t = &self.theme;
        let secret = self.environment_file().is_some_and(|f| f.variables.iter().any(|v| &v.name == name && v.is_secret()));
        let (value, color) = match (name.starts_with('$'), self.vars.get(name)) {
            (true, _) => ("a new value on every send".to_string(), t.muted),
            (_, Some(_)) if secret => (MASKED.to_string(), t.fg),
            (_, Some(v)) => (truncate(v, SHOWN_CHARS), t.fg),
            (_, None) => {
                let env = self.environment.as_deref().map_or("no environment is selected".to_string(), |e| format!("not set in {e}"));
                (env, t.error)
            }
        };
        let tip_w = 420.;
        let tip_h = 34.;
        let x = f32::from(at.x).clamp(8., (f32::from(window_size.width) - tip_w - 8.).max(8.));
        let raw_y = f32::from(at.y) + 18.;
        let y = if raw_y + tip_h > f32::from(window_size.height) - 28. { (f32::from(at.y) - tip_h - 6.).max(8.) } else { raw_y };
        Some(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .max_w(px(tip_w))
                .px(px(10.))
                .py(px(6.))
                .flex()
                .items_center()
                .gap(px(8.))
                .bg(rgb(t.surface))
                .border_1()
                .border_color(rgb(t.strong_border))
                .rounded(px(6.))
                .shadow(t.popover_shadow())
                .child(Icon::Variable.draw(self.settings.ui_font_size, t.syntax.variable))
                .child(div().text_color(rgb(t.syntax.variable)).child(name.clone()))
                .child(div().min_w(px(0.)).truncate().text_color(rgb(color)).font_family(self.editor_font.clone()).child(value)),
        )
    }

    /// Mouse moved over a text pane: show or hide the variable tip.
    pub(super) fn hover_text(&mut self, pane: Pane, at: gpui::Point<gpui::Pixels>) -> bool {
        let (rt, st) = (self.request_tab, self.response_tab);
        let name = self.text_pane_mut(pane, rt, st).and_then(|p| p.variable_at(at));
        let next = name.map(|n| (n, at));
        let changed = next.as_ref().map(|(n, _)| n) != self.hover.as_ref().map(|(n, _)| n);
        if changed || (next.is_none() && self.hover.is_some()) {
            self.hover = next;
            return true;
        }
        false
    }

    /// "Set as variable": the selection, or the JSON value under the
    /// cursor. Asks for a name, suggesting the JSON key.
    pub(super) fn set_as_variable(&mut self) {
        let editor = &self.response.editor;
        let (value, name, path) = match editor.selected_text().filter(|s| !s.is_empty()) {
            Some(text) => (text, None, None),
            None => {
                let offset = editor.buffer.offset(editor.cursor());
                match json_at::value_at(&editor.text(), offset) {
                    Some(picked) => (picked.value, picked.key, Some(picked.path)),
                    None => return self.error("Select the text to keep, or put the cursor on a JSON value"),
                }
            }
        };
        let name = name.map(|n| variable_slug(&n)).filter(|n| !n.is_empty()).unwrap_or_else(|| "value".into());
        self.pending_var = Some(value);
        self.open_command_line(format!("setvar {name}"));
        if let Some(path) = path {
            self.info(format!("From {path}. Enter keeps it as {{{{{name}}}}}; type another name first if you like"));
        }
    }

    /// `:setvar name`: the picked value goes into the environment (or this
    /// session when none is selected).
    pub(super) fn finish_set_variable(&mut self, name: Option<&str>) -> Result<String> {
        let name = name.map(variable_slug).filter(|n| !n.is_empty()).ok_or_else(|| anyhow!("usage: :setvar name"))?;
        let value = self.pending_var.take().ok_or_else(|| anyhow!("right-click a response value and pick Set as variable first"))?;
        self.vars.insert(name.clone(), value.clone());
        self.refresh_completion_words();
        let Some(mut file) = self.environment_file().cloned() else {
            return Ok(format!("{{{{{name}}}}} set for this session (pick an environment to keep it)"));
        };
        if !file.variables.iter().any(|v| v.name == name) {
            file.variables.push(qurir_core::model::EnvVar { name: name.clone(), value: Some(value), ..Default::default() });
            Arc::make_mut(&mut self.workspace).save_environment(file)?;
        } else {
            self.persist_vars();
        }
        Ok(format!("{{{{{name}}}}} saved in {}", self.environment.as_deref().unwrap_or("")))
    }
}

/// A key as a variable name: letters, digits, `_`, `-` and `.`.
fn variable_slug(name: &str) -> String {
    name.trim().chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')).collect()
}
