//! The settings screen (Space-comma, or Ctrl-comma with vim off): only the options worth changing often.

use super::*;

impl Qurir {
    pub(super) fn settings_key(&mut self, key: KeyPress, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.settings_row else { return };
        let last = settings_view::rows(&self.settings).len() - 1;
        let change = match (key.key, key.ctrl) {
            (Key::Esc | Key::Char('q'), false) | (Key::Char('c' | '['), true) => {
                self.settings_row = None;
                None
            }
            (Key::Char('j') | Key::Down, false) | (Key::Char('n'), true) => {
                self.settings_row = Some((row + 1).min(last));
                None
            }
            (Key::Char('k') | Key::Up, false) | (Key::Char('p'), true) => {
                self.settings_row = Some(row.saturating_sub(1));
                None
            }
            (Key::Char('g'), false) => {
                self.settings_row = Some(0);
                None
            }
            (Key::Char('G'), false) => {
                self.settings_row = Some(last);
                None
            }
            (Key::Char('l' | ' ') | Key::Enter | Key::Right, false) => Some(true),
            (Key::Char('h') | Key::Left, false) => Some(false),
            (Key::Char(':'), false) => {
                self.settings_row = None;
                self.open_command_line("");
                None
            }
            _ => None,
        };
        if let Some(now) = self.settings_row {
            self.settings_scroll.scroll_to_item(settings_child_index(&self.settings, now));
        }
        let Some(forward) = change else { return };
        self.change_setting(row, forward, window, cx);
    }

    /// Change a row (a key or a click), then do what it asks.
    pub(super) fn change_setting(&mut self, row: usize, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let rows = settings_view::rows(&self.settings);
        let Some(&chosen) = rows.get(row) else { return };
        match chosen.change(&mut self.settings, forward) {
            Follow::Apply => {
                self.apply_settings(window, cx);
                // Rows can come and go (the theme rows follow Appearance):
                // stay on the same one.
                let now = settings_view::rows(&self.settings);
                self.settings_row = Some(now.iter().position(|r| *r == chosen).unwrap_or(0));
            }
            Follow::PickTheme { dark } => {
                self.theme_only = Some(dark);
                self.open_picker(PickerKind::Theme);
            }
            Follow::Prompt(text) => {
                self.settings_row = None;
                self.open_command_line(text);
            }
        }
    }

    /// Save and use the current settings right away.
    pub(super) fn apply_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_settings();
        if !self.settings.remember_cookies {
            self.forget_saved_cookies();
        }
        self.refresh_clients();
        self.apply_theme(window.appearance());
        self.configure_editors();
        self.wake_cursor(cx);
    }

    /// The rows scroll when the window is too short for all of them, and the
    /// selected row is kept in view.
    pub(super) fn render_settings(&self, window_size: gpui::Size<gpui::Pixels>, cx: &mut Context<Self>) -> Option<Div> {
        let window_height = f32::from(window_size.height);
        let width = (f32::from(window_size.width) - 32.).clamp(320., 600.);
        let selected = self.settings_row?;
        let t = &self.theme;
        let s = &self.settings;
        let mut rows: Vec<Div> = Vec::new();
        for (i, row) in settings_view::rows(s).iter().enumerate() {
            if let Some(section) = row.section() {
                rows.push(
                    div()
                        .px(px(16.))
                        .pt(px(if i == 0 { 6. } else { 14. }))
                        .pb(px(4.))
                        .text_size(px(11.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(t.muted))
                        .child(section.to_uppercase()),
                );
            }
            let on = i == selected;
            let value_color = if row.is_risky(s) {
                t.warning
            } else if on {
                t.fg
            } else {
                t.muted
            };
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .mx(px(8.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(t.panel)))
                    .when(on, |d| d.bg(rgb(t.selection)))
                    // Click changes it; right-click goes the other way.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.settings_row = Some(i);
                            this.change_setting(i, true, window, cx);
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.settings_row = Some(i);
                            this.change_setting(i, false, window, cx);
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .when(on, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                            .text_color(rgb(if on { t.fg } else { t.muted }))
                            .child(row.label(s)),
                    )
                    // A fixed column with room for the arrows, so rows don't shift.
                    .child(
                        div()
                            .w(px(230.))
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .gap(px(6.))
                            .text_color(rgb(value_color))
                            .child(div().text_color(rgb(t.muted)).when(!on, |d| d.opacity(0.)).child("‹"))
                            .child(div().min_w(px(0.)).truncate().child(row.value(s)))
                            .child(div().text_color(rgb(t.muted)).when(!on, |d| d.opacity(0.)).child("›")),
                    ),
            );
        }
        let footer = if self.settings.vim {
            "j/k move  ·  h/l change  ·  Esc close  ·  :settings file for everything else"
        } else {
            "Click to change (right-click: back)  ·  arrows work too  ·  Esc closes"
        };
        let close = self.icon_button(Icon::X, "Close  Esc", cx, |this, _, _, _| this.settings_row = None);
        let panel = self
            .panel_with("Settings", Icon::Settings, width, Some(close))
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()))
            .child(
                div()
                    .id("settings-rows")
                    .flex()
                    .flex_col()
                    .py(px(4.))
                    // Title, footer and some air: the rest of the window.
                    .max_h(px((window_height - 160.).max(120.)))
                    .overflow_y_scroll()
                    .track_scroll(&self.settings_scroll)
                    .children(rows),
            )
            .child(div().px(px(14.)).py(px(8.)).border_t_1().border_color(rgb(t.border)).text_color(rgb(t.muted)).child(footer));
        Some(
            super::menus::backdrop_scrim(cx, t.scrim(), |this, _| this.settings_row = None)
                .flex()
                .items_center()
                .justify_center()
                .child(panel),
        )
    }
}

/// Where a settings row sits among the drawn children (section titles
/// take a child each).
fn settings_child_index(s: &crate::settings::Settings, row: usize) -> usize {
    let rows = settings_view::rows(s);
    let sections = rows[..=row.min(rows.len() - 1)].iter().filter(|r| r.section().is_some()).count();
    row + sections
}
