//! Tabs: several requests open at once, each keeping its unsaved edits and
//! its last response.
//!
//! Only the active tab lives in the editors. Switching away stashes its
//! response (unsaved edits already go to `drafts`, or to the tab itself
//! for a request that was never saved). Memory stays bounded: at most
//! [`MAX_TABS`] tabs, and a stashed response bigger than
//! [`MAX_STASHED_RESPONSE`] is dropped (send again to see it).

use super::*;

pub(super) const MAX_TABS: usize = 20;
const MAX_CLOSED: usize = 20;
/// Edits kept with a closed tab, so Ctrl-Shift-T brings them back. Bigger
/// ones (a huge pasted body) are let go.
const MAX_CLOSED_DRAFT: usize = 256 * 1024;
/// Response text kept for a tab in the background.
const MAX_STASHED_RESPONSE: usize = 2 * 1024 * 1024;

#[derive(Default)]
pub(super) struct OpenTab {
    /// Stable identity of this tab while open (routes in-flight HTTP sends).
    pub tab_id: u64,
    /// `None` for a request not saved yet.
    pub id: Option<String>,
    /// A never-saved request's text while another tab is active.
    pub draft: Option<RequestText>,
    pub view: Option<ResponseView>,
}

impl OpenTab {
    pub(super) fn new(tab_id: u64) -> Self {
        Self { tab_id, ..Default::default() }
    }
}

/// A closed tab, for Ctrl-Shift-T: which request, and the edits it had.
pub(super) struct ClosedTab {
    id: Option<String>,
    draft: Option<RequestText>,
}

impl RequestText {
    fn size(&self) -> usize {
        [&self.url, &self.headers, &self.params, &self.body, &self.auth].iter().map(|s| s.len()).sum()
    }
}

/// The response panes of a tab in the background.
pub(super) struct ResponseView {
    pub text: String,
    pub language: Language,
    pub headers: String,
    pub sent_text: String,
    pub raw: bool,
    pub status: Option<StatusInfo>,
    pub last: Option<LastResponse>,
}

impl Qurir {
    /// After `current` changes in place (open, save, rename), the active
    /// tab follows it.
    pub(super) fn sync_active_tab(&mut self) {
        let current = self.current.clone();
        match self.tabs.get_mut(self.active_tab) {
            Some(tab) => tab.id = current,
            // Every tab was closed, and a request opened: it gets one.
            None if current.is_some() => {
                let tab_id = self.alloc_tab_id();
                self.tabs.push(OpenTab { tab_id, id: current, ..Default::default() });
                self.active_tab = 0;
            }
            None => {}
        }
    }

    /// Where a new tab goes: after the active one.
    fn insert_tab(&mut self) {
        self.stash_active();
        let at = if self.tabs.is_empty() { 0 } else { self.active_tab + 1 };
        let tab_id = self.alloc_tab_id();
        self.tabs.insert(at, OpenTab::new(tab_id));
        self.active_tab = at;
        self.trim_tabs();
    }

    /// Open a request in its tab: the one it already has, or a new one.
    /// `None` always opens a new blank tab (the + button, Ctrl-T).
    pub(super) fn open_in_tab(&mut self, id: Option<String>) {
        self.closing_tab = None;
        if let Some(i) = id.as_ref().and_then(|id| self.tabs.iter().position(|t| t.id.as_ref() == Some(id))) {
            return self.switch_tab(i);
        }
        // A saved request opened from a blank, untouched tab goes there
        // rather than leaving the blank one behind.
        let blank = id.is_some() && self.tabs.get(self.active_tab).is_some_and(|t| t.id.is_none()) && !self.is_dirty();
        if !blank {
            self.insert_tab();
        }
        self.open_request(id);
        self.clear_response();
    }

    /// A blank request to fill in: the active tab if it's blank and
    /// untouched, else a new tab.
    pub(super) fn open_blank(&mut self) {
        let blank = self.tabs.get(self.active_tab).is_some_and(|t| t.id.is_none()) && !self.is_dirty();
        if !blank {
            self.open_in_tab(None);
        }
    }

    pub(super) fn switch_tab(&mut self, index: usize) {
        self.closing_tab = None;
        if index == self.active_tab || index >= self.tabs.len() {
            return;
        }
        self.stash_active();
        self.active_tab = index;
        self.load_active();
    }

    /// Ctrl-Tab / Ctrl-Shift-Tab.
    pub(super) fn cycle_tab(&mut self, forward: bool) {
        let len = self.tabs.len();
        if len > 1 {
            let next = if forward { (self.active_tab + 1) % len } else { (self.active_tab + len - 1) % len };
            self.switch_tab(next);
        }
    }

    /// Close a tab. One with unsaved changes asks first: closing it again
    /// drops them.
    pub(super) fn close_tab(&mut self, index: usize) {
        let Some(tab) = self.tabs.get(index) else { return };
        let dirty = if index == self.active_tab {
            self.is_dirty()
        } else {
            tab.draft.is_some() || tab.id.as_ref().is_some_and(|id| self.drafts.contains_key(id))
        };
        if dirty && self.closing_tab != Some(index) {
            self.closing_tab = Some(index);
            let name = tab.id.clone().unwrap_or_else(|| "this new request".into());
            return self
                .info(format!("{name} has unsaved changes. Close it again anyway (Ctrl-Shift-T brings it back), or Ctrl-S to save"));
        }
        self.closing_tab = None;
        // The edits go with the closed tab (not lost: Ctrl-Shift-T).
        let active_draft = (index == self.active_tab && dirty).then(|| self.current_text());
        let tab = self.tabs.remove(index);
        self.in_flight.remove(&tab.tab_id);
        let saved_draft = tab.id.as_ref().and_then(|id| self.drafts.remove(id));
        let draft = active_draft.or(tab.draft).or(saved_draft).filter(|d| d.size() <= MAX_CLOSED_DRAFT);
        self.closed_tabs.push(ClosedTab { id: tab.id, draft });
        if self.closed_tabs.len() > MAX_CLOSED {
            self.closed_tabs.remove(0);
        }
        if self.tabs.is_empty() {
            // No tabs: the editors empty out, and "No open requests" shows.
            self.active_tab = 0;
            self.current = None;
            self.open_request(None);
            self.clear_response();
            if matches!(self.pane, Pane::Url | Pane::Request | Pane::Response) {
                self.pane = if self.sidebar_open { Pane::Sidebar } else { Pane::Url };
            }
        } else if index == self.active_tab {
            self.active_tab = index.min(self.tabs.len() - 1);
            // The closed tab's text is not kept anywhere.
            self.current = None;
            self.load_active();
        } else if index < self.active_tab {
            self.active_tab -= 1;
        }
    }

    /// Ctrl-Shift-T: the last closed tab, if its request still exists.
    pub(super) fn reopen_tab(&mut self) {
        while let Some(closed) = self.closed_tabs.pop() {
            if closed.id.as_ref().is_some_and(|id| self.workspace.request(id).is_none()) {
                continue; // deleted since
            }
            let open = closed.id.as_ref().and_then(|id| self.tabs.iter().position(|t| t.id.as_ref() == Some(id)));
            if let Some(i) = open {
                // Opened again meanwhile: go there, keeping what's there.
                return self.switch_tab(i);
            }
            // Always a tab of its own (not the blank one, which may be in use).
            self.insert_tab();
            self.open_request(closed.id);
            self.clear_response();
            if let Some(draft) = closed.draft {
                self.show_request_text(&draft);
                self.info("Reopened with its unsaved changes");
            }
            return;
        }
        self.info("No closed tabs");
    }

    /// A request was deleted or renamed: tabs follow.
    pub(super) fn retarget_tabs(&mut self, old: &str, new: Option<&str>) {
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if tab.id.as_deref() == Some(old) && i != self.active_tab {
                tab.id = new.map(str::to_string);
                if new.is_none() {
                    tab.view = None;
                }
            }
        }
        if new.is_none() {
            // Tabs of a deleted request close (the active one has already
            // moved to a neighbour).
            let active = self.tabs.get(self.active_tab).map(|t| t.id.clone());
            self.tabs.retain(|t| t.id.is_some() || t.draft.is_some());
            if self.tabs.is_empty() {
                let tab_id = self.alloc_tab_id();
                self.tabs.push(OpenTab::new(tab_id));
            }
            self.active_tab = active.and_then(|a| self.tabs.iter().position(|t| t.id == a)).unwrap_or(0);
        }
    }

    /// Put the active tab's response (and a new request's text) aside.
    fn stash_active(&mut self) {
        let unsaved = self.current.is_none() && self.is_dirty();
        let draft = unsaved.then(|| self.current_text());
        let view = self.take_response();
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.draft = draft;
            tab.view = view;
        }
    }

    /// Bring the active tab into the editors.
    fn load_active(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else { return };
        let (id, draft, view) = (tab.id.clone(), tab.draft.take(), tab.view.take());
        self.open_request(id);
        if let Some(draft) = draft {
            self.show_request_text(&draft);
        }
        match view {
            Some(view) => self.put_response(view),
            None => self.clear_response(),
        }
    }

    /// The response panes as they are, emptied. Big responses aren't kept.
    fn take_response(&mut self) -> Option<ResponseView> {
        let shown = self.last.is_some() || self.status_line.is_some();
        let text = self.response.text();
        if !shown || text.len() > MAX_STASHED_RESPONSE {
            self.clear_response();
            return None;
        }
        let view = ResponseView {
            text,
            language: self.response.language,
            headers: self.response_headers.text(),
            sent_text: self.response_sent.text(),
            raw: self.response_raw,
            status: self.status_line.take(),
            // A spilled (huge) body stays only while its tab is active.
            last: self.last.take().filter(|l| l.response.bytes().is_some()),
        };
        self.clear_response();
        Some(view)
    }

    pub(super) fn put_response(&mut self, view: ResponseView) {
        self.response.editor.set_text(&view.text);
        self.response.language = view.language;
        self.response_headers.editor.set_text(&view.headers);
        self.response_sent.editor.set_text(&view.sent_text);
        self.response_raw = view.raw;
        self.status_line = view.status;
        self.last = view.last;
    }

    pub(super) fn clear_response(&mut self) {
        self.response.editor.set_text("");
        self.response.language = Language::Plain;
        self.response_headers.editor.set_text("");
        self.response_sent.editor.set_text("");
        self.response_raw = false;
        self.status_line = None;
        self.last = None;
        self.find = None;
    }

    /// Over the limit: close the oldest tab that has nothing unsaved.
    fn trim_tabs(&mut self) {
        while self.tabs.len() > MAX_TABS {
            let active = self.active_tab;
            let clean = (0..self.tabs.len()).find(|&i| {
                let t = &self.tabs[i];
                i != active
                    && !self.in_flight.contains_key(&t.tab_id)
                    && t.draft.is_none()
                    && !t.id.as_ref().is_some_and(|id| self.drafts.contains_key(id))
            });
            let Some(i) = clean else { break };
            self.tabs.remove(i);
            if i < self.active_tab {
                self.active_tab -= 1;
            }
        }
    }

    /// The strip above the request bar.
    pub(super) fn render_tab_strip(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let size = self.settings.ui_font_size;
        let tabs = self.tabs.iter().enumerate().map(|(i, tab)| {
            let active = i == self.active_tab;
            let entry = tab.id.as_deref().and_then(|id| self.workspace.request(id));
            let method = if active {
                self.method.clone()
            } else {
                entry.and_then(|e| e.file.http.as_ref().map(|h| h.method.clone())).unwrap_or_else(|| "GET".into())
            };
            let name = match &tab.id {
                Some(id) => id.rsplit('/').next().unwrap_or(id).to_string(),
                None => "New request".into(),
            };
            let dirty = if active {
                self.is_dirty()
            } else {
                tab.draft.is_some() || tab.id.as_ref().is_some_and(|id| self.drafts.contains_key(id))
            };
            let sending_tab = self.in_flight.contains_key(&tab.tab_id);
            let tab_group = SharedString::from(format!("tab-{i}"));
            div()
                .id(("tab", i))
                .group(tab_group.clone())
                .flex()
                .items_center()
                .gap(px(7.))
                .h_full()
                .pl(px(12.))
                .pr(px(8.))
                .max_w(px(210.))
                .flex_shrink_0()
                .border_r_1()
                .border_color(rgb(t.border))
                .relative()
                // Active tab blends into the request workspace with a calm top accent bar.
                .when(active, |d| d.bg(rgb(t.bg)).child(div().absolute().top_0().left_0().right_0().h(px(2.)).bg(rgb(t.focus_ring))))
                .when(!active, |d| d.hover(|d| d.bg(rgb(t.surface))))
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.switch_tab(i);
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.close_tab(i);
                        cx.notify();
                    }),
                )
                .when(sending_tab, |d| d.child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(rgb(t.focus_ring))))
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(self.editor_font.clone())
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_size(px(10.5))
                        .text_color(rgb(t.method_color(&method)))
                        .child(short_method(&method)),
                )
                .child(
                    div()
                        .min_w(px(0.))
                        .truncate()
                        .when(active, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                        .text_color(rgb(if active { t.fg } else { t.muted }))
                        .when(tab.id.is_none(), |d| d.italic())
                        .child(name),
                )
                // Dirty dot swaps cleanly to a close `×` icon on hover so dirty tabs stay easy to close.
                .child(
                    div()
                        .relative()
                        .size(px(18.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .hover(|d| d.bg(rgb(t.selection)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.close_tab(i);
                                cx.notify();
                            }),
                        )
                        .when(dirty, |d| {
                            let g = tab_group.clone();
                            d.child(div().size(px(7.)).rounded_full().bg(rgb(t.warning)).group_hover(g, |s| s.opacity(0.)))
                        })
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(dirty || !active, |d| d.opacity(0.).group_hover(tab_group, |s| s.opacity(1.)))
                                .child(Icon::X.draw(size - 2.5, t.muted)),
                        ),
                )
        });
        div()
            .h(px(TAB_STRIP_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .bg(rgb(t.panel))
            .border_b_1()
            .border_color(rgb(t.border))
            .child(div().id("tab-strip").flex_shrink_1().min_w(px(0.)).h_full().flex().items_center().overflow_x_scroll().children(tabs))
            .child(div().flex_shrink_0().px(px(6.)).child(self.icon_button(Icon::Plus, "New tab  Ctrl-T", cx, |this, _, _, _| {
                this.open_in_tab(None);
                this.move_pane(Pane::Url);
            })))
            .child(div().flex_1())
    }
}

pub(super) const TAB_STRIP_HEIGHT: f32 = 38.;
