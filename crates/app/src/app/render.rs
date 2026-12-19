//! Drawing the window. Only reads state; keys and commands change it.

use super::*;

impl Qurir {
    pub(super) fn line_height(&self) -> f32 {
        (self.settings.editor_font_size * 1.45).round()
    }

    pub(super) fn look(&self, pane: Pane, focused: bool) -> Look<'_> {
        Look {
            theme: &self.theme,
            font: self.editor_font.clone(),
            font_size: self.settings.editor_font_size,
            line_height: self.line_height(),
            focused,
            cursor_on: self.cursor_on,
            relative_numbers: self.settings.relative_line_numbers,
            flash: self.flash.filter(|(p, ..)| *p == pane).map(|(_, s, e)| (s, e)),
        }
    }

    pub(super) fn render_sidebar(&mut self, rows_fit: usize, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let focused = self.pane == Pane::Sidebar;
        // Keep the selection on screen.
        if self.sidebar_index < self.sidebar_top {
            self.sidebar_top = self.sidebar_index;
        } else if self.sidebar_index >= self.sidebar_top + rows_fit {
            self.sidebar_top = self.sidebar_index + 1 - rows_fit;
        }

        let mut rows: Vec<Div> = Vec::new();
        let mut folder = None;
        for (i, r) in self.workspace.requests.iter().enumerate().skip(self.sidebar_top).take(rows_fit) {
            if folder != Some(r.folder()) {
                folder = Some(r.folder());
                if !r.folder().is_empty() {
                    rows.push(div().px(px(10.)).pt(px(6.)).text_color(rgb(t.muted)).child(r.folder().to_string()));
                }
            }
            let selected = i == self.sidebar_index;
            let open = self.current.as_deref() == Some(r.id.as_str());
            let http = r.file.http.as_ref();
            let method = http.map_or("GET", |h| h.method.as_str());
            let dirty = (open && self.is_dirty()) || self.drafts.contains_key(&r.id);
            let id = r.id.clone();
            rows.push(
                div()
                    .flex()
                    .gap(px(8.))
                    .px(px(10.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(t.surface)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            this.sidebar_index = i;
                            this.open_request(Some(id.clone()));
                            this.move_pane(Pane::Url);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .when(selected && focused, |d| d.bg(rgb(t.selection)))
                    .when(selected && !focused, |d| d.bg(rgb(t.surface)))
                    .child(div().w(px(46.)).flex_shrink_0().text_color(rgb(t.method_color(method))).child(short_method(method)))
                    .child(div().flex_1().truncate().text_color(rgb(if open { t.fg } else { t.muted })).child(r.name().to_string()))
                    .when(dirty, |d| d.child(div().text_color(rgb(t.warning)).child("●"))),
            );
        }
        let title = self.workspace.name();
        div()
            .w(px(SIDEBAR_WIDTH))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(t.panel))
            .border_r_1()
            .border_color(rgb(if focused { t.accent } else { t.border }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.move_pane(Pane::Sidebar);
                    cx.notify();
                }),
            )
            .child(
                div()
                    .px(px(10.))
                    .py(px(6.))
                    .flex()
                    .flex_col()
                    .child(div().truncate().text_color(rgb(t.fg)).child(if title.is_empty() { "No workspace".to_string() } else { title }))
                    .when(self.workspace.requests.is_empty(), |d| {
                        d.child(div().text_color(rgb(t.muted)).child(":open <folder>"))
                            .child(div().text_color(rgb(t.muted)).child(":import <postman.json>"))
                    }),
            )
            .child(div().flex().flex_col().overflow_hidden().children(rows))
    }

    pub(super) fn render_text_area(&self, pane: Pane, text: &TextPane, cx: &mut Context<Self>) -> Div {
        let focused = self.pane == pane && self.picker.is_none() && self.command.is_none();
        let line_height = self.line_height();
        div()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .px(px(8.))
            .py(px(4.))
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.move_pane(pane);
                    this.click_text(pane, event.position, event.click_count, cx);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left) && this.pane == pane {
                    let (rt, st) = (this.request_tab, this.response_tab);
                    let Some(p) = this.text_pane_mut(pane, rt, st) else { return };
                    if let Some(pos) = p.position_at(event.position) {
                        if pos != p.editor.cursor() {
                            p.editor.drag_to(pos);
                            cx.notify();
                        }
                    }
                }
            }))
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                let delta = event.delta.pixel_delta(px(line_height));
                let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
                let (rt, st) = (this.request_tab, this.response_tab);
                let Some(p) = this.text_pane_mut(pane, rt, st) else { return };
                // Shift+wheel or a sideways swipe scrolls long lines.
                if event.modifiers.shift || dx.abs() > dy.abs() {
                    let amount = if event.modifiers.shift && dx == 0. { dy } else { dx };
                    let cols = (-amount / (line_height * 0.5)).round() as isize;
                    if cols != 0 {
                        p.editor.scroll_cols(cols);
                        cx.notify();
                    }
                } else {
                    let lines = (-dy / line_height).round() as isize;
                    if lines != 0 {
                        p.editor.scroll_by(lines);
                        cx.notify();
                    }
                }
            }))
            .child(text.render(&self.look(pane, focused)))
    }

    /// Tabs under `pane`; clicking one switches to it.
    pub(super) fn render_tabs(&self, pane: Pane, labels: &[&str], active: usize, right: Option<Div>, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let focused = self.pane == pane;
        div()
            .flex()
            .items_center()
            .gap(px(14.))
            .px(px(10.))
            .h(px(30.))
            .border_b_1()
            .border_color(rgb(t.border))
            .children(labels.iter().enumerate().map(|(i, label)| {
                let on = i == active;
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .border_b_2()
                    .border_color(rgb(if on && focused {
                        t.accent
                    } else if on {
                        t.muted
                    } else {
                        t.bg
                    }))
                    .text_color(rgb(if on { t.fg } else { t.muted }))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            this.pick_tab(pane, i);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .child(label.to_string())
            }))
            .child(div().flex_1())
            .children(right)
    }

    /// The body type at the right of the request tabs; clicking it opens
    /// `:body ` to change it.
    fn render_body_type(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let name = self.body_type_name();
        let hint = if name == "multipart" { "  ·  name=@file uploads" } else { "" };
        div()
            .text_color(rgb(t.muted))
            .cursor_pointer()
            .hover(|d| d.text_color(rgb(t.fg)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.open_command_line("body ");
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(format!("{name}{hint}"))
    }

    /// What to press, shown in the empty response pane until the first send.
    fn render_hints(&self) -> Div {
        const HINTS: &[(&str, &str)] = &[
            ("Ctrl-Enter", "send"),
            ("␣ff", "find a request"),
            ("␣fa", "search all workspaces"),
            ("␣fe", "switch environment"),
            ("Ctrl-h/j/k/l", "move between panes"),
            ("Tab", "next tab"),
            (":", "commands  (Tab completes)"),
            ("␣,", "settings"),
            (":help", "everything else"),
        ];
        let t = &self.theme;
        div().absolute().inset_0().flex().items_center().justify_center().child(div().flex().flex_col().gap(px(4.)).children(
            HINTS.iter().map(|(keys, what)| {
                div()
                    .flex()
                    .gap(px(14.))
                    .child(div().w(px(120.)).flex().justify_end().text_color(rgb(t.accent)).child(*keys))
                    .child(div().text_color(rgb(t.muted)).child(*what))
            }),
        ))
    }

    /// Tab's choices in one row, the selected one highlighted; a command's
    /// description shows on the right.
    fn render_command_menu(&self, menu: &crate::cmdline::Menu) -> Div {
        const SHOWN: usize = 10;
        let t = &self.theme;
        let selected = menu.selected.unwrap_or(0);
        let first = selected.saturating_sub(SHOWN / 2).min(menu.items.len().saturating_sub(SHOWN));
        let items = menu.items.iter().enumerate().skip(first).take(SHOWN).map(|(i, item)| {
            let on = menu.selected == Some(i);
            div()
                .px(px(6.))
                .rounded(px(3.))
                .when(on, |d| d.bg(rgb(t.selection)))
                .text_color(rgb(if on { t.fg } else { t.muted }))
                .child(menu_label(item).to_string())
        });
        let description = menu
            .selected
            .and_then(|i| super::commands::COMMANDS.iter().find(|(name, _)| *name == menu.items[i]))
            .map(|(_, what)| div().text_color(rgb(t.muted)).truncate().child(what.to_string()));
        div()
            .h(px(26.))
            .px(px(6.))
            .flex()
            .items_center()
            .gap(px(2.))
            .bg(rgb(t.panel))
            .border_t_1()
            .border_color(rgb(t.border))
            .children(items)
            .child(div().flex_1())
            .children(description)
            .child(div().pl(px(8.)).text_color(rgb(t.muted)).child(format!("{}/{}", selected + 1, menu.items.len())))
    }

    pub(super) fn render_status(&self) -> Div {
        let t = &self.theme;
        let bar = div().h(px(26.)).px(px(10.)).flex().items_center().gap(px(12.)).bg(rgb(t.panel)).border_t_1().border_color(rgb(t.border));

        if let Some(command) = &self.command {
            let (before, after) = command.split();
            let line = div()
                .flex()
                .items_center()
                .text_color(rgb(t.fg))
                .child(format!(":{before}"))
                .child(div().w(px(2.)).h(px(16.)).bg(rgb(t.cursor)))
                .child(after.to_string());
            let bar = bar.gap(px(0.)).child(line);
            return match command.menu() {
                Some(menu) => div().flex().flex_col().child(self.render_command_menu(menu)).child(bar),
                None => bar,
            };
        }

        let (pane, rt, st) = (self.pane, self.request_tab, self.response_tab);
        let editor = match (pane, rt, st) {
            (Pane::Url, ..) => Some(&self.url.editor),
            (Pane::Request, RequestTab::Body, _) => Some(&self.body.editor),
            (Pane::Request, RequestTab::Headers, _) => Some(&self.headers.editor),
            (Pane::Request, RequestTab::Params, _) => Some(&self.params.editor),
            (Pane::Response, _, ResponseTab::Body) => Some(&self.response.editor),
            (Pane::Response, _, ResponseTab::Headers) => Some(&self.response_headers.editor),
            (Pane::Sidebar, ..) => None,
        };
        let (mode_name, mode_color) = match editor.map(|e| e.mode()) {
            Some(Mode::Insert) => ("INSERT", t.success),
            Some(Mode::Visual) => ("VISUAL", t.syntax.literal),
            Some(Mode::VisualLine) => ("V-LINE", t.syntax.literal),
            Some(Mode::Search { .. }) => ("SEARCH", t.warning),
            Some(Mode::Normal) => ("NORMAL", t.accent),
            None => ("LIST", t.accent),
        };

        let middle: Div = if let Some(keys) = &self.leader {
            let hints = LEADER
                .iter()
                .filter(|(k, _)| k.starts_with(keys.as_str()))
                .map(|(k, label)| format!("{} {label}", &k[keys.len()..]))
                .collect::<Vec<_>>()
                .join("   ");
            div().text_color(rgb(t.fg)).child(format!("␣{keys}   {hints}"))
        } else if let Some(e) = editor.filter(|e| matches!(e.mode(), Mode::Search { .. })) {
            let prefix = if e.mode() == (Mode::Search { forward: true }) { "/" } else { "?" };
            div().text_color(rgb(t.fg)).child(format!("{prefix}{}", e.search_input()))
        } else {
            match &self.note {
                Some(Note::Error(msg)) => div().text_color(rgb(t.error)).truncate().child(msg.clone()),
                Some(Note::Info(msg)) => div().text_color(rgb(t.muted)).truncate().child(msg.clone()),
                None => div(),
            }
        };

        let pending = editor.map(|e| e.pending_keys()).unwrap_or_default();
        let recording = editor.and_then(|e| e.recording()).map(|r| format!("recording @{r}"));
        let env_name = self.environment.clone().unwrap_or_else(|| "no env".into());

        bar.child(div().px(px(6.)).bg(rgb(mode_color)).text_color(rgb(t.bg)).child(mode_name))
            .child(div().flex_1().min_w(px(0.)).overflow_hidden().child(middle))
            .children(recording.map(|r| div().text_color(rgb(t.error)).child(r)))
            .when(!pending.is_empty(), |d| d.child(div().text_color(rgb(t.muted)).child(pending)))
            .when(!self.trusted && self.has_scripts, |d| d.child(div().text_color(rgb(t.warning)).child("scripts off")))
            .child(div().text_color(rgb(t.syntax.variable)).child(env_name))
    }

    pub(super) fn render_picker(&self) -> Option<Div> {
        let picker = self.picker.as_ref()?;
        let t = &self.theme;
        let rows = picker.visible().map(|(item, selected, hits)| {
            // Matched letters in the accent colour, like Postman and Telescope.
            let highlights: Vec<_> = item
                .label
                .char_indices()
                .enumerate()
                .filter(|(n, _)| hits.binary_search(n).is_ok())
                .map(|(_, (byte, ch))| {
                    (byte..byte + ch.len_utf8(), HighlightStyle { color: Some(rgb(t.accent).into()), ..Default::default() })
                })
                .collect();
            let label = StyledText::new(item.label.clone()).with_highlights(highlights);
            div()
                .flex()
                .gap(px(12.))
                .px(px(10.))
                .py(px(2.))
                .when(selected, |d| d.bg(rgb(t.selection)))
                .child(div().flex_shrink_0().max_w(px(330.)).truncate().text_color(rgb(if selected { t.fg } else { t.muted })).child(label))
                .child(div().flex_1().min_w(px(0.)).truncate().text_color(rgb(t.muted)).child(item.detail.clone()))
        });
        Some(
            div().absolute().top(px(70.)).left_0().right_0().flex().justify_center().child(
                div()
                    .w(px(620.))
                    .bg(rgb(t.surface))
                    .border_1()
                    .border_color(rgb(t.accent))
                    .rounded(px(6.))
                    .shadow_lg()
                    .py(px(6.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .px(px(10.))
                            .pb(px(6.))
                            .mb(px(4.))
                            .border_b_1()
                            .border_color(rgb(t.border))
                            .child(div().text_color(rgb(t.accent)).child(format!("{}  ", picker.kind.title())))
                            .child(div().text_color(rgb(t.fg)).child(format!("› {}", picker.query)))
                            .child(div().w(px(2.)).h(px(16.)).bg(rgb(t.cursor)))
                            .child(div().flex_1())
                            .child(div().text_color(rgb(t.muted)).child(picker.match_count().to_string())),
                    )
                    .children(rows),
            ),
        )
    }
}

impl Render for Qurir {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let line_height = self.line_height();
        let height = f32::from(window.viewport_size().height);
        // URL bar, tab bar and status bar, plus padding.
        let pane_lines = ((height - (line_height + 18.) - 30. - 26. - 12.) / line_height).floor().max(1.) as usize;
        let width = f32::from(window.viewport_size().width);
        let right = width - if self.sidebar_open { SIDEBAR_WIDTH } else { 0. };
        let half = right / 2. - 18.;
        let font_size = self.settings.editor_font_size;
        for p in [&mut self.body, &mut self.headers, &mut self.params, &mut self.response, &mut self.response_headers] {
            p.fit(half, pane_lines, font_size);
        }
        self.url.fit(right - 240., 1, font_size);
        let sidebar_rows = ((height - 26. - 34.) / (self.settings.ui_font_size * 1.5)).floor().max(1.) as usize;

        let t = self.theme.clone();
        let sidebar = self.sidebar_open.then(|| self.render_sidebar(sidebar_rows, cx));

        let request_area = match self.request_tab {
            RequestTab::Body => self.render_text_area(Pane::Request, &self.body, cx),
            RequestTab::Headers => self.render_text_area(Pane::Request, &self.headers, cx),
            RequestTab::Params => self.render_text_area(Pane::Request, &self.params, cx),
        };
        let nothing_yet = self.last.is_none()
            && self.chain.is_none()
            && self.response.editor.buffer.line_count() == 1
            && self.response.editor.buffer.line(0).is_empty();
        let response_area = match self.response_tab {
            ResponseTab::Body if nothing_yet => self.render_text_area(Pane::Response, &self.response, cx).child(self.render_hints()),
            ResponseTab::Body => self.render_text_area(Pane::Response, &self.response, cx),
            ResponseTab::Headers => self.render_text_area(Pane::Response, &self.response_headers, cx),
        };

        let status = match (&self.send_started, &self.status_line) {
            (Some(started), _) => {
                div().text_color(rgb(t.muted)).child(format!("Sending… {:.1}s  ·  Esc to cancel", started.elapsed().as_secs_f32()))
            }
            (None, Some((code, line))) => div().text_color(rgb(t.status_color(*code))).child(line.clone()),
            (None, None) => div().text_color(rgb(t.muted)).child("Ctrl-Enter to send"),
        };

        let request_tab = match self.request_tab {
            RequestTab::Body => 0,
            RequestTab::Headers => 1,
            RequestTab::Params => 2,
        };
        let response_tab = match self.response_tab {
            ResponseTab::Body => 0,
            ResponseTab::Headers => 1,
        };
        let url_focused = self.pane == Pane::Url;
        let dirty = self.is_dirty();
        let title = self.current.clone().unwrap_or_else(|| "scratch".into());

        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(t.bg))
            .text_color(rgb(t.fg))
            .font_family(self.ui_font.clone())
            .text_size(px(self.settings.ui_font_size))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                div().flex_1().min_h(px(0.)).flex().children(sidebar).child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .px(px(10.))
                                .py(px(6.))
                                .border_b_1()
                                .border_color(rgb(if url_focused { t.accent } else { t.border }))
                                .child(div().flex_1().min_w(px(0.)).h(px(line_height)).child(self.render_text_area(
                                    Pane::Url,
                                    &self.url,
                                    cx,
                                )))
                                .child(div().text_color(rgb(t.muted)).child(format!("{title}{}", if dirty { " ●" } else { "" }))),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_h(px(0.))
                                .flex()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .flex()
                                        .flex_col()
                                        .border_r_1()
                                        .border_color(rgb(t.border))
                                        .child(self.render_tabs(
                                            Pane::Request,
                                            &["Body", "Headers", "Params"],
                                            request_tab,
                                            Some(self.render_body_type(cx)),
                                            cx,
                                        ))
                                        .child(request_area),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .flex()
                                        .flex_col()
                                        .child(self.render_tabs(Pane::Response, &["Response", "Headers"], response_tab, Some(status), cx))
                                        .child(response_area),
                                ),
                        ),
                ),
            )
            .child(self.render_status())
            .children(self.render_settings())
            .children(self.render_picker())
    }
}

/// A path's last part (`/home/me/api/` shows as `api/`); other items as is.
fn menu_label(item: &str) -> &str {
    let trimmed = item.trim_end_matches(['/', '\\']);
    match trimmed.rfind(['/', '\\']) {
        Some(i) => &item[i + 1..],
        None => item,
    }
}
