//! Drawing the window. Only reads state; keys and commands change it.

use super::*;

/// A request being dragged in the sidebar; also draws the label under the mouse.
#[derive(Clone)]
pub(super) struct DraggedRequest {
    id: String,
    label: SharedString,
    font: SharedString,
    colors: (u32, u32, u32),
}

impl Render for DraggedRequest {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (fg, bg, border) = self.colors;
        div()
            .font_family(self.font.clone())
            .px(px(10.))
            .py(px(3.))
            .rounded(px(4.))
            .bg(rgb(bg))
            .border_1()
            .border_color(rgb(border))
            .text_color(rgb(fg))
            .shadow_md()
            .child(self.label.clone())
    }
}

impl Qurir {
    /// Drop a dragged request into `folder`, before `before`.
    pub(super) fn drop_request(&mut self, id: &str, folder: &str, before: Option<&str>) {
        if before == Some(id) {
            return;
        }
        let open = self.current.as_deref() == Some(id);
        let draft = if open && self.is_dirty() { Some(self.current_text()) } else { self.drafts.remove(id) };
        match Arc::make_mut(&mut self.workspace).move_request(id, folder, before) {
            Ok(new) => {
                if new != id {
                    self.retarget_tabs(id, Some(&new));
                    if open {
                        self.current = Some(new.clone());
                        self.sync_active_tab();
                    }
                }
                if let Some(draft) = draft {
                    if !open {
                        self.drafts.insert(new.clone(), draft);
                    }
                }
                if let Some(i) = self.workspace.requests.iter().position(|r| r.id == new) {
                    self.sidebar_index = i;
                }
                let place = if folder.is_empty() { "the top level".to_string() } else { format!("{folder}/") };
                self.info(format!("Moved {new} into {place}"));
            }
            Err(e) => self.error(format!("{e:#}")),
        }
    }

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
            // `{{unknown}}` shows red where you write requests.
            vars: (pane != Pane::Response).then_some(&self.vars),
        }
    }

    /// The sidebar's rows: a header per folder (folded ones hide their
    /// requests), and the requests.
    pub(super) fn sidebar_rows(&self) -> Vec<SidebarRow> {
        let mut rows = Vec::new();
        let mut folder = None;
        for (i, r) in self.workspace.requests.iter().enumerate() {
            if folder != Some(r.folder()) {
                folder = Some(r.folder());
                if !r.folder().is_empty() {
                    rows.push(SidebarRow::Folder(r.folder().to_string()));
                }
            }
            if !self.collapsed.contains(r.folder()) {
                rows.push(SidebarRow::Request(i));
            }
        }
        rows
    }

    pub(super) fn render_sidebar(&mut self, rows_fit: usize, cx: &mut Context<Self>) -> Div {
        let rows = self.sidebar_rows();
        // Keep the selection on screen.
        if let Some(at) = rows.iter().position(|r| *r == SidebarRow::Request(self.sidebar_index)) {
            if at < self.sidebar_top {
                self.sidebar_top = at;
            } else if at >= self.sidebar_top + rows_fit {
                self.sidebar_top = at + 1 - rows_fit;
            }
        }
        self.sidebar_top = self.sidebar_top.min(rows.len().saturating_sub(1));

        let t = &self.theme;
        let icon_size = self.settings.ui_font_size;
        let focused = self.pane == Pane::Sidebar;
        let mut drawn: Vec<Stateful<Div>> = Vec::new();
        for row in rows.iter().skip(self.sidebar_top).take(rows_fit) {
            drawn.push(match row {
                SidebarRow::Folder(name) => {
                    let key = name.clone();
                    let into = name.clone();
                    let drop_bg = t.selection;
                    div()
                        .id(SharedString::from(format!("folder:{name}")))
                        .drag_over::<DraggedRequest>(move |s, _, _, _| s.bg(rgb(drop_bg)))
                        .on_drop(cx.listener(move |this, dragged: &DraggedRequest, _, cx| {
                            this.drop_request(&dragged.id, &into, None);
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .flex()
                        .gap(px(6.))
                        .px(px(10.))
                        .pt(px(4.))
                        .text_color(rgb(t.muted))
                        .cursor_pointer()
                        .hover(|d| d.text_color(rgb(t.fg)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                if !this.collapsed.remove(&key) {
                                    this.collapsed.insert(key.clone());
                                }
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .items_center()
                        .child(
                            if self.collapsed.contains(name) { Icon::ChevronRight } else { Icon::ChevronDown }
                                .draw(icon_size - 2., t.muted),
                        )
                        .child(Icon::Folder.draw(icon_size, t.muted))
                        .child(div().truncate().child(name.clone()))
                }
                &SidebarRow::Request(i) => {
                    let r = &self.workspace.requests[i];
                    let selected = i == self.sidebar_index;
                    let open = self.current.as_deref() == Some(r.id.as_str());
                    let method = r.file.http.as_ref().map_or("GET", |h| h.method.as_str());
                    let dirty = (open && self.is_dirty()) || self.drafts.contains_key(&r.id);
                    let (id, menu_id) = (r.id.clone(), r.id.clone());
                    let (folder, before) = (r.folder().to_string(), r.id.clone());
                    let dragged = DraggedRequest {
                        id: r.id.clone(),
                        label: format!("{} {}", short_method(method), r.name()).into(),
                        font: self.ui_font.clone(),
                        colors: (t.fg, t.surface, t.accent),
                    };
                    let accent = t.accent;
                    div()
                        .id(SharedString::from(format!("request:{}", r.id)))
                        .on_drag(dragged, |d, _, _, cx| cx.new(|_| d.clone()))
                        .drag_over::<DraggedRequest>(move |s, _, _, _| s.border_t_2().border_color(rgb(accent)))
                        .on_drop(cx.listener(move |this, dragged: &DraggedRequest, _, cx| {
                            this.drop_request(&dragged.id, &folder, Some(&before));
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .flex()
                        .gap(px(8.))
                        .px(px(10.))
                        .when(!r.folder().is_empty(), |d| d.pl(px(22.)))
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(t.surface)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                this.sidebar_index = i;
                                this.open_in_tab(Some(id.clone()));
                                this.move_pane(Pane::Url);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                this.sidebar_index = i;
                                this.open_request_menu(menu_id.clone(), event.position);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .when(selected && focused, |d| d.bg(rgb(t.selection)))
                        .when(selected && !focused, |d| d.bg(rgb(t.surface)))
                        .child(div().w(px(46.)).flex_shrink_0().text_color(rgb(t.method_color(method))).child(short_method(method)))
                        .child(div().flex_1().truncate().text_color(rgb(if open { t.fg } else { t.muted })).child(r.name().to_string()))
                        .when(dirty, |d| d.child(div().text_color(rgb(t.warning)).child("●")))
                }
            });
        }

        let empty = self.workspace.requests.is_empty();
        let search_hint = if self.settings.vim { "Search  Space ff" } else { "Search  Ctrl-P" };
        div()
            .w(px(self.sidebar_width))
            .flex_shrink_0()
            .relative()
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
                    // As tall as the tab strip beside it, so their lines meet.
                    .h(px(tabs::TAB_STRIP_HEIGHT))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(6.))
                    .border_b_1()
                    .border_color(rgb(t.border))
                    // Looks like a search box; opens the fuzzy finder.
                    .child(
                        div()
                            .flex_1()
                            .px(px(8.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(t.border))
                            .bg(rgb(t.bg))
                            .text_color(rgb(t.muted))
                            .cursor_text()
                            .hover(|d| d.border_color(rgb(t.muted)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                    this.open_picker(PickerKind::Request);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(Icon::Search.draw(icon_size - 1., t.muted))
                            .child(search_hint),
                    )
                    .child(self.icon_button(Icon::Plus, "New request, import, export", cx, |this, event, _, _| {
                        let at = gpui::point(event.position.x, event.position.y + px(14.));
                        this.open_new_menu(at);
                    })),
            )
            .when(empty, |d| {
                d.child(
                    div()
                        .px(px(12.))
                        .pt(px(8.))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .text_color(rgb(t.muted))
                        .child("No requests yet.")
                        .child(self.labeled(Icon::FolderOpen, "Open a folder…", toolbar::Style::Plain, cx, |this, _, _, cx| {
                            this.browse(dialogs::Browse::Workspace, cx)
                        }))
                        .child(self.labeled(Icon::Import, "Import from Postman…", toolbar::Style::Plain, cx, |this, _, _, cx| {
                            this.browse(dialogs::Browse::Import, cx)
                        }))
                        .child(div().pt(px(2.)).child("Or paste a curl command into the URL bar.")),
                )
            })
            .child(
                div()
                    .id("sidebar-rows")
                    .flex_1()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    // Dropped below the last row: to the top level, last.
                    .on_drop(cx.listener(|this, dragged: &DraggedRequest, _, cx| {
                        this.drop_request(&dragged.id, "", None);
                        cx.notify();
                    }))
                    .children(drawn),
            )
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
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.move_pane(pane);
                    if let Some(find) = &mut this.find {
                        find.focused = false;
                    }
                    if !this.click_table(pane, event.position) {
                        this.click_text(pane, event.position, event.click_count, event.modifiers.shift, cx);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.move_pane(pane);
                    // Right-click outside the selection moves the cursor there first.
                    let (rt, st) = (this.request_tab, this.response_tab);
                    if let Some(p) = this.text_pane_mut(pane, rt, st) {
                        if let Some(pos) = p.position_at(event.position) {
                            let inside = p.editor.selection().is_some_and(|(a, b)| a <= pos && pos < b);
                            if !inside {
                                p.editor.click(pos);
                            }
                        }
                    }
                    this.open_editor_menu(pane, event.position);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                // Over a `{{variable}}`: its value. The window root clears the
                // tip when the mouse leaves the text.
                cx.stop_propagation();
                if event.pressed_button.is_none() {
                    if this.hover_text(pane, event.position) {
                        cx.notify();
                    }
                    return;
                }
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

    /// A click on a table's checkbox, remove button or "add" row. `false`
    /// for clicks in the text (placed like any click).
    fn click_table(&mut self, pane: Pane, at: gpui::Point<gpui::Pixels>) -> bool {
        let (rt, st) = (self.request_tab, self.response_tab);
        let Some(p) = self.text_pane_mut(pane, rt, st) else { return false };
        match p.table_hit(at) {
            Some(TableHit::Toggle(n)) => p.toggle_row(n),
            Some(TableHit::Remove(n)) => p.editor.remove_line(n),
            Some(TableHit::Add) => p.editor.append_line(""),
            Some(TableHit::StartValue(n)) => p.start_value(n),
            Some(TableHit::Text(_)) | None => return false,
        }
        true
    }

    /// Rows switched on in a table tab, for its label: `Headers 3`.
    fn row_count(p: &TextPane) -> usize {
        let b = &p.editor.buffer;
        (0..b.line_count().min(500))
            .filter(|&n| {
                let line = b.line(n).trim();
                !line.is_empty() && !line.starts_with('#')
            })
            .count()
    }

    /// The Auth tab: a type dropdown over the fields.
    fn render_auth(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let size = self.settings.ui_font_size;
        let label = crate::form::AUTH_TYPES.iter().find(|(k, _)| *k == self.auth_kind).map_or("Inherit from folder", |(_, l)| l);
        let explain = match self.auth_kind.as_str() {
            "inherit" => Some("Uses the auth of its folder or the workspace, if they have one."),
            "none" => Some("No auth is sent, even if the folder has one."),
            "basic" => Some("Sent as an Authorization: Basic header. {{variables}} work in both."),
            "apikey" => Some("\"add to\" is header or query."),
            _ => None,
        };
        let fields = !crate::form::auth_fields(&self.auth_kind).is_empty();
        div()
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(6.))
                    .child(div().text_color(rgb(t.muted)).child("Type"))
                    .child(
                        self.labeled(Icon::ChevronDown, label, toolbar::Style::Plain, cx, |this, event, _, _| {
                            let at = gpui::point(event.position.x, event.position.y + px(14.));
                            this.open_auth_menu(at);
                        })
                        .flex_row_reverse(),
                    )
                    .children(explain.map(|e| div().min_w(px(0.)).truncate().text_size(px(size - 2.)).text_color(rgb(t.muted)).child(e))),
            )
            .when(fields, |d| d.child(self.render_text_area(Pane::Request, &self.auth, cx)))
    }

    /// Table or text, for headers, params and form bodies.
    fn render_table_toggle(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let form = self.body_kind.as_deref().is_some_and(crate::form::is_form);
        let applies =
            matches!(self.request_tab, RequestTab::Headers | RequestTab::Params) || (self.request_tab == RequestTab::Body && form);
        if !applies {
            return None;
        }
        let (icon, tip) =
            if self.settings.kv_table { (Icon::FileText, "Edit as text (bulk edit)") } else { (Icon::Table, "Edit as a table") };
        Some(self.icon_button(icon, tip, cx, |this, _, window, cx| this.run_command("table", window, cx)))
    }

    /// `200 OK` in its colour, then time and size; hovering the time shows
    /// how long the server took to answer and how long the download took.
    fn render_status_info(&self) -> Div {
        let t = &self.theme;
        let size = self.settings.ui_font_size;
        if let Some(started) = &self.send_started {
            return div().text_color(rgb(t.muted)).child(format!("Sending… {:.1}s  ·  Esc to cancel", started.elapsed().as_secs_f32()));
        }
        let Some(status) = &self.status_line else { return div() };
        let color = t.status_color(status.code);
        let pill = div()
            .flex_shrink_0()
            .px(px(7.))
            .rounded(px(4.))
            .bg(rgb(color))
            .text_color(rgb(t.bg))
            .text_size(px(size - 2.))
            .child(status.label.clone());
        let (font, fg, bg, border) = (self.ui_font.clone(), t.fg, t.surface, t.border);
        let timing = status.timing.map(|(total, waiting)| {
            let tip: SharedString = if waiting.is_zero() {
                format!("Total {} ms", total.as_millis()).into()
            } else {
                let download = total.saturating_sub(waiting);
                format!(
                    "Waiting for the server {} ms  ·  download {} ms  ·  total {} ms",
                    waiting.as_millis(),
                    download.as_millis(),
                    total.as_millis()
                )
                .into()
            };
            let font = font.clone();
            div()
                .id("timing")
                .flex_shrink_0()
                .text_color(rgb(t.muted))
                .child(format!("{} ms", total.as_millis()))
                .tooltip(move |_, cx| cx.new(|_| toolbar::Tip::new(tip.clone(), font.clone(), fg, bg, border)).into())
        });
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .min_w(px(0.))
            .child(pill)
            .children(timing)
            .children(status.size.map(|s| div().flex_shrink_0().text_color(rgb(t.muted)).child(human_size(s))))
            .children(status.note.clone().map(|n| div().min_w(px(0.)).truncate().text_color(rgb(t.muted)).child(n)))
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

    /// Every tab closed: what you can do from here.
    fn render_no_tabs(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let find_key = if self.settings.vim { "Space ff" } else { "Ctrl-P" };
        let row = |button: Div, keys: &str| {
            div().flex().items_center().gap(px(12.)).child(button.w(px(220.))).child(div().text_color(rgb(t.muted)).child(keys.to_string()))
        };
        div()
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .child(div().pb(px(6.)).text_color(rgb(t.muted)).child("No open requests"))
            .child(row(
                self.labeled(Icon::Plus, "New request", toolbar::Style::Plain, cx, |this, _, _, _| {
                    this.open_in_tab(None);
                    this.move_pane(Pane::Url);
                }),
                "Ctrl-T",
            ))
            .child(row(
                self.labeled(Icon::Search, "Find a request", toolbar::Style::Plain, cx, |this, _, _, _| {
                    this.open_picker(PickerKind::Request)
                }),
                find_key,
            ))
            .when(!self.closed_tabs.is_empty(), |d| {
                d.child(row(
                    self.labeled(Icon::Import, "Reopen the last tab", toolbar::Style::Plain, cx, |this, _, _, _| this.reopen_tab()),
                    "Ctrl-Shift-T",
                ))
            })
    }

    /// What to press, shown in the empty response pane until the first send.
    fn render_hints(&self) -> Div {
        const PLAIN: &[(&str, &str)] = &[
            ("Ctrl-Enter", "send"),
            ("Ctrl-P", "find a request"),
            ("Ctrl-Shift-P", "all commands"),
            ("Ctrl-E", "switch environment"),
            ("Ctrl-V", "in the URL bar: paste a curl command"),
            ("Right-click", "more actions"),
            ("Ctrl-,", "settings (turn on vim keys there)"),
        ];
        const HINTS: &[(&str, &str)] = &[
            ("Ctrl-Enter", "send"),
            ("Space ff", "find a request"),
            ("Space fa", "search all workspaces"),
            ("Space fe", "switch environment"),
            ("Ctrl-h/j/k/l", "move between panes"),
            ("Tab", "next tab"),
            (":", "commands  (Tab completes)"),
            ("Space ,", "settings"),
            (":help", "everything else"),
        ];
        let t = &self.theme;
        let hints = if self.settings.vim { HINTS } else { PLAIN };
        div().absolute().inset_0().flex().items_center().justify_center().child(div().flex().flex_col().gap(px(4.)).children(
            hints.iter().map(|(keys, what)| {
                div()
                    .flex()
                    .gap(px(14.))
                    .child(div().w(px(120.)).flex().justify_end().text_color(rgb(t.accent)).child(*keys))
                    .child(div().text_color(rgb(t.muted)).child(*what))
            }),
        ))
    }

    /// While typing after `:`: what fits, above the command line, each
    /// command with what it does. The first is what Tab takes.
    fn render_command_hints(&self) -> Div {
        let t = &self.theme;
        let rows = self.command_hints.iter().enumerate().map(|(i, item)| {
            let what = super::commands::COMMANDS.iter().find(|(name, _)| name == item).map(|(_, what)| *what);
            div()
                .flex()
                .gap(px(14.))
                .px(px(10.))
                .py(px(1.))
                .when(i == 0, |d| d.bg(rgb(t.selection)))
                .child(div().min_w(px(120.)).flex_shrink_0().text_color(rgb(if i == 0 { t.fg } else { t.accent })).child(item.clone()))
                .children(what.map(|w| div().min_w(px(0.)).truncate().text_color(rgb(t.muted)).child(w)))
                .when(i == 0, |d| d.child(div().flex_1()).child(div().flex_shrink_0().text_color(rgb(t.muted)).child("Tab")))
        });
        div()
            .absolute()
            .bottom(px(28.))
            .left(px(8.))
            .w(px(560.))
            .py(px(4.))
            .flex()
            .flex_col()
            .bg(rgb(t.surface))
            .border_1()
            .border_color(rgb(t.border))
            .rounded(px(6.))
            .shadow_lg()
            .children(rows)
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
                None if !self.command_hints.is_empty() => div().relative().child(self.render_command_hints()).child(bar),
                None => bar,
            };
        }

        let (pane, rt, st) = (self.pane, self.request_tab, self.response_tab);
        let editor = match (pane, rt, st) {
            (Pane::Url, ..) => Some(&self.url.editor),
            (Pane::Request, RequestTab::Body, _) => Some(&self.body.editor),
            (Pane::Request, RequestTab::Headers, _) => Some(&self.headers.editor),
            (Pane::Request, RequestTab::Params, _) => Some(&self.params.editor),
            (Pane::Request, RequestTab::Auth, _) => Some(&self.auth.editor),
            (Pane::Response, _, ResponseTab::Body) => Some(&self.response.editor),
            (Pane::Response, _, ResponseTab::Headers) => Some(&self.response_headers.editor),
            (Pane::Env, ..) => self.env_editor.as_ref().map(|e| &e.text.editor),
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
            div().text_color(rgb(t.fg)).child(format!("Space {keys}   {hints}"))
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

        let vim = self.settings.vim;
        bar.when(vim, |d| d.child(div().px(px(6.)).bg(rgb(mode_color)).text_color(rgb(t.bg)).child(mode_name)))
            .child(div().flex_1().min_w(px(0.)).overflow_hidden().child(middle))
            .children(recording.map(|r| div().text_color(rgb(t.error)).child(r)))
            .when(!pending.is_empty(), |d| d.child(div().text_color(rgb(t.muted)).child(pending)))
            .when(!self.trusted && self.has_scripts, |d| d.child(div().text_color(rgb(t.warning)).child("scripts off")))
            .child(div().text_color(rgb(t.syntax.variable)).child(env_name))
    }

    pub(super) fn render_picker(&self, cx: &mut Context<Self>) -> Option<Div> {
        let picker = self.picker.as_ref()?;
        let t = &self.theme;
        let first = picker.first_visible();
        let rows = picker.visible().enumerate().map(|(n, (item, selected, hits))| {
            let row = first + n;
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
                .cursor_pointer()
                .when(selected, |d| d.bg(rgb(t.selection)))
                .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                    if let Some(picker) = &mut this.picker {
                        if picker.selected != row {
                            picker.select_row(row);
                            this.preview_theme();
                            cx.notify();
                        }
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        let Some(mut picker) = this.picker.take() else { return };
                        picker.select_row(row);
                        if let Some(item) = picker.chosen().cloned() {
                            this.pick(picker.kind, item, window, cx);
                        }
                        cx.notify();
                    }),
                )
                .child(div().flex_shrink_0().max_w(px(330.)).truncate().text_color(rgb(if selected { t.fg } else { t.muted })).child(label))
                .child(div().flex_1().min_w(px(0.)).truncate().text_color(rgb(t.muted)).child(item.detail.clone()))
        });
        let rows: Vec<Div> = rows.collect();
        let close = |this: &mut Self, window: &mut Window| {
            let previewing = this.picker.as_ref().is_some_and(|p| p.kind == PickerKind::Theme);
            this.picker = None;
            if previewing {
                this.apply_theme(window.appearance());
            }
        };
        Some(
            super::menus::backdrop(cx, close).flex().justify_center().pt(px(70.)).child(
                div()
                    .on_mouse_down(MouseButton::Left, cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()))
                    .h_auto()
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
        // Top bar, request bar, tab bar and status bar, plus padding.
        let pane_lines = ((height - toolbar::TOP_BAR_HEIGHT - tabs::TAB_STRIP_HEIGHT - (line_height + 22.) - 30. - 26. - 12.) / line_height)
            .floor()
            .max(1.) as usize;
        let width = f32::from(window.viewport_size().width);
        let right = width - if self.sidebar_open { self.sidebar_width } else { 0. };
        let request_width = right * self.request_share - 18.;
        let response_width = right * (1. - self.request_share) - 18.;
        let font_size = self.settings.editor_font_size;
        for p in [&mut self.body, &mut self.headers, &mut self.params] {
            p.fit(request_width, pane_lines, font_size);
        }
        for p in [&mut self.response, &mut self.response_headers] {
            p.fit(response_width, pane_lines, font_size);
        }
        // The auth fields sit under the type row.
        self.auth.fit(request_width, pane_lines.saturating_sub(2).max(1), font_size);
        // Method, title, Send and Save take the rest of the bar.
        self.url.fit(right - 470., 1, font_size);
        let sidebar_rows = ((height - toolbar::TOP_BAR_HEIGHT - 26. - 44.) / (self.settings.ui_font_size * 1.5)).floor().max(1.) as usize;

        let t = self.theme.clone();
        let sidebar = self.sidebar_open.then(|| self.render_sidebar(sidebar_rows, cx).child(self.sidebar_grip(cx)));

        let request_area = match self.request_tab {
            RequestTab::Body => self.render_text_area(Pane::Request, &self.body, cx),
            RequestTab::Headers => self.render_text_area(Pane::Request, &self.headers, cx),
            RequestTab::Params => self.render_text_area(Pane::Request, &self.params, cx),
            RequestTab::Auth => self.render_auth(cx),
        };
        let request_area = request_area.children(self.render_find_bar(Pane::Request, cx));
        let nothing_yet = self.last.is_none()
            && self.chain.is_none()
            && self.response.editor.buffer.line_count() == 1
            && self.response.editor.buffer.line(0).is_empty();
        let response_area = match self.response_tab {
            ResponseTab::Body if nothing_yet => self.render_text_area(Pane::Response, &self.response, cx).child(self.render_hints()),
            ResponseTab::Body => self.render_text_area(Pane::Response, &self.response, cx),
            ResponseTab::Headers => self.render_text_area(Pane::Response, &self.response_headers, cx),
        };
        let response_area = response_area.children(self.render_find_bar(Pane::Response, cx));
        let status = self.render_status_info();

        let request_tab = self.request_tab.index();
        let count = |p: &TextPane, name: &str| match Self::row_count(p) {
            0 => name.to_string(),
            n => format!("{name} {n}"),
        };
        let auth_label = if matches!(self.auth_kind.as_str(), "inherit" | "none") { "Auth".to_string() } else { "Auth ●".to_string() };
        let request_labels = ["Body".to_string(), count(&self.headers, "Headers"), count(&self.params, "Params"), auth_label];
        let request_labels: Vec<&str> = request_labels.iter().map(String::as_str).collect();
        let request_right = div().flex().items_center().gap(px(6.)).child(self.render_body_type(cx)).children(self.render_table_toggle(cx));
        let response_tab = match self.response_tab {
            ResponseTab::Body => 0,
            ResponseTab::Headers => 1,
        };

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
            // Reached only when the mouse is not over text: hide the variable tip.
            .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, cx| {
                if this.hover.take().is_some() {
                    cx.notify();
                }
            }))
            .child(self.render_top_bar(cx))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .flex()
                    .on_drag_move(cx.listener(|this, event, _, cx| this.on_sidebar_drag(event, cx)))
                    .children(sidebar)
                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().child(self.render_tab_strip(cx)).child(
                        if self.tabs.is_empty() {
                            self.render_no_tabs(cx)
                        } else {
                            div().flex_1().min_h(px(0.)).flex().flex_col().child(self.render_request_bar(cx)).child(
                                div()
                                    .flex_1()
                                    .min_h(px(0.))
                                    .flex()
                                    .on_drag_move(cx.listener(|this, event, _, cx| this.on_split_drag(event, cx)))
                                    .child(
                                        div()
                                            .w(relative(self.request_share))
                                            .flex_shrink_0()
                                            .min_w(px(0.))
                                            .relative()
                                            .flex()
                                            .flex_col()
                                            .border_r_1()
                                            .border_color(rgb(t.border))
                                            .child(self.render_tabs(Pane::Request, &request_labels, request_tab, Some(request_right), cx))
                                            .child(request_area)
                                            .child(self.split_grip(cx)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .flex()
                                            .flex_col()
                                            .child({
                                                let actions = self.render_response_actions(status, cx);
                                                self.render_tabs(Pane::Response, &["Response", "Headers"], response_tab, Some(actions), cx)
                                            })
                                            .child(response_area),
                                    ),
                            )
                        },
                    )),
            )
            .child(self.render_status())
            .children(self.render_settings(height, cx))
            .children(self.render_env_editor(cx))
            .children(self.render_variable_tip())
            .children(self.render_overlay(f32::from(window.viewport_size().height), cx))
            .children(self.render_picker(cx))
            .children(self.render_menu(window.viewport_size(), cx))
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
