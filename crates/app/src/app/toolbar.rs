//! The clickable parts: top bar (workspace, environment, theme, settings),
//! the method / Send / Save buttons, and the response's actions. Every
//! button does what a key or `:` command does, so mouse and keyboard
//! never disagree.

use super::*;
use gpui::{ElementId, FontWeight, Stateful};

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

/// The little label that appears when you hover an icon.
pub(super) struct Tip {
    text: SharedString,
    font: SharedString,
    fg: u32,
    bg: u32,
    border: u32,
}

impl Tip {
    pub(super) fn new(text: SharedString, font: SharedString, fg: u32, bg: u32, border: u32) -> Self {
        Self { text, font, fg, bg, border }
    }
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .font_family(self.font.clone())
            .text_size(px(12.))
            .px(px(8.))
            .py(px(3.))
            .rounded(px(4.))
            .bg(rgb(self.bg))
            .border_1()
            .border_color(rgb(self.border))
            .text_color(rgb(self.fg))
            .shadow(vec![gpui::BoxShadow {
                color: gpui::Hsla::from(rgb(self.border)),
                offset: gpui::point(px(2.), px(2.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: false,
            }])
            .child(self.text.clone())
    }
}

impl Qurir {
    /// A clickable box. Mouse down (not up) so it feels as quick as a key.
    fn clickable(
        &self,
        style: Style,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &MouseDownEvent, &mut Window, &mut Context<Self>) + 'static,
    ) -> Div {
        let t = &self.theme;
        let base =
            div().flex().flex_shrink_0().items_center().gap(px(6.)).px(px(8.)).py(px(3.)).rounded(px(4.)).cursor_pointer().on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.menu = None;
                    on_click(this, event, window, cx);
                    cx.notify();
                }),
            );
        match style {
            Style::Primary => base
                .border_1()
                .border_color(rgb(t.strong_border))
                .bg(rgb(t.accent))
                .text_color(rgb(t.bg))
                .font_weight(FontWeight::SEMIBOLD)
                .shadow(t.hard_shadow(2.))
                .hover(|d| d.opacity(0.88)),
            Style::Plain => base
                .border_1()
                .border_color(rgb(t.strong_border))
                .bg(rgb(t.bg))
                .text_color(rgb(t.fg))
                .font_weight(FontWeight::MEDIUM)
                .shadow(t.hard_shadow(2.))
                .hover(|d| d.bg(rgb(t.surface))),
            Style::Flat => base.text_color(rgb(t.muted)).hover(|d| d.bg(rgb(t.surface)).text_color(rgb(t.fg))),
        }
    }

    fn icon_color(&self, style: Style) -> u32 {
        match style {
            Style::Primary => self.theme.bg,
            Style::Plain => self.theme.fg,
            Style::Flat => self.theme.muted,
        }
    }

    /// An icon, then a label.
    pub(super) fn labeled(
        &self,
        icon: Icon,
        label: impl Into<SharedString>,
        style: Style,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &MouseDownEvent, &mut Window, &mut Context<Self>) + 'static,
    ) -> Div {
        let size = self.settings.ui_font_size;
        self.clickable(style, cx, on_click).child(icon.draw(size, self.icon_color(style))).child(label.into())
    }

    /// Just an icon; hovering shows what it does (and its key).
    pub(super) fn icon_button(
        &self,
        icon: Icon,
        tip: impl Into<SharedString>,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &MouseDownEvent, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        self.icon_button_colored(icon, tip, self.theme.muted, cx, on_click)
    }

    pub(super) fn icon_button_colored(
        &self,
        icon: Icon,
        tip: impl Into<SharedString>,
        color: u32,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &MouseDownEvent, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let tip: SharedString = tip.into();
        let t = &self.theme;
        let (font, fg, bg, border) = (self.ui_font.clone(), t.fg, t.surface, t.strong_border);
        let size = self.settings.ui_font_size + 2.;
        self.clickable(Style::Flat, cx, on_click)
            .px(px(5.))
            .child(icon.draw(size, color))
            .id(ElementId::Name(tip.clone()))
            .tooltip(move |_, cx| cx.new(|_| Tip { text: tip.clone(), font: font.clone(), fg, bg, border }).into())
    }

    /// Workspace and environment on the left; commands, theme and settings
    /// on the right.
    pub(super) fn render_top_bar(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let size = self.settings.ui_font_size;
        let workspace = self.workspace.name();
        let workspace = if workspace.is_empty() { "Open a folder".to_string() } else { workspace };
        let env = self.environment.clone().unwrap_or_else(|| "No environment".into());
        let (mode_icon, mode_tip) = match self.settings.theme_mode {
            ThemeMode::Dark => (Icon::Moon, "Dark theme: click for the Windows setting"),
            ThemeMode::Light => (Icon::Sun, "Light theme: click for dark"),
            ThemeMode::System => (Icon::Monitor, "Following Windows: click for light"),
        };
        let settings_tip = if self.settings.vim { "Settings  Space ," } else { "Settings  Ctrl-," };
        let env_color = self.env_color();
        div()
            .h(px(TOP_BAR_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(8.))
            .bg(rgb(t.panel))
            // A coloured environment draws a line under the whole bar, so
            // which one you're on is never missed.
            .map(|d| match env_color {
                Some(c) => d.border_b_2().border_color(rgb(c)),
                None => d.border_b_1().border_color(rgb(t.border)),
            })
            .child(
                self.clickable(Style::Flat, cx, |this, event, _, _| {
                    let at = gpui::point(event.position.x, event.position.y + px(14.));
                    this.open_workspace_menu(at);
                })
                .border_1()
                .border_color(rgb(t.border))
                .bg(rgb(t.bg))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(t.fg))
                .child(Icon::Folder.draw(size, t.accent))
                .child(workspace)
                .child(Icon::ChevronDown.draw(size - 2., t.muted)),
            )
            .child(
                self.clickable(Style::Flat, cx, |this, event, _, _| {
                    let at = gpui::point(event.position.x, event.position.y + px(14.));
                    this.open_env_menu(at);
                })
                .border_1()
                .border_color(rgb(env_color.unwrap_or(t.border)))
                .bg(rgb(t.bg))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(env_color.unwrap_or(t.syntax.variable)))
                // Tinted with its colour (about 15% over the bar).
                .when_some(env_color, |d, c| d.bg(gpui::rgba((c << 8) | 0x22)))
                .child(Icon::Layers.draw(size, env_color.unwrap_or(t.syntax.variable)))
                .child(env)
                .child(Icon::ChevronDown.draw(size - 2., t.muted)),
            )
            .child(self.icon_button(Icon::Eye, "Quick look: the variables and their values", cx, |this, event, _, _| {
                let at = gpui::point(event.position.x, event.position.y + px(16.));
                this.toggle_overlay(overlays::Overlay::QuickLook(at));
            }))
            .child(div().flex_1())
            .child(self.icon_button(Icon::Cookie, "Cookies", cx, |this, _, _, _| this.toggle_overlay(overlays::Overlay::Cookies)))
            .child(self.icon_button(Icon::Keyboard, "Keyboard shortcuts  Ctrl-/", cx, |this, _, _, _| {
                this.toggle_overlay(overlays::Overlay::Shortcuts)
            }))
            .child(self.icon_button(Icon::Command, "All commands  Ctrl-Shift-P", cx, |this, _, _, _| this.open_palette()))
            .child(self.icon_button(mode_icon, mode_tip, cx, |this, _, window, _| {
                // System → Light → Dark → System.
                this.settings.theme_mode = match this.settings.theme_mode {
                    ThemeMode::System => ThemeMode::Light,
                    ThemeMode::Light => ThemeMode::Dark,
                    ThemeMode::Dark => ThemeMode::System,
                };
                this.apply_theme(window.appearance());
                this.save_settings();
            }))
            .child(self.icon_button(Icon::Settings, settings_tip, cx, |this, _, _, _| this.settings_row = Some(0)))
    }

    /// `[POST ▾]  url…  [Send] [Save]`.
    pub(super) fn render_request_bar(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let size = self.settings.ui_font_size;
        let line_height = self.line_height();
        let url_focused = self.pane == Pane::Url;
        let dirty = self.is_dirty();
        let sending = self.is_active_sending() || self.chain.is_some();
        let method = self.method.clone();
        let method_color = t.method_color(&method);

        let bar_h = line_height + 8.;
        let send = if sending {
            self.labeled(Icon::X, "Cancel", Style::Plain, cx, |this, _, _, _| {
                this.cancel_send();
                this.cancel_chain();
            })
            .h(px(bar_h))
        } else {
            self.labeled(Icon::Send, "Send", Style::Primary, cx, |this, _, _, cx| this.send(cx)).h(px(bar_h))
        };
        let save = self
            .icon_button_colored(
                Icon::Save,
                if dirty { "Save changes  Ctrl-S" } else { "Saved  (Ctrl-S)" },
                if dirty { t.warning } else { t.muted },
                cx,
                |this, _, window, cx| this.run_command("w", window, cx),
            )
            .h(px(bar_h))
            .relative()
            .when(dirty, |d| d.child(div().absolute().top(px(3.)).right(px(2.)).size(px(6.)).rounded_full().bg(rgb(t.warning))));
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
                self.clickable(Style::Plain, cx, |this, event, _, _| {
                    let at = gpui::point(event.position.x, event.position.y + px(14.));
                    this.open_method_menu(at);
                })
                .h(px(bar_h))
                .min_w(px(86.))
                .justify_between()
                .font_weight(FontWeight::SEMIBOLD)
                .bg(gpui::rgba((method_color << 8) | 0x20))
                .text_color(rgb(method_color))
                .child(method.clone())
                .child(Icon::ChevronDown.draw(size - 2., t.muted)),
            )
            .child({
                let empty = self.url.editor.buffer.line_count() == 1 && self.url.editor.buffer.line(0).is_empty();
                div()
                    .relative()
                    .flex_1()
                    .min_w(px(0.))
                    .h(px(bar_h))
                    .flex()
                    .items_center()
                    .rounded(px(5.))
                    .border_1()
                    .border_color(rgb(if url_focused { t.accent } else { t.strong_border }))
                    .bg(rgb(t.bg))
                    .when(url_focused, |d| d.shadow(t.hard_shadow(2.)))
                    .child(div().size_full().child(self.render_text_area(Pane::Url, &self.url, cx)))
                    .when(empty, |d| {
                        d.child(
                            div()
                                .absolute()
                                .left(px(12.))
                                .top_0()
                                .bottom_0()
                                .flex()
                                .items_center()
                                .text_color(rgb(t.muted))
                                .opacity(0.75)
                                .child("https://…  or paste a curl command"),
                        )
                    })
            })
            .when(self.current.is_none(), |d| {
                d.child(self.icon_button(
                    Icon::CircleDashed,
                    "Not saved yet: click (or Ctrl-S) to name and save it",
                    cx,
                    |this, _, window, cx| this.run_command("w", window, cx),
                ))
            })
            .child(send)
            .child(save)
    }

    /// Right of the response tabs: the status, samples dropdown, raw/pretty,
    /// copy / sample / save / curl / wrap.
    pub(super) fn render_response_actions(&self, status: Div, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let size = self.settings.ui_font_size;
        let has_response =
            self.last.is_some() || self.response.editor.buffer.line_count() > 1 || !self.response.editor.buffer.line(0).is_empty();
        let can_toggle_raw = self.last.as_ref().and_then(|l| l.response.bytes()).is_some_and(|b| {
            let ct = self.last.as_ref().map_or("", |l| l.response.content_type());
            pretty::detect(ct, b) != BodyKind::Binary
        });
        let sample_count = self.current.as_deref().and_then(|id| self.workspace.request(id)).map_or(0, |e| e.file.samples.len());
        let wrap_color = if self.settings.wrap { t.accent } else { t.muted };
        let raw_color = if self.response_raw { t.accent } else { t.muted };
        div()
            .flex()
            .items_center()
            .gap(px(2.))
            .min_w(px(0.))
            .child(div().min_w(px(0.)).truncate().pr(px(6.)).child(status))
            .when(sample_count > 0, |d| {
                d.child(
                    self.clickable(Style::Plain, cx, |this, event, _, _| {
                        let at = gpui::point(event.position.x, event.position.y + px(14.));
                        this.open_samples_menu(at);
                    })
                    .px(px(6.))
                    .py(px(1.))
                    .text_size(px(size - 1.5))
                    .text_color(rgb(t.fg))
                    .child(format!("Samples {sample_count}"))
                    .child(Icon::ChevronDown.draw(size - 3., t.muted)),
                )
            })
            .when(can_toggle_raw, |d| {
                d.child(self.icon_button_colored(
                    Icon::FileText,
                    if self.response_raw { "Showing raw response: click for pretty" } else { "Show raw response" },
                    raw_color,
                    cx,
                    |this, _, _, _| this.toggle_response_raw(),
                ))
            })
            .when(has_response, |d| {
                d.child(self.icon_button(Icon::Copy, "Copy the response", cx, |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(this.response.text()));
                    this.info("Copied the response");
                }))
                .child(
                    self.icon_button(Icon::Bookmark, "Keep as a sample", cx, |this, _, window, cx| this.run_command("sample", window, cx)),
                )
                .child(
                    self.icon_button(Icon::Download, "Save to a file…", cx, |this, _, _, cx| {
                        this.browse(dialogs::Browse::SaveResponse, cx)
                    }),
                )
            })
            .child(self.icon_button(Icon::Terminal, "Copy as curl", cx, |this, _, _, cx| this.copy_curl(cx)))
            .child(self.icon_button_colored(
                Icon::Wrap,
                if self.settings.wrap { "Wrapping long lines: click to stop" } else { "Wrap long lines" },
                wrap_color,
                cx,
                |this, _, window, cx| this.run_command("wrap", window, cx),
            ))
    }
}
