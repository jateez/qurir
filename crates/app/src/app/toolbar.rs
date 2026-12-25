//! The clickable parts: top bar (sidebar toggle, workspace, environment, theme, settings),
//! the unified Bruno-style request URL bar (method / URL / Send / Save), and the response
//! utility toolbar. Every button maps directly to a key or `:` command.

use super::*;
use gpui::{ElementId, FontWeight, Stateful};

/// What a button looks like.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Style {
    /// Outlined, quiet.
    Plain,
    /// Filled with the accent colour (Send / Save).
    Primary,
    /// No border, for icon-like actions in a bar.
    Flat,
}

pub(super) const TOP_BAR_HEIGHT: f32 = 40.;
pub(super) const RESPONSE_TOOLBAR_HEIGHT: f32 = 32.;

/// The little label that appears when you hover an icon.
pub(super) struct Tip {
    text: SharedString,
    font: SharedString,
    fg: u32,
    bg: u32,
    border: u32,
    shadow: Vec<gpui::BoxShadow>,
}

impl Tip {
    pub(super) fn new(text: SharedString, font: SharedString, fg: u32, bg: u32, border: u32, shadow: Vec<gpui::BoxShadow>) -> Self {
        Self { text, font, fg, bg, border, shadow }
    }
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .font_family(self.font.clone())
            .text_size(px(12.))
            .px(px(9.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(rgb(self.bg))
            .border_1()
            .border_color(rgb(self.border))
            .text_color(rgb(self.fg))
            .shadow(self.shadow.clone())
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
            div().flex().flex_shrink_0().items_center().gap(px(6.)).px(px(10.)).py(px(4.)).rounded(px(6.)).cursor_pointer().on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.menu = None;
                    on_click(this, event, window, cx);
                    cx.notify();
                }),
            );
        match style {
            Style::Primary => base.bg(rgb(t.accent)).text_color(rgb(t.bg)).font_weight(FontWeight::SEMIBOLD).hover(|d| d.opacity(0.88)),
            Style::Plain => base
                .border_1()
                .border_color(rgb(t.strong_border))
                .bg(rgb(t.bg))
                .text_color(rgb(t.fg))
                .font_weight(FontWeight::MEDIUM)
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
        let (font, fg, bg, border, shadow) = (self.ui_font.clone(), t.fg, t.surface, t.strong_border, t.popover_shadow());
        let size = self.settings.ui_font_size + 1.5;
        self.clickable(Style::Flat, cx, on_click)
            .px(px(6.))
            .py(px(5.))
            .child(icon.draw(size, color))
            .id(ElementId::Name(tip.clone()))
            .tooltip(move |_, cx| cx.new(|_| Tip::new(tip.clone(), font.clone(), fg, bg, border, shadow.clone())).into())
    }

    /// Clean Bruno-style top bar: sidebar toggle & workspace on the left;
    /// environment switcher, quick look, cookies, commands, theme, and settings on the right.
    pub(super) fn render_top_bar(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let size = self.settings.ui_font_size;
        let workspace = self.workspace.name();
        let workspace = if workspace.is_empty() { "Open workspace".to_string() } else { workspace };
        let env = self.environment.clone().unwrap_or_else(|| "No environment".into());
        let (mode_icon, mode_tip) = match self.settings.theme_mode {
            ThemeMode::Dark => (Icon::Moon, "Dark theme · click for system"),
            ThemeMode::Light => (Icon::Sun, "Light theme · click for dark"),
            ThemeMode::System => (Icon::Monitor, "System theme · click for light"),
        };
        let sidebar_tip = if self.sidebar_open {
            if self.settings.vim {
                "Hide sidebar  Space e"
            } else {
                "Hide sidebar  Ctrl-B"
            }
        } else if self.settings.vim {
            "Show sidebar  Space e"
        } else {
            "Show sidebar  Ctrl-B"
        };
        let settings_tip = if self.settings.vim { "Settings  Space ," } else { "Settings  Ctrl-," };
        let env_color = self.env_color();
        div()
            .h(px(TOP_BAR_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .bg(rgb(t.panel))
            .border_b_1()
            .border_color(rgb(t.border))
            .child(self.icon_button_colored(
                Icon::PanelLeft,
                sidebar_tip,
                if self.sidebar_open { t.fg } else { t.muted },
                cx,
                |this, _, _, _| this.sidebar_open = !this.sidebar_open,
            ))
            .child(
                self.clickable(Style::Flat, cx, |this, event, _, _| {
                    let at = gpui::point(event.position.x, event.position.y + px(16.));
                    this.open_workspace_menu(at);
                })
                .h(px(28.))
                .max_w(px(240.))
                .border_1()
                .border_color(rgb(t.border))
                .bg(rgb(t.bg))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(t.fg))
                .child(Icon::Folder.draw(size, t.muted))
                .child(div().min_w(px(0.)).truncate().child(workspace))
                .child(Icon::ChevronDown.draw(size - 2., t.muted)),
            )
            .child(div().flex_1().min_w(px(8.)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        self.clickable(Style::Flat, cx, |this, event, _, _| {
                            let at = gpui::point(event.position.x, event.position.y + px(16.));
                            this.open_env_menu(at);
                        })
                        .h(px(28.))
                        .max_w(px(190.))
                        .border_1()
                        .border_color(rgb(env_color.unwrap_or(t.border)))
                        .bg(rgb(t.bg))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(env_color.unwrap_or(t.fg)))
                        .when_some(env_color, |d, c| d.bg(gpui::rgba((c << 8) | 0x1E)))
                        .when_some(env_color, |d, c| d.child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(rgb(c))))
                        .when(env_color.is_none(), |d| d.child(Icon::Layers.draw(size - 1., t.muted)))
                        .child(div().min_w(px(0.)).truncate().child(env))
                        .child(Icon::ChevronDown.draw(size - 2., t.muted)),
                    )
                    .child(self.icon_button(Icon::Eye, "Quick look: environment variables", cx, |this, event, _, _| {
                        let at = gpui::point(event.position.x, event.position.y + px(16.));
                        this.toggle_overlay(overlays::Overlay::QuickLook(at));
                    })),
            )
            .child(div().w(px(1.)).h(px(16.)).mx(px(2.)).bg(rgb(t.border)))
            .child(self.icon_button(Icon::Cookie, "Cookies", cx, |this, _, _, _| this.toggle_overlay(overlays::Overlay::Cookies)))
            .child(self.icon_button(Icon::Command, "Command palette  Ctrl-Shift-P", cx, |this, _, _, _| this.open_palette()))
            .child(self.icon_button(Icon::Keyboard, "Keyboard shortcuts  Ctrl-/", cx, |this, _, _, _| {
                this.toggle_overlay(overlays::Overlay::Shortcuts)
            }))
            .child(self.icon_button(mode_icon, mode_tip, cx, |this, _, window, _| {
                this.settings.theme_mode = match this.settings.theme_mode {
                    ThemeMode::System => ThemeMode::Light,
                    ThemeMode::Light => ThemeMode::Dark,
                    ThemeMode::Dark => ThemeMode::System,
                };
                this.apply_theme(window.appearance());
                this.save_settings();
            }))
            .child(
                self.labeled(Icon::Settings, "Settings", Style::Plain, cx, |this, _, _, _| this.settings_row = Some(0))
                    .h(px(28.))
                    .px(px(10.))
                    .border_color(rgb(t.border))
                    .id(ElementId::Name(SharedString::from(settings_tip))),
            )
    }

    pub(super) fn request_bar_height(&self) -> f32 {
        (self.line_height() + 16.).max(38.)
    }

    /// Unified Bruno-style request bar: `[ POST ▾ | https://api.example.com ] [ Send ] [ Save ]`.
    pub(super) fn render_request_bar(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let size = self.settings.ui_font_size;
        let line_height = self.line_height();
        let url_focused = self.pane == Pane::Url;
        let dirty = self.is_dirty() || self.current.is_none();
        let sending = self.is_active_sending() || self.chain.is_some();
        let method = self.method.clone();
        let method_color = t.method_color(&method);

        let bar_h = self.request_bar_height();
        let send = if sending {
            self.labeled(Icon::X, "Cancel", Style::Plain, cx, |this, _, _, _| {
                this.cancel_send();
                this.cancel_chain();
            })
            .h(px(bar_h))
            .px(px(14.))
            .rounded(px(8.))
            .border_color(rgb(t.error))
            .text_color(rgb(t.error))
            .bg(gpui::rgba((t.error << 8) | 0x18))
        } else {
            self.labeled(Icon::Send, "Send", Style::Primary, cx, |this, _, _, cx| this.send(cx)).h(px(bar_h)).px(px(16.)).rounded(px(8.))
        };
        let save_tip = if self.current.is_none() {
            "Unsaved request · click (or Ctrl-S) to save"
        } else if self.is_dirty() {
            "Save changes  Ctrl-S"
        } else {
            "Saved  (Ctrl-S)"
        };
        let save = self
            .icon_button_colored(Icon::Save, save_tip, if dirty { t.fg } else { t.muted }, cx, |this, _, window, cx| {
                this.run_command("w", window, cx)
            })
            .h(px(bar_h))
            .w(px(bar_h))
            .justify_center()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(if dirty { t.strong_border } else { t.border }))
            .bg(rgb(t.bg))
            .relative()
            .when(dirty, |d| d.child(div().absolute().top(px(6.)).right(px(6.)).size(px(6.)).rounded_full().bg(rgb(t.warning))));

        let empty = self.url.editor.buffer.line_count() == 1 && self.url.editor.buffer.line(0).is_empty();
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            .bg(rgb(t.bg))
            .border_b_1()
            .border_color(rgb(t.border))
            .child(
                // Unified compound Method + URL pill
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .h(px(bar_h))
                    .flex()
                    .items_center()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(if url_focused { t.focus_ring } else { t.strong_border }))
                    .bg(rgb(t.panel))
                    .overflow_hidden()
                    .child(
                        self.clickable(Style::Flat, cx, |this, event, _, _| {
                            let at = gpui::point(event.position.x, event.position.y + px(16.));
                            this.open_method_menu(at);
                        })
                        .h_full()
                        .min_w(px(88.))
                        .px(px(12.))
                        .rounded(px(0.))
                        .justify_between()
                        .border_r_1()
                        .border_color(rgb(t.border))
                        .font_family(self.editor_font.clone())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(size - 0.5))
                        .text_color(rgb(method_color))
                        .child(method.clone())
                        .child(Icon::ChevronDown.draw(size - 2., t.muted)),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w(px(0.))
                            .h_full()
                            .bg(rgb(t.bg))
                            .flex()
                            .items_center()
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                    this.move_pane(Pane::Url);
                                    cx.notify();
                                }),
                            )
                            .child(div().w_full().h(px(line_height)).flex().child(self.render_text_area(Pane::Url, &self.url, cx)))
                            .when(empty && !url_focused, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .left(px(12.))
                                        .top_0()
                                        .bottom_0()
                                        .flex()
                                        .items_center()
                                        .text_color(rgb(t.muted))
                                        .opacity(0.65)
                                        .child("https://api.example.com  or paste a cURL command"),
                                )
                            }),
                    ),
            )
            .child(send)
            .child(save)
    }

    /// Compact utility bar under the response tabs: Pretty/Raw, Wrap, Samples, Copy, Save, cURL.
    pub(super) fn render_response_toolbar(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let size = self.settings.ui_font_size;
        let has_response =
            self.last.is_some() || self.response.editor.buffer.line_count() > 1 || !self.response.editor.buffer.line(0).is_empty();
        let can_toggle_raw = self.last.as_ref().and_then(|l| l.response.bytes()).is_some_and(|b| {
            let ct = self.last.as_ref().map_or("", |l| l.response.content_type());
            pretty::detect(ct, b) != BodyKind::Binary
        });
        let sample_count = self.current.as_deref().and_then(|id| self.workspace.request(id)).map_or(0, |e| e.file.samples.len());
        let seg = |label: &'static str, active: bool, on_click: fn(&mut Self)| {
            div()
                .px(px(8.))
                .py(px(2.))
                .rounded(px(4.))
                .text_size(px(size - 2.))
                .cursor_pointer()
                .when(active, |d| d.bg(rgb(t.surface)).text_color(rgb(t.fg)).font_weight(FontWeight::MEDIUM))
                .when(!active, |d| d.text_color(rgb(t.muted)).hover(|d| d.text_color(rgb(t.fg))))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        on_click(this);
                        cx.notify();
                    }),
                )
                .child(label)
        };
        div()
            .h(px(RESPONSE_TOOLBAR_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .bg(rgb(t.panel))
            .border_b_1()
            .border_color(rgb(t.border))
            .when(can_toggle_raw, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .p(px(2.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgb(t.border))
                        .bg(rgb(t.bg))
                        .child(seg("Pretty", !self.response_raw, |this| {
                            if this.response_raw {
                                this.toggle_response_raw();
                            }
                        }))
                        .child(seg("Raw", self.response_raw, |this| {
                            if !this.response_raw {
                                this.toggle_response_raw();
                            }
                        })),
                )
            })
            .when(sample_count > 0, |d| {
                d.child(
                    self.clickable(Style::Plain, cx, |this, event, _, _| {
                        let at = gpui::point(event.position.x, event.position.y + px(14.));
                        this.open_samples_menu(at);
                    })
                    .px(px(8.))
                    .py(px(2.))
                    .text_size(px(size - 2.))
                    .child(format!("Samples ({sample_count})"))
                    .child(Icon::ChevronDown.draw(size - 3., t.muted)),
                )
            })
            .child(div().flex_1())
            .when(has_response, |d| {
                d.child(self.icon_button(Icon::Copy, "Copy response body", cx, |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(this.response.text()));
                    this.info("Copied response");
                }))
                .child(self.icon_button(Icon::Bookmark, "Save as sample", cx, |this, _, window, cx| this.run_command("sample", window, cx)))
                .child(self.icon_button(Icon::Download, "Save response to file…", cx, |this, _, _, cx| {
                    this.browse(dialogs::Browse::SaveResponse, cx)
                }))
            })
            .child(self.icon_button(Icon::Terminal, "Copy as cURL", cx, |this, _, _, cx| this.copy_curl(cx)))
            .child(self.icon_button_colored(
                Icon::Wrap,
                if self.settings.wrap { "Line wrap: on" } else { "Line wrap: off" },
                if self.settings.wrap { t.focus_ring } else { t.muted },
                cx,
                |this, _, window, cx| this.run_command("wrap", window, cx),
            ))
    }
}
