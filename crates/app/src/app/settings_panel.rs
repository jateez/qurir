//! The settings screen (`â£,`): only the options worth changing often.

use super::*;

impl Qurir {
    pub(super) fn settings_key(&mut self, key: KeyPress, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.settings_row else { return };
        let last = settings_view::ROWS.len() - 1;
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
        let Some(forward) = change else { return };
        match settings_view::ROWS[row].change(&mut self.settings, forward) {
            Follow::Apply => self.apply_settings(window, cx),
            Follow::PickTheme => self.open_picker(PickerKind::Theme),
            Follow::Prompt(text) => {
                self.settings_row = None;
                self.open_command_line(text);
            }
        }
    }

    /// Save and use the current settings right away.
    pub(super) fn apply_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_settings();
        self.clients.clear();
        self.apply_theme(window.appearance());
        self.configure_editors();
        self.wake_cursor(cx);
    }

    pub(super) fn render_settings(&self) -> Option<Div> {
        let selected = self.settings_row?;
        let t = &self.theme;
        let s = &self.settings;
        let mut rows: Vec<Div> = Vec::new();
        for (i, row) in settings_view::ROWS.iter().enumerate() {
            if let Some(section) = row.section() {
                rows.push(div().px(px(14.)).pt(px(if i == 0 { 2. } else { 10. })).pb(px(2.)).text_color(rgb(t.accent)).child(section));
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
                    .px(px(14.))
                    .py(px(2.))
                    .when(on, |d| d.bg(rgb(t.selection)))
                    .child(div().flex_1().text_color(rgb(if on { t.fg } else { t.muted })).child(row.label()))
                    .child(div().text_color(rgb(value_color)).child(if on { format!("‹ {} ›", row.value(s)) } else { row.value(s) })),
            );
        }
        Some(
            div().absolute().top(px(56.)).left_0().right_0().flex().justify_center().child(
                div()
                    .w(px(560.))
                    .bg(rgb(t.surface))
                    .border_1()
                    .border_color(rgb(t.accent))
                    .rounded(px(6.))
                    .shadow_lg()
                    .py(px(8.))
                    .flex()
                    .flex_col()
                    .child(div().px(px(14.)).pb(px(6.)).text_color(rgb(t.fg)).child("Settings"))
                    .children(rows)
                    .child(
                        div()
                            .px(px(14.))
                            .pt(px(10.))
                            .text_color(rgb(t.muted))
                            .child("j/k move  ·  h/l change  ·  Esc close  ·  :settings file for everything else"),
                    ),
            ),
        )
    }
}
