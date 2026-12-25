//! Drawing the window. Only reads state; keys and commands change it.

use super::*;
use gpui::FontWeight;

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

    /// The sidebar's rows: a nested tree of folders (folded ones hide their
    /// descendants) and requests.
    pub(super) fn sidebar_rows(&self) -> Vec<SidebarRow> {
        let mut rows = Vec::new();
        let mut emitted = HashSet::new();
        for (i, r) in self.workspace.requests.iter().enumerate() {
            let folder = r.folder();
            let mut hidden = false;
            let mut depth = 0;
            if !folder.is_empty() {
                let mut acc = String::new();
                for part in folder.split('/') {
                    if !acc.is_empty() {
                        acc.push('/');
                    }
                    acc.push_str(part);
                    if !hidden && emitted.insert(acc.clone()) {
                        let label = self
                            .workspace
                            .folders
                            .get(&acc)
                            .map(|f| f.info.name.as_str())
                            .filter(|n| !n.is_empty())
                            .unwrap_or(part)
                            .to_string();
                        rows.push(SidebarRow::Folder { path: acc.clone(), label, depth });
                    }
                    if self.collapsed.contains(&acc) {
                        hidden = true;
                    }
                    depth += 1;
                }
            }
            if !hidden {
                rows.push(SidebarRow::Request { index: i, depth });
            }
        }
        rows
    }

    pub(super) fn sidebar_row_height(&self) -> f32 {
        (self.settings.ui_font_size * 2.0).round().max(28.)
    }

    pub(super) fn render_sidebar(&mut self, rows_fit: usize, cx: &mut Context<Self>) -> Div {
        let rows = self.sidebar_rows();
        let total_rows = rows.len();
        // Keep the keyboard selection on screen, unless the user is wheel-scrolling.
        if self.sidebar_follow_selection {
            if let Some(at) = rows.iter().position(|r| matches!(r, SidebarRow::Request { index, .. } if *index == self.sidebar_index)) {
                if at < self.sidebar_top {
                    self.sidebar_top = at;
                } else if at >= self.sidebar_top + rows_fit {
                    self.sidebar_top = at + 1 - rows_fit;
                }
            }
        }
        let max_top = total_rows.saturating_sub(rows_fit);
        self.sidebar_top = self.sidebar_top.min(max_top);

        let t = &self.theme;
        let icon_size = self.settings.ui_font_size;
        let row_h = self.sidebar_row_height();
        let focused = self.pane == Pane::Sidebar;
        let mut drawn: Vec<Stateful<Div>> = Vec::new();
        for row in rows.iter().skip(self.sidebar_top).take(rows_fit) {
            drawn.push(match row {
                SidebarRow::Folder { path, label, depth } => {
                    let key = path.clone();
                    let into = path.clone();
                    let menu_folder = path.clone();
                    let new_in_folder = path.clone();
                    let drop_bg = t.selection;
                    let indent = 8. + *depth as f32 * 14.;
                    let folder_group = SharedString::from(format!("folder-grp:{path}"));
                    div()
                        .id(SharedString::from(format!("folder:{path}")))
                        .group(folder_group.clone())
                        .drag_over::<DraggedRequest>(move |s, _, _, _| s.bg(rgb(drop_bg)))
                        .on_drop(cx.listener(move |this, dragged: &DraggedRequest, _, cx| {
                            this.drop_request(&dragged.id, &into, None);
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .h(px(row_h))
                        .mx(px(6.))
                        .rounded(px(6.))
                        .flex()
                        .gap(px(6.))
                        .pl(px(indent))
                        .pr(px(6.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(t.muted))
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(t.surface)).text_color(rgb(t.fg)))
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
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                this.open_folder_menu(menu_folder.clone(), event.position);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .items_center()
                        .child(
                            if self.collapsed.contains(path) { Icon::ChevronRight } else { Icon::ChevronDown }
                                .draw(icon_size - 2., t.muted),
                        )
                        .child(Icon::Folder.draw(icon_size - 1., t.muted))
                        .child(div().flex_1().min_w(px(0.)).truncate().child(label.clone()))
                        .child(
                            div()
                                .size(px(20.))
                                .flex_shrink_0()
                                .rounded(px(4.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .opacity(0.)
                                .group_hover(folder_group, |s| s.opacity(1.))
                                .hover(|d| d.bg(rgb(t.selection)))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.open_command_line(format!("new {new_in_folder}/"));
                                        cx.notify();
                                    }),
                                )
                                .child(Icon::Plus.draw(icon_size - 2., t.muted)),
                        )
                }
                &SidebarRow::Request { index: i, depth } => {
                    let r = &self.workspace.requests[i];
                    let selected = i == self.sidebar_index;
                    let open = self.current.as_deref() == Some(r.id.as_str());
                    let method = r.file.http.as_ref().map_or("GET", |h| h.method.as_str());
                    let method_color = t.method_color(method);
                    let dirty = (open && self.is_dirty()) || self.drafts.contains_key(&r.id);
                    let (id, menu_id) = (r.id.clone(), r.id.clone());
                    let (folder, before) = (r.folder().to_string(), r.id.clone());
                    let dragged = DraggedRequest {
                        id: r.id.clone(),
                        label: format!("{} {}", short_method(method), r.name()).into(),
                        font: self.ui_font.clone(),
                        colors: (t.fg, t.surface, t.focus_ring),
                    };
                    let drop_accent = t.focus_ring;
                    let indent = 8. + depth as f32 * 14.;
                    div()
                        .id(SharedString::from(format!("request:{}", r.id)))
                        .on_drag(dragged, |d, _, _, cx| cx.new(|_| d.clone()))
                        .drag_over::<DraggedRequest>(move |s, _, _, _| s.border_t_2().border_color(rgb(drop_accent)))
                        .on_drop(cx.listener(move |this, dragged: &DraggedRequest, _, cx| {
                            this.drop_request(&dragged.id, &folder, Some(&before));
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .relative()
                        .h(px(row_h))
                        .mx(px(6.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .pl(px(indent))
                        .pr(px(8.))
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(t.surface)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                this.sidebar_index = i;
                                this.sidebar_follow_selection = true;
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
                                this.sidebar_follow_selection = true;
                                this.open_request_menu(menu_id.clone(), event.position);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .when(selected && focused, |d| d.bg(rgb(t.selection)))
                        .when(open && !(selected && focused), |d| d.bg(rgb(t.surface)))
                        .when(open, |d| {
                            d.child(div().absolute().left(px(0.)).top(px(6.)).bottom(px(6.)).w(px(2.)).rounded_full().bg(rgb(t.focus_ring)))
                        })
                        .child(
                            div()
                                .w(px(40.))
                                .flex_shrink_0()
                                .flex()
                                .justify_center()
                                .py(px(1.))
                                .rounded(px(4.))
                                .bg(gpui::rgba((method_color << 8) | 0x1A))
                                .font_family(self.editor_font.clone())
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(10.5))
                                .text_color(rgb(method_color))
                                .child(short_method(method)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .when(open, |d| d.font_weight(FontWeight::MEDIUM))
                                .text_color(rgb(if open { t.fg } else { t.muted }))
                                .child(r.name().to_string()),
                        )
                        .when(dirty, |d| d.child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(rgb(t.warning))))
                }
            });
        }

        let chains_section = (!self.workspace.chains.is_empty()).then(|| {
            let count = self.workspace.chains.len();
            let items: Vec<Div> = if self.chains_open {
                self.workspace
                    .chains
                    .iter()
                    .take(6)
                    .map(|c| {
                        let id = c.id.clone();
                        let label = if c.file.name.is_empty() { c.id.clone() } else { c.file.name.clone() };
                        let steps = c.file.steps.len();
                        div()
                            .h(px(row_h))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .pl(px(20.))
                            .pr(px(10.))
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(t.surface)).text_color(rgb(t.fg)))
                            .text_color(rgb(t.muted))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.run_chain(&id, cx);
                                    cx.notify();
                                }),
                            )
                            .child(Icon::Send.draw(icon_size - 3., t.accent))
                            .child(div().flex_1().min_w(px(0.)).truncate().child(label))
                            .child(div().text_size(px(icon_size - 2.)).text_color(rgb(t.muted)).child(format!("{steps}")))
                    })
                    .collect()
            } else {
                Vec::new()
            };
            div()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .border_t_1()
                .border_color(rgb(t.border))
                .child(
                    div()
                        .h(px(row_h))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .cursor_pointer()
                        .text_color(rgb(t.muted))
                        .hover(|d| d.text_color(rgb(t.fg)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                this.chains_open = !this.chains_open;
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .child(if self.chains_open { Icon::ChevronDown } else { Icon::ChevronRight }.draw(icon_size - 2., t.muted))
                        .child(div().flex_1().child(format!("Chains ({count})"))),
                )
                .children(items)
        });

        let empty = self.workspace.requests.is_empty();
        let search_key = if self.settings.vim { "Space ff" } else { "Ctrl-P" };
        div()
            .w(px(self.sidebar_width))
            .flex_shrink_0()
            .relative()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(t.panel))
            .border_r_1()
            .border_color(rgb(t.border))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.move_pane(Pane::Sidebar);
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                let delta = event.delta.pixel_delta(px(row_h));
                let lines = (-f32::from(delta.y) / row_h).round() as isize;
                if lines != 0 {
                    this.sidebar_follow_selection = false;
                    let next = (this.sidebar_top as isize + lines).clamp(0, max_top as isize) as usize;
                    if next != this.sidebar_top {
                        this.sidebar_top = next;
                        cx.notify();
                    }
                }
            }))
            .child(
                div()
                    // As tall as the tab strip beside it, so their lines meet.
                    .h(px(tabs::TAB_STRIP_HEIGHT))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .border_b_1()
                    .border_color(rgb(t.border))
                    // Looks like a search box; opens the fuzzy finder.
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .h(px(26.))
                            .px(px(8.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgb(t.border))
                            .bg(rgb(t.bg))
                            .text_color(rgb(t.muted))
                            .cursor_text()
                            .hover(|d| d.border_color(rgb(t.strong_border)))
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
                            .child(Icon::Search.draw(icon_size - 1.5, t.muted))
                            .child(div().flex_1().min_w(px(0.)).truncate().text_size(px(12.5)).child("Filter…"))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(self.editor_font.clone())
                                    .text_size(px(10.5))
                                    .text_color(rgb(t.muted))
                                    .opacity(0.75)
                                    .child(search_key),
                            ),
                    )
                    .child(self.icon_button(Icon::Plus, "New request, folder, import, export", cx, |this, event, _, _| {
                        let at = gpui::point(event.position.x, event.position.y + px(16.));
                        this.open_new_menu(at);
                    })),
            )
            .when(empty, |d| {
                d.child(
                    div()
                        .m(px(10.))
                        .p(px(12.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(t.border))
                        .bg(rgb(t.bg))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .text_color(rgb(t.muted))
                        .child(div().font_weight(FontWeight::MEDIUM).text_color(rgb(t.fg)).child("No requests yet"))
                        .child(self.labeled(Icon::FolderOpen, "Open folder…", toolbar::Style::Plain, cx, |this, _, _, cx| {
                            this.browse(dialogs::Browse::Workspace, cx)
                        }))
                        .child(self.labeled(Icon::Import, "Import Postman…", toolbar::Style::Plain, cx, |this, _, _, cx| {
                            this.browse(dialogs::Browse::Import, cx)
                        }))
                        .child(div().text_size(px(12.)).child("Or paste a cURL command into the URL bar.")),
                )
            })
            .child(
                div()
                    .id("sidebar-rows")
                    .flex_1()
                    .py(px(6.))
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .overflow_hidden()
                    // Dropped below the last row: to the top level, last.
                    .on_drop(cx.listener(|this, dragged: &DraggedRequest, _, cx| {
                        this.drop_request(&dragged.id, "", None);
                        cx.notify();
                    }))
                    .children(drawn),
            )
            .children(chains_section)
    }
    pub(super) fn render_text_area(&self, pane: Pane, text: &TextPane, cx: &mut Context<Self>) -> Div {
        let focused = self.pane == pane && self.picker.is_none() && self.command.is_none();
        let line_height = self.line_height();
        let is_url = pane == Pane::Url;
        let is_table = text.is_table();
        let (pad_x, pad_y) = if is_url {
            (10., 0.)
        } else if is_table {
            (0., 0.)
        } else {
            (8., 6.)
        };
        div()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .px(px(pad_x))
            .py(px(pad_y))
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
                    .px(px(14.))
                    .py(px(10.))
                    .bg(rgb(t.panel))
                    .border_b_1()
                    .border_color(rgb(t.border))
                    .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(rgb(t.muted)).child("Auth"))
                    .child(
                        self.labeled(Icon::ChevronDown, label, toolbar::Style::Plain, cx, |this, event, _, _| {
                            let at = gpui::point(event.position.x, event.position.y + px(16.));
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

    /// Soft-tinted semantic status pill (`200 OK`), plus monospace latency and size.
    fn render_status_info(&self) -> Div {
        let t = &self.theme;
        if let Some(started) = self.active_send_started() {
            return div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(rgb(t.muted))
                .child(div().size(px(7.)).rounded_full().bg(rgb(t.focus_ring)))
                .child(format!("Sending… {:.1}s", started.elapsed().as_secs_f32()));
        }
        let Some(status) = &self.status_line else { return div() };
        let color = t.status_color(status.code);
        let pill = div()
            .flex_shrink_0()
            .px(px(8.))
            .py(px(2.))
            .rounded_full()
            .border_1()
            .border_color(gpui::rgba((color << 8) | 0x48))
            .bg(gpui::rgba((color << 8) | 0x1E))
            .text_color(rgb(color))
            .font_family(self.editor_font.clone())
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(11.5))
            .child(status.label.clone());
        let (font, fg, bg, border, shadow) = (self.ui_font.clone(), t.fg, t.surface, t.strong_border, t.popover_shadow());
        let timing = status.timing.map(|(total, waiting)| {
            let tip: SharedString = if waiting.is_zero() {
                format!("Total {} ms", total.as_millis()).into()
            } else {
                let download = total.saturating_sub(waiting);
                format!("TTFB {} ms  ·  download {} ms  ·  total {} ms", waiting.as_millis(), download.as_millis(), total.as_millis())
                    .into()
            };
            let font = font.clone();
            let shadow = shadow.clone();
            div()
                .id("timing")
                .flex_shrink_0()
                .font_family(self.editor_font.clone())
                .text_size(px(12.))
                .text_color(rgb(t.muted))
                .child(format!("{} ms", total.as_millis()))
                .tooltip(move |_, cx| cx.new(|_| toolbar::Tip::new(tip.clone(), font.clone(), fg, bg, border, shadow.clone())).into())
        });
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .min_w(px(0.))
            .child(pill)
            .children(timing)
            .children(status.size.map(|s| {
                div().flex_shrink_0().font_family(self.editor_font.clone()).text_size(px(12.)).text_color(rgb(t.muted)).child(human_size(s))
            }))
            .children(status.note.clone().map(|n| div().min_w(px(0.)).truncate().text_size(px(12.)).text_color(rgb(t.muted)).child(n)))
    }

    /// Tabs under `pane`; clicking one switches to it.
    pub(super) fn render_tabs(
        &self,
        pane: Pane,
        tabs: &[(&str, Option<usize>, bool)],
        active: usize,
        right: Option<Div>,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = &self.theme;
        let focused = self.pane == pane;
        div()
            .flex()
            .items_center()
            .gap(px(18.))
            .px(px(14.))
            .h(px(PANE_TAB_HEIGHT))
            .flex_shrink_0()
            .overflow_hidden()
            .border_b_1()
            .border_color(rgb(t.border))
            .children(tabs.iter().enumerate().map(|(i, &(label, count, dot))| {
                let on = i == active;
                div()
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .border_b_2()
                    .border_color(rgb(if on && focused {
                        t.focus_ring
                    } else if on {
                        t.muted
                    } else {
                        t.bg
                    }))
                    .when(on, |d| d.font_weight(FontWeight::MEDIUM))
                    .text_color(rgb(if on { t.fg } else { t.muted }))
                    .when(!on, |d| d.hover(|d| d.text_color(rgb(t.fg))))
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
                    .when_some(count.filter(|&n| n > 0), |d, n| {
                        d.child(
                            div()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded_full()
                                .bg(rgb(t.surface))
                                .font_family(self.editor_font.clone())
                                .text_size(px(10.5))
                                .text_color(rgb(t.muted))
                                .child(n.to_string()),
                        )
                    })
                    .when(dot, |d| d.child(div().size(px(6.)).rounded_full().bg(rgb(t.focus_ring))))
            }))
            .child(div().flex_1())
            .children(right)
    }

    /// The body type dropdown at the right of the Body tab.
    fn render_body_type(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.request_tab != RequestTab::Body {
            return None;
        }
        let t = &self.theme;
        let size = self.settings.ui_font_size;
        let short = self.body_type_name();
        let label: String = match short.as_str() {
            "json" => "JSON".into(),
            "text" => "Text".into(),
            "xml" => "XML".into(),
            "html" => "HTML".into(),
            "form" => "Form".into(),
            "multipart" => "Multipart · name=@file".into(),
            "none" => "No body".into(),
            other => other.into(),
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .px(px(8.))
                .py(px(2.))
                .rounded(px(5.))
                .border_1()
                .border_color(rgb(t.border))
                .bg(rgb(t.panel))
                .text_size(px(12.))
                .text_color(rgb(t.fg))
                .cursor_pointer()
                .hover(|d| d.bg(rgb(t.surface)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, _, cx| {
                        let at = gpui::point(event.position.x, event.position.y + px(16.));
                        this.open_body_menu(at);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(label)
                .child(Icon::ChevronDown.draw(size - 3., t.muted)),
        )
    }

    fn kbd_chip(&self, keys: &str) -> Div {
        let t = &self.theme;
        div()
            .px(px(6.))
            .py(px(1.))
            .rounded(px(4.))
            .bg(rgb(t.surface))
            .border_1()
            .border_color(rgb(t.border))
            .font_family(self.editor_font.clone())
            .text_size(px(11.))
            .text_color(rgb(t.muted))
            .child(keys.to_string())
    }

    /// Every tab closed: calm Bruno-style empty state card.
    fn render_no_tabs(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let find_key = if self.settings.vim { "Space ff" } else { "Ctrl-P" };
        let row = |button: Div, keys: &str| {
            div().flex().items_center().justify_between().gap(px(16.)).w(px(300.)).child(button).child(self.kbd_chip(keys))
        };
        div()
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .child(
                div()
                    .size(px(44.))
                    .mb(px(4.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(t.border))
                    .bg(rgb(t.panel))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Icon::Send.draw(18., t.muted)),
            )
            .child(div().font_weight(FontWeight::SEMIBOLD).text_color(rgb(t.fg)).child("No open requests"))
            .child(
                div()
                    .pb(px(8.))
                    .text_size(px(12.5))
                    .text_color(rgb(t.muted))
                    .child("Create a request, open one from the sidebar, or paste cURL."),
            )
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
                    self.labeled(Icon::Import, "Reopen last tab", toolbar::Style::Plain, cx, |this, _, _, _| this.reopen_tab()),
                    "Ctrl-Shift-T",
                ))
            })
    }

    /// Calm Bruno-style empty response state before the first send.
    fn render_hints(&self) -> Div {
        let t = &self.theme;
        let chips: &[(&str, &str)] = if self.settings.vim {
            &[("Ctrl-Enter", "Send"), ("Space ff", "Find"), ("Space fe", "Env"), (":help", "All keys")]
        } else {
            &[("Ctrl-Enter", "Send"), ("Ctrl-P", "Find"), ("Ctrl-E", "Env"), ("Ctrl-/", "Shortcuts")]
        };
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .child(
                div()
                    .size(px(44.))
                    .mb(px(2.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(t.border))
                    .bg(rgb(t.panel))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Icon::Send.draw(18., t.muted)),
            )
            .child(div().font_weight(FontWeight::SEMIBOLD).text_color(rgb(t.fg)).child("Hit Send to get a response"))
            .child(
                div()
                    .pb(px(6.))
                    .text_size(px(12.5))
                    .text_color(rgb(t.muted))
                    .child("Paste any cURL command into the URL bar to import it instantly."),
            )
            .child(div().flex().flex_wrap().justify_center().gap(px(12.)).children(chips.iter().map(|(keys, what)| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(self.kbd_chip(keys))
                    .child(div().text_size(px(12.)).text_color(rgb(t.muted)).child(*what))
            })))
    }

    /// While typing after `:`: what fits, above the command line, each
    /// command with what it does. The first is what Tab takes; clicking any row picks it.
    fn render_command_hints(&self, viewport_w: f32, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let width = (viewport_w - 16.).clamp(280., 560.);
        let rows = self.command_hints.iter().enumerate().map(|(i, item)| {
            let what = super::commands::COMMANDS.iter().find(|(name, _)| name == item).map(|(_, what)| *what);
            let chosen = item.clone();
            div()
                .flex()
                .items_center()
                .gap(px(14.))
                .px(px(10.))
                .py(px(3.))
                .cursor_pointer()
                .when(i == 0, |d| d.bg(rgb(t.selection)))
                .hover(|d| d.bg(rgb(t.selection)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.pick_command_hint(chosen.clone(), window, cx);
                        cx.notify();
                    }),
                )
                .child(div().min_w(px(120.)).flex_shrink_0().text_color(rgb(if i == 0 { t.fg } else { t.accent })).child(item.clone()))
                .children(what.map(|w| div().min_w(px(0.)).truncate().text_color(rgb(t.muted)).child(w)))
                .when(i == 0, |d| d.child(div().flex_1()).child(div().flex_shrink_0().text_color(rgb(t.muted)).child("Tab")))
        });
        div()
            .absolute()
            .bottom(px(26.))
            .left(px(8.))
            .w(px(width))
            .py(px(4.))
            .flex()
            .flex_col()
            .bg(rgb(t.surface))
            .border_1()
            .border_color(rgb(t.strong_border))
            .rounded(px(8.))
            .shadow(t.popover_shadow())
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

    pub(super) fn render_status(&self, viewport_w: f32, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let bar = div()
            .h(px(STATUS_BAR_HEIGHT))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(10.))
            .bg(rgb(t.panel))
            .border_t_1()
            .border_color(rgb(t.border))
            .text_size(px(11.5));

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
                None if !self.command_hints.is_empty() => div().relative().child(self.render_command_hints(viewport_w, cx)).child(bar),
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
            (Pane::Response, _, ResponseTab::Sent) => Some(&self.response_sent.editor),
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
        let breadcrumb = self.current.clone();

        let vim = self.settings.vim;
        bar.when(vim, |d| {
            d.child(
                div()
                    .px(px(6.))
                    .py(px(1.))
                    .rounded(px(4.))
                    .font_family(self.editor_font.clone())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(10.5))
                    .bg(rgb(mode_color))
                    .text_color(rgb(t.bg))
                    .child(mode_name),
            )
        })
        .child(div().flex_1().min_w(px(0.)).overflow_hidden().child(middle))
        .children(recording.map(|r| div().text_color(rgb(t.error)).child(r)))
        .when(!pending.is_empty(), |d| d.child(div().font_family(self.editor_font.clone()).text_color(rgb(t.muted)).child(pending)))
        .when(!self.trusted && self.has_scripts, |d| {
            d.child(
                div()
                    .px(px(6.))
                    .py(px(1.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .bg(gpui::rgba((t.warning << 8) | 0x1E))
                    .text_color(rgb(t.warning))
                    .hover(|s| s.opacity(0.85))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.run_command("trust", window, cx);
                            cx.notify();
                        }),
                    )
                    .child("Scripts off · Trust"),
            )
        })
        .children(
            breadcrumb.map(|id| div().max_w(px(260.)).truncate().font_family(self.editor_font.clone()).text_color(rgb(t.muted)).child(id)),
        )
    }

    pub(super) fn render_picker(&self, window_size: gpui::Size<gpui::Pixels>, cx: &mut Context<Self>) -> Option<Div> {
        let picker = self.picker.as_ref()?;
        let t = &self.theme;
        let win_w = f32::from(window_size.width);
        let win_h = f32::from(window_size.height);
        let width = (win_w - 32.).clamp(300., 620.);
        let top_pad = (win_h * 0.10).clamp(16., 64.);
        let max_list_h = (win_h - top_pad - 96.).max(140.);
        let first = picker.first_visible();
        let rows = picker.visible().enumerate().map(|(n, (item, selected, hits))| {
            let row = first + n;
            // Matched letters in the focus_ring colour so they stay clearly visible in Geist Dark & Light.
            let highlights: Vec<_> = item
                .label
                .char_indices()
                .enumerate()
                .filter(|(n, _)| hits.binary_search(n).is_ok())
                .map(|(_, (byte, ch))| {
                    (
                        byte..byte + ch.len_utf8(),
                        HighlightStyle {
                            color: Some(rgb(t.focus_ring).into()),
                            font_weight: Some(FontWeight::SEMIBOLD),
                            ..Default::default()
                        },
                    )
                })
                .collect();
            let label = StyledText::new(item.label.clone()).with_highlights(highlights);
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .mx(px(6.))
                .px(px(10.))
                .py(px(6.))
                .rounded(px(6.))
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
                .child(div().flex_1().min_w(px(0.)).truncate().text_size(px(12.5)).text_color(rgb(t.muted)).child(item.detail.clone()))
        });
        let rows: Vec<Div> = rows.collect();
        let empty = rows.is_empty();
        let close = |this: &mut Self, window: &mut Window| {
            let previewing = this.picker.as_ref().is_some_and(|p| p.kind == PickerKind::Theme);
            this.picker = None;
            if previewing {
                this.apply_theme(window.appearance());
            }
        };
        Some(
            super::menus::backdrop_scrim(cx, t.scrim(), close).flex().justify_center().pt(px(top_pad)).child(
                div()
                    .on_mouse_down(MouseButton::Left, cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()))
                    .h_auto()
                    .w(px(width))
                    .bg(rgb(t.surface))
                    .border_1()
                    .border_color(rgb(t.strong_border))
                    .rounded(px(10.))
                    .shadow(t.elevated_shadow())
                    .py(px(6.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(14.))
                            .py(px(8.))
                            .mb(px(4.))
                            .border_b_1()
                            .border_color(rgb(t.border))
                            .child(Icon::Search.draw(self.settings.ui_font_size, t.muted))
                            .child(div().text_color(rgb(t.fg)).child(picker.query.clone()))
                            .child(div().w(px(2.)).h(px(16.)).bg(rgb(t.focus_ring)))
                            .child(div().flex_1())
                            .child(
                                div()
                                    .px(px(7.))
                                    .py(px(1.))
                                    .rounded_full()
                                    .bg(rgb(t.panel))
                                    .border_1()
                                    .border_color(rgb(t.border))
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(t.muted))
                                    .child(picker.kind.title()),
                            )
                            .child(
                                div()
                                    .font_family(self.editor_font.clone())
                                    .text_size(px(11.5))
                                    .text_color(rgb(t.muted))
                                    .child(picker.match_count().to_string()),
                            ),
                    )
                    .child(
                        div()
                            .id("picker-rows")
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .max_h(px(max_list_h))
                            .overflow_y_scroll()
                            .when(empty, |d| d.child(div().px(px(14.)).py(px(10.)).text_color(rgb(t.muted)).child("No matching results")))
                            .children(rows),
                    ),
            ),
        )
    }
}

impl Render for Qurir {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let line_height = self.line_height();
        let height = f32::from(window.viewport_size().height);
        let url_bar_outer = self.request_bar_height() + 17.;
        // Top bar, tab strip, URL bar, pane tabs, status bar, and inner padding.
        let req_avail_h =
            (height - toolbar::TOP_BAR_HEIGHT - tabs::TAB_STRIP_HEIGHT - url_bar_outer - PANE_TAB_HEIGHT - STATUS_BAR_HEIGHT - 12.)
                .max(line_height);
        let resp_avail_h = (req_avail_h - toolbar::RESPONSE_TOOLBAR_HEIGHT).max(line_height);
        let pane_lines = (req_avail_h / line_height).floor().max(1.) as usize;
        let resp_lines = (resp_avail_h / line_height).floor().max(1.) as usize;
        let table_row_h = (line_height + 8.).round().max(30.);
        let table_lines = ((req_avail_h - table_row_h * 2.) / table_row_h).floor().max(1.) as usize;
        let width = f32::from(window.viewport_size().width);
        let right = width - if self.sidebar_open { self.sidebar_width } else { 0. };
        let request_width = right * self.request_share - 18.;
        let response_width = right * (1. - self.request_share) - 18.;
        let font_size = self.settings.editor_font_size;
        for p in [&mut self.body, &mut self.headers, &mut self.params] {
            let lines = if p.is_table() { table_lines } else { pane_lines };
            p.fit(request_width, lines, font_size);
        }
        for p in [&mut self.response, &mut self.response_headers, &mut self.response_sent] {
            p.fit(response_width, resp_lines, font_size);
        }
        // The auth fields sit under the type row.
        self.auth.fit(request_width, table_lines.saturating_sub(1).max(1), font_size);
        // Method, Send and Save take the rest of the request bar.
        self.url.fit((right - 260.).max(120.), 1, font_size);
        // Keep the environment modal's editor fitted to its 680px × 14-line box.
        if let Some(env) = &mut self.env_editor {
            env.text.fit(env_editor::ENV_EDITOR_WIDTH - 16., env_editor::ENV_EDITOR_LINES, font_size);
        }
        let row_h = self.sidebar_row_height();
        let chains_h = if self.workspace.chains.is_empty() {
            0.
        } else if self.chains_open {
            row_h * (1 + self.workspace.chains.len().min(6)) as f32 + 2.
        } else {
            row_h + 2.
        };
        let sidebar_rows = ((height - toolbar::TOP_BAR_HEIGHT - tabs::TAB_STRIP_HEIGHT - STATUS_BAR_HEIGHT - chains_h - 12.) / row_h)
            .floor()
            .max(1.) as usize;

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
        let binary_or_spilled = self.last.as_ref().is_some_and(|l| match l.response.bytes() {
            None => true,
            Some(bytes) => pretty::detect(l.response.content_type(), bytes) == BodyKind::Binary,
        });
        let response_area = match self.response_tab {
            ResponseTab::Body if nothing_yet => self.render_text_area(Pane::Response, &self.response, cx).child(self.render_hints()),
            ResponseTab::Body if binary_or_spilled => self.render_text_area(Pane::Response, &self.response, cx).child(
                div().absolute().top(px(line_height * 2. + 14.)).left(px(54.)).child(self.labeled(
                    Icon::Download,
                    "Save to a file…",
                    toolbar::Style::Primary,
                    cx,
                    |this, _, _, cx| this.browse(dialogs::Browse::SaveResponse, cx),
                )),
            ),
            ResponseTab::Body => self.render_text_area(Pane::Response, &self.response, cx),
            ResponseTab::Headers => self.render_text_area(Pane::Response, &self.response_headers, cx),
            ResponseTab::Sent => self.render_text_area(Pane::Response, &self.response_sent, cx),
        };
        let response_area = response_area.children(self.render_find_bar(Pane::Response, cx));
        let status = self.render_status_info();

        let request_tab = self.request_tab.index();
        let auth_on = !matches!(self.auth_kind.as_str(), "inherit" | "none");
        let request_tabs: [(&str, Option<usize>, bool); 4] = [
            ("Body", None, false),
            ("Headers", Some(Self::row_count(&self.headers)), false),
            ("Params", Some(Self::row_count(&self.params)), false),
            ("Auth", None, auth_on),
        ];
        let request_right =
            div().flex().items_center().gap(px(6.)).children(self.render_body_type(cx)).children(self.render_table_toggle(cx));
        let response_tab = self.response_tab.index();
        let response_tabs: [(&str, Option<usize>, bool); 3] =
            [("Response", None, false), ("Headers", Some(Self::row_count(&self.response_headers)), false), ("Sent", None, false)];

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
                                            .child(self.render_tabs(Pane::Request, &request_tabs, request_tab, Some(request_right), cx))
                                            .child(request_area)
                                            .child(self.split_grip(cx)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .flex()
                                            .flex_col()
                                            .child(self.render_tabs(Pane::Response, &response_tabs, response_tab, Some(status), cx))
                                            .child(self.render_response_toolbar(cx))
                                            .child(response_area),
                                    ),
                            )
                        },
                    )),
            )
            .child(self.render_status(width, cx))
            .children(self.render_settings(window.viewport_size(), cx))
            .children(self.render_env_editor(window.viewport_size(), cx))
            .children(self.render_variable_tip(window.viewport_size()))
            .children(self.render_overlay(window.viewport_size(), cx))
            .children(self.render_picker(window.viewport_size(), cx))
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

const PANE_TAB_HEIGHT: f32 = 36.;
const STATUS_BAR_HEIGHT: f32 = 24.;
