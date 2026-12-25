//! Find and replace in the focused text (Ctrl-F, Ctrl-H), like VS Code's.
//!
//! Typing searches as you go; Enter / Shift-Enter step through matches;
//! with the replace row, Enter replaces and Ctrl-Alt-Enter (or the button)
//! replaces all. Esc closes. The match count is cached and only redone when
//! the text, the search or the cursor changes, so a big response doesn't
//! slow typing.

use super::*;
use crate::cmdline::CommandLine;
use qurir_vim::MATCH_LIMIT;

pub(super) struct FindBar {
    /// The pane it searches.
    pub pane: Pane,
    pub query: CommandLine,
    pub replace: Option<CommandLine>,
    /// Typing goes to the replace field.
    pub in_replace: bool,
    /// Keys go to the bar (a click in the text gives them back to the editor).
    pub focused: bool,
    /// The last count, so a redraw doesn't search again.
    count: Option<(CountKey, (Option<usize>, usize))>,
}

/// What a count depends on: text version, cursor and query.
type CountKey = (u64, Pos, String);

impl Qurir {
    /// Ctrl-F (`replace` false) or Ctrl-H. The selection, if any, is what to find.
    pub(super) fn open_find(&mut self, replace: bool) {
        let (pane, rt, st) = (self.pane, self.request_tab, self.response_tab);
        let Some(p) = self.text_pane_mut(pane, rt, st) else { return };
        let selected = p.editor.selected_text().filter(|s| !s.contains('\n') && !s.is_empty());
        let read_only = p.editor.is_read_only();
        let query = match (selected, self.find.take()) {
            (Some(text), _) => text,
            (None, Some(old)) => old.query.text().to_string(),
            (None, None) => String::new(),
        };
        self.find = Some(FindBar {
            pane,
            query: CommandLine::new(query),
            replace: (replace && !read_only).then(|| CommandLine::new("")),
            in_replace: false,
            focused: true,
            count: None,
        });
        self.find_changed(true);
    }

    /// Keys while the find bar has focus. Returns false for keys it leaves
    /// to the rest of the app (Ctrl-Enter still sends).
    pub(super) fn find_key(&mut self, key: KeyPress) -> bool {
        let Some(find) = self.find.as_mut() else { return false };
        match (key.key, key.ctrl, key.shift) {
            (Key::Esc, ..) => {
                self.find = None;
                return true;
            }
            (Key::Enter, true, _) => return false,
            (Key::Enter, false, shift) if !find.in_replace => self.find_step(!shift),
            (Key::Enter, false, _) => self.replace_one(),
            (Key::Tab | Key::BackTab, false, _) if find.replace.is_some() => find.in_replace = !find.in_replace,
            (Key::Char('f'), true, _) => find.in_replace = false,
            (Key::Char('h'), true, _) => {
                if find.replace.is_none() && !self.find_target_read_only() {
                    if let Some(find) = self.find.as_mut() {
                        find.replace = Some(CommandLine::new(""));
                        find.in_replace = true;
                    }
                }
            }
            _ => {
                let field = if find.in_replace { find.replace.as_mut() } else { Some(&mut find.query) };
                let Some(field) = field else { return true };
                let before = field.text().to_string();
                let _ = field.handle(key);
                let changed = field.text() != before;
                if changed && !find.in_replace {
                    self.find_changed(true);
                }
            }
        }
        true
    }

    fn find_target_read_only(&mut self) -> bool {
        let Some(pane) = self.find.as_ref().map(|f| f.pane) else { return true };
        let (rt, st) = (self.request_tab, self.response_tab);
        self.text_pane_mut(pane, rt, st).is_none_or(|p| p.editor.is_read_only())
    }

    /// The search text changed: search for it from where the cursor is.
    fn find_changed(&mut self, here: bool) {
        let Some(find) = self.find.as_ref() else { return };
        let (pane, query) = (find.pane, find.query.text().to_string());
        let (rt, st) = (self.request_tab, self.response_tab);
        let Some(p) = self.text_pane_mut(pane, rt, st) else { return };
        p.editor.set_search(&query);
        if !query.is_empty() {
            p.editor.find_next(true, here);
        }
    }

    pub(super) fn find_step(&mut self, forward: bool) {
        let Some(pane) = self.find.as_ref().map(|f| f.pane) else { return };
        let (rt, st) = (self.request_tab, self.response_tab);
        if let Some(p) = self.text_pane_mut(pane, rt, st) {
            p.editor.find_next(forward, false);
        }
    }

    pub(super) fn replace_one(&mut self) {
        let Some((pane, with)) = self.find.as_ref().and_then(|f| Some((f.pane, f.replace.as_ref()?.text().to_string()))) else { return };
        let (rt, st) = (self.request_tab, self.response_tab);
        if let Some(p) = self.text_pane_mut(pane, rt, st) {
            p.editor.replace_match(&with);
        }
    }

    pub(super) fn replace_all(&mut self) {
        let Some((pane, with)) = self.find.as_ref().and_then(|f| Some((f.pane, f.replace.as_ref()?.text().to_string()))) else { return };
        let (rt, st) = (self.request_tab, self.response_tab);
        let Some(p) = self.text_pane_mut(pane, rt, st) else { return };
        let n = p.editor.replace_all(&with);
        self.info(format!("Replaced {n} match{}", if n == 1 { "" } else { "es" }));
    }

    /// "3 of 12", worked out again only when something it depends on changed.
    fn find_count(&mut self) -> (Option<usize>, usize) {
        let Some(find) = self.find.as_ref() else { return (None, 0) };
        let (pane, query) = (find.pane, find.query.text().to_string());
        let (rt, st) = (self.request_tab, self.response_tab);
        let Some(p) = self.text_pane_mut(pane, rt, st) else { return (None, 0) };
        let key = (p.editor.version(), p.editor.cursor(), query);
        if let Some((seen, count)) = self.find.as_ref().and_then(|f| f.count.as_ref()) {
            if *seen == key {
                return *count;
            }
        }
        let Some(p) = self.text_pane_mut(pane, rt, st) else { return (None, 0) };
        let count = p.editor.match_count();
        if let Some(find) = self.find.as_mut() {
            find.count = Some((key, count));
        }
        count
    }

    /// The bar, at the top right of the pane it searches.
    pub(super) fn render_find_bar(&mut self, pane: Pane, cx: &mut Context<Self>) -> Option<Div> {
        if self.find.as_ref()?.pane != pane {
            return None;
        }
        let (current, total) = self.find_count();
        let find = self.find.as_ref()?;
        let t = &self.theme;
        let size = self.settings.ui_font_size;
        let count = match (current, total) {
            (_, 0) if find.query.text().is_empty() => String::new(),
            (_, 0) => "No results".into(),
            (_, n) if n > MATCH_LIMIT => format!("{MATCH_LIMIT}+"),
            (Some(i), n) => format!("{i} of {n}"),
            (None, n) => format!("{n} found"),
        };
        let no_match = total == 0 && !find.query.text().is_empty();
        let field = |line: &CommandLine, placeholder: &'static str, focused: bool| {
            let (before, after) = line.split();
            div()
                .w(px(190.))
                .h(px(size + 10.))
                .px(px(6.))
                .flex()
                .items_center()
                .overflow_hidden()
                .rounded(px(5.))
                .bg(rgb(t.bg))
                .border_1()
                .border_color(rgb(if focused { t.focus_ring } else { t.border }))
                .when(line.text().is_empty() && !focused, |d| d.text_color(rgb(t.muted)).child(placeholder))
                .when(!line.text().is_empty() || focused, |d| {
                    d.child(before.to_string())
                        .when(focused, |d| d.child(div().w(px(2.)).h(px(size)).bg(rgb(t.cursor))))
                        .child(after.to_string())
                })
        };
        let in_replace = find.in_replace && find.focused;
        let in_find = !find.in_replace && find.focused;
        let find_row = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(field(&find.query, "Find", in_find).when(no_match, |d| d.border_color(rgb(t.error))))
            .child(div().min_w(px(64.)).text_color(rgb(if no_match { t.error } else { t.muted })).child(count))
            .child(self.icon_button(Icon::ArrowUp, "Previous match  Shift-Enter", cx, |this, _, _, _| this.find_step(false)))
            .child(self.icon_button(Icon::ArrowDown, "Next match  Enter", cx, |this, _, _, _| this.find_step(true)))
            .child(self.icon_button(Icon::X, "Close  Esc", cx, |this, _, _, _| this.find = None));
        let replace_row = find.replace.as_ref().map(|replace| {
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(field(replace, "Replace", in_replace))
                .child(self.labeled(Icon::Replace, "Replace", toolbar::Style::Flat, cx, |this, _, _, _| this.replace_one()))
                .child(self.labeled(Icon::ReplaceAll, "All", toolbar::Style::Flat, cx, |this, _, _, _| this.replace_all()))
        });
        Some(
            div()
                .absolute()
                .top(px(6.))
                .right(px(12.))
                .p(px(8.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .bg(rgb(t.surface))
                .border_1()
                .border_color(rgb(t.strong_border))
                .rounded(px(8.))
                .shadow(t.popover_shadow())
                .font_family(self.ui_font.clone())
                .text_size(px(size - 1.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        if let Some(find) = &mut this.find {
                            find.focused = true;
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(find_row)
                .children(replace_row),
        )
    }
}
