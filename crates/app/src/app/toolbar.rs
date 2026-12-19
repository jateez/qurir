//! The clickable parts: top bar (workspace, environment, theme, settings),
//! the method / Send / Save buttons, and the response's actions. Every
//! button does what a key or `:` command does, so mouse and keyboard
//! never disagree.

use super::*;

/// What a button looks like.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Style {
    /// Outlined, quiet.
    Plain,
    /// Filled with the accent colour (Send).
    Primary,
    /// No border, for icon-like actions in a bar.
    Flat,
}

pub(super) const TOP_BAR_HEIGHT: f32 = 32.;

impl Qurir {
    /// A button that runs `on_click`. Mouse down (not up) so it feels as
    /// quick as a key.
    pub(super) fn button(
        &self,
        label: impl Into<SharedString>,
        style: Style,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &MouseDownEvent, &mut Window, &mut Context<Self>) + 'static,
    ) -> Div {
        let t = &self.theme;
        let base = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .px(px(8.))
            .py(px(2.))
            .rounded(px(4.))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.menu = None;
                    on_click(this, event, window, cx);
                    cx.notify();
                }),
            )
            .child(label.into());
        match style {
            Style::Primary => base.bg(rgb(t.accent)).text_color(rgb(t.bg)).hover(|d| d.opacity(0.85)),
            Style::Plain => {
                base.border_1().border_color(rgb(t.border)).text_color(rgb(t.fg)).hover(|d| d.bg(rgb(t.surface)).border_color(rgb(t.muted)))
            }
            Style::Flat => base.text_color(rgb(t.muted)).hover(|d| d.bg(rgb(t.surface)).text_color(rgb(t.fg))),
        }
    }

    /// Workspace and environment on the left; palette, theme and settings
    /// on the right.
    pub(super) fn render_top_bar(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let workspace = self.workspace.name();
        let workspace = if workspace.is_empty() { "Open a folder".to_string() } else { workspace };
        let env = self.environment.clone().unwrap_or_else(|| "No environment".into());
        let mode = match self.settings.theme_mode {
            ThemeMode::Dark => "Theme: dark",
            ThemeMode::Light => "Theme: light",
            ThemeMode::System => "Theme: Windows",
        };
        div()
            .h(px(TOP_BAR_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .bg(rgb(t.panel))
            .border_b_1()
            .border_color(rgb(t.border))
            .child(
                self.button(format!("{workspace}  ▾"), Style::Flat, cx, |this, _, _, _| this.open_picker(PickerKind::Workspace))
                    .text_color(rgb(t.fg)),
            )
            .child(div().text_color(rgb(t.border)).child("/"))
            .child(
                self.button(format!("{env}  ▾"), Style::Flat, cx, |this, _, _, _| this.open_picker(PickerKind::Environment))
                    .text_color(rgb(t.syntax.variable)),
            )
            .child(div().flex_1())
            .child(self.button("Commands", Style::Flat, cx, |this, _, _, _| this.open_palette()))
            .child(self.button(mode, Style::Flat, cx, |this, _, window, _| {
                // System → Light → Dark → System.
                this.settings.theme_mode = match this.settings.theme_mode {
                    ThemeMode::System => ThemeMode::Light,
                    ThemeMode::Light => ThemeMode::Dark,
                    ThemeMode::Dark => ThemeMode::System,
                };
                this.apply_theme(window.appearance());
                this.save_settings();
            }))
            .child(self.button("Settings", Style::Flat, cx, |this, _, _, _| this.settings_row = Some(0)))
    }

    /// `[POST ▾]  url…  [Send] [Save]`.
    pub(super) fn render_request_bar(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let line_height = self.line_height();
        let url_focused = self.pane == Pane::Url;
        let dirty = self.is_dirty();
        let sending = self.sending.is_some() || self.chain.is_some();
        let method = self.method.clone();
        let title = self.current.clone().unwrap_or_else(|| "unsaved".into());

        let send = if sending {
            self.button("Cancel", Style::Plain, cx, |this, _, _, _| {
                this.cancel_send();
                this.cancel_chain();
            })
        } else {
            self.button("Send", Style::Primary, cx, |this, _, _, cx| this.send(cx))
        };
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .py(px(6.))
            .border_b_1()
            .border_color(rgb(t.border))
            .child(
                self.button(format!("{method} ▾"), Style::Plain, cx, |this, event, _, _| {
                    let at = gpui::point(event.position.x, event.position.y + px(14.));
                    this.open_method_menu(at);
                })
                .min_w(px(84.))
                .justify_between()
                .text_color(rgb(t.method_color(&method))),
            )
            .child({
                let empty = self.url.editor.buffer.line_count() == 1 && self.url.editor.buffer.line(0).is_empty();
                div()
                    .relative()
                    .flex_1()
                    .min_w(px(0.))
                    .h(px(line_height + 6.))
                    .flex()
                    .items_center()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(if url_focused { t.accent } else { t.border }))
                    .bg(rgb(t.bg))
                    .child(div().size_full().child(self.render_text_area(Pane::Url, &self.url, cx)))
                    .when(empty, |d| {
                        d.child(
                            div()
                                .absolute()
                                .left(px(10.))
                                .top_0()
                                .bottom_0()
                                .flex()
                                .items_center()
                                .text_color(rgb(t.muted))
                                .child("https://…  or paste a curl command"),
                        )
                    })
            })
            .child(div().max_w(px(180.)).truncate().text_color(rgb(t.muted)).child(title))
            .child(send)
            .child(
                self.button(if dirty { "Save ●" } else { "Save" }, Style::Plain, cx, |this, _, window, cx| {
                    this.run_command("w", window, cx)
                })
                .when(dirty, |d| d.text_color(rgb(t.warning))),
            )
    }

    /// Right of the response tabs: the status, then copy / curl / sample /
    /// save / wrap.
    pub(super) fn render_response_actions(&self, status: Div, cx: &mut Context<Self>) -> Div {
        let has_response =
            self.last.is_some() || self.response.editor.buffer.line_count() > 1 || !self.response.editor.buffer.line(0).is_empty();
        div()
            .flex()
            .items_center()
            .gap(px(2.))
            .min_w(px(0.))
            .child(div().min_w(px(0.)).truncate().pr(px(6.)).child(status))
            .when(has_response, |d| {
                d.child(self.button("Copy", Style::Flat, cx, |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(this.response.text()));
                    this.info("Copied the response");
                }))
                .child(self.button("Sample", Style::Flat, cx, |this, _, window, cx| this.run_command("sample", window, cx)))
                .child(self.button("Save as…", Style::Flat, cx, |this, _, _, _| this.open_command_line("saveas ")))
            })
            .child(self.button("curl", Style::Flat, cx, |this, _, _, cx| this.copy_curl(cx)))
            .child(self.button(if self.settings.wrap { "Wrap ✓" } else { "Wrap" }, Style::Flat, cx, |this, _, window, cx| {
                this.run_command("wrap", window, cx)
            }))
    }
}
