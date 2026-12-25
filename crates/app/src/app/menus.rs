//! Dropdowns and right-click menus. One is open at a time; a click outside
//! it, or Esc, closes it. Up/Down (or j/k) and Enter work too.

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MenuAction {
    /// Run a `:` command.
    Run(String),
    /// Open the command line with this typed, for a name or a path.
    Prompt(String),
    /// A Windows file or folder dialog.
    Browse(dialogs::Browse),
    Cut(Pane),
    Copy(Pane),
    Paste(Pane),
    SelectAll(Pane),
    /// Ask again before deleting this request.
    ConfirmDelete(String),
    /// Ask again before deleting this environment.
    ConfirmDeleteEnv(String),
    /// Initialize a non-empty folder as a workspace after confirmation.
    InitWorkspace(PathBuf),
    /// Fold or unfold every folder in the sidebar.
    CollapseAllFolders(bool),
    /// Open a saved sample in the response pane.
    ShowSample(usize),
    PickNoEnvironment,
    Close,
}

pub(super) struct MenuItem {
    pub icon: Option<Icon>,
    /// Text colour, e.g. a method's.
    pub color: Option<u32>,
    pub label: String,
    /// Shown dimmed on the right: a shortcut.
    pub hint: &'static str,
    pub action: MenuAction,
    /// Drawn in the error colour (delete).
    pub danger: bool,
}

impl MenuItem {
    fn new(label: impl Into<String>, action: MenuAction) -> Self {
        Self { icon: None, color: None, label: label.into(), hint: "", action, danger: false }
    }
    fn color(mut self, color: u32) -> Self {
        self.color = Some(color);
        self
    }
    fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    fn hint(mut self, hint: &'static str) -> Self {
        self.hint = hint;
        self
    }
    fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
}

pub(super) struct PopupMenu {
    /// Top-left corner, in window pixels.
    pub at: gpui::Point<gpui::Pixels>,
    pub title: Option<String>,
    pub items: Vec<MenuItem>,
    pub selected: usize,
}

const MENU_WIDTH: f32 = 260.;

impl Qurir {
    fn open_menu(&mut self, at: gpui::Point<gpui::Pixels>, title: Option<String>, items: Vec<MenuItem>) {
        self.menu = Some(PopupMenu { at, title, items, selected: 0 });
    }

    /// The method button's list.
    pub(super) fn open_method_menu(&mut self, at: gpui::Point<gpui::Pixels>) {
        let items = crate::form::METHODS
            .iter()
            .map(|m| MenuItem::new(*m, MenuAction::Run(format!("method {m}"))).color(self.theme.method_color(m)))
            .collect();
        self.open_menu(at, None, items);
        let current = crate::form::METHODS.iter().position(|m| *m == self.method).unwrap_or(0);
        if let Some(menu) = &mut self.menu {
            menu.selected = current;
        }
    }

    /// The sidebar's `+`.
    pub(super) fn open_new_menu(&mut self, at: gpui::Point<gpui::Pixels>) {
        let items = vec![
            MenuItem::new("New request…", MenuAction::Prompt("new ".into())).icon(Icon::FilePlus),
            MenuItem::new("New folder / request…", MenuAction::Prompt("new folder/".into())).icon(Icon::Folder),
            MenuItem::new("Import from Postman…", MenuAction::Browse(dialogs::Browse::Import)).icon(Icon::Import),
            MenuItem::new("Export to Postman…", MenuAction::Browse(dialogs::Browse::Export)).icon(Icon::Export),
        ];
        self.open_menu(at, None, items);
    }

    /// The environment name in the top bar: switch, add, edit.
    pub(super) fn open_env_menu(&mut self, at: gpui::Point<gpui::Pixels>) {
        let current = self.environment.clone();
        let mut items: Vec<MenuItem> = self
            .workspace
            .environments
            .iter()
            .map(|e| {
                let name = e.file.name.clone();
                let mut item = MenuItem::new(name.clone(), MenuAction::Run(format!("env {name}")));
                if let Some(color) = e.file.color.as_deref().and_then(|c| self.theme.env_color(c)) {
                    item = item.color(color);
                }
                if current.as_deref() == Some(name.as_str()) {
                    item.icon(Icon::Check)
                } else {
                    item
                }
            })
            .collect();
        let none = MenuItem::new("No environment", MenuAction::PickNoEnvironment);
        items.push(if current.is_none() { none.icon(Icon::Check) } else { none });
        items.push(MenuItem::new("New environment…", MenuAction::Prompt("env new ".into())).icon(Icon::Plus));
        if let Some(name) = current {
            items.push(MenuItem::new(format!("Edit {name}…"), MenuAction::Run("env edit".into())).icon(Icon::Pencil));
            items.push(MenuItem::new("Colour…", MenuAction::Prompt("envcolor ".into())).icon(Icon::Palette));
            items.push(MenuItem::new(format!("Delete {name}…"), MenuAction::ConfirmDeleteEnv(name)).icon(Icon::Trash).danger());
        }
        self.open_menu(at, Some("Environment".into()), items);
        if let Some(menu) = &mut self.menu {
            menu.selected = menu.items.iter().position(|i| i.icon == Some(Icon::Check)).unwrap_or(0);
        }
    }

    /// The Body tab's body-type dropdown.
    pub(super) fn open_body_menu(&mut self, at: gpui::Point<gpui::Pixels>) {
        let current = self.body_type_name();
        let items = BODY_TYPES
            .iter()
            .map(|(short, _)| {
                let label = match *short {
                    "json" => "JSON",
                    "text" => "Plain text",
                    "xml" => "XML",
                    "html" => "HTML",
                    "form" => "Form URL-encoded",
                    "multipart" => "Multipart form (files)",
                    "none" => "No body",
                    other => other,
                };
                let item = MenuItem::new(label, MenuAction::Run(format!("body {short}")));
                if *short == current {
                    item.icon(Icon::Check)
                } else {
                    item
                }
            })
            .collect();
        self.open_menu(at, Some("Body type".into()), items);
        if let Some(menu) = &mut self.menu {
            menu.selected = BODY_TYPES.iter().position(|(short, _)| *short == current).unwrap_or(0);
        }
    }

    /// The response bar's Samples dropdown: view a saved sample or save the current response.
    pub(super) fn open_samples_menu(&mut self, at: gpui::Point<gpui::Pixels>) {
        let mut items: Vec<MenuItem> = self
            .current
            .as_deref()
            .and_then(|id| self.workspace.request(id))
            .map(|entry| {
                entry
                    .file
                    .samples
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let status = if s.response.status == 0 { String::new() } else { format!("{} · ", s.response.status) };
                        MenuItem::new(format!("{status}{}", s.name), MenuAction::ShowSample(i)).icon(Icon::Bookmark)
                    })
                    .collect()
            })
            .unwrap_or_default();
        if self.last.is_some() && self.current.is_some() {
            items.push(MenuItem::new("Save current response…", MenuAction::Run("sample".into())).icon(Icon::Plus));
        }
        if !items.is_empty() {
            self.open_menu(at, Some("Samples".into()), items);
        }
    }

    /// Right-click on a folder in the sidebar.
    pub(super) fn open_folder_menu(&mut self, folder: String, at: gpui::Point<gpui::Pixels>) {
        let items = vec![
            MenuItem::new("New request in folder…", MenuAction::Prompt(format!("new {folder}/"))).icon(Icon::FilePlus),
            MenuItem::new("Collapse all folders", MenuAction::CollapseAllFolders(true)).icon(Icon::ChevronRight),
            MenuItem::new("Expand all folders", MenuAction::CollapseAllFolders(false)).icon(Icon::ChevronDown),
        ];
        self.open_menu(at, Some(format!("{folder}/")), items);
    }

    /// Ask before creating `opencollection.yml` inside a non-empty folder.
    pub(super) fn confirm_init_workspace(&mut self, dir: PathBuf) {
        let name = dir.file_name().map_or("this folder".into(), |n| n.to_string_lossy().into_owned());
        let items = vec![
            MenuItem::new(format!("Initialize {name} as a workspace"), MenuAction::InitWorkspace(dir)).icon(Icon::FolderOpen),
            MenuItem::new("Cancel", MenuAction::Close).icon(Icon::X),
        ];
        let at = gpui::point(px(240.), px(90.));
        self.open_menu(at, Some(format!("{name} isn't empty — create workspace files here?")), items);
        if let Some(menu) = &mut self.menu {
            menu.selected = 1;
        }
    }

    pub(super) fn confirm_delete_env(&mut self, name: String, at: gpui::Point<gpui::Pixels>) {
        let items = vec![
            MenuItem::new(format!("Delete {name}"), MenuAction::Run(format!("env delete {name}"))).icon(Icon::Trash).danger(),
            MenuItem::new("Cancel", MenuAction::Close).icon(Icon::X),
        ];
        self.open_menu(at, Some("Delete this environment and its secrets?".into()), items);
        if let Some(menu) = &mut self.menu {
            menu.selected = 1;
        }
    }

    /// The Auth tab's type dropdown.
    pub(super) fn open_auth_menu(&mut self, at: gpui::Point<gpui::Pixels>) {
        let items = crate::form::AUTH_TYPES
            .iter()
            .map(|(kind, label)| {
                let item = MenuItem::new(*label, MenuAction::Run(format!("auth {kind}")));
                if *kind == self.auth_kind {
                    item.icon(Icon::Check)
                } else {
                    item
                }
            })
            .collect();
        self.open_menu(at, Some("Auth".into()), items);
        if let Some(menu) = &mut self.menu {
            menu.selected = crate::form::AUTH_TYPES.iter().position(|(k, _)| *k == self.auth_kind).unwrap_or(0);
        }
    }

    /// The workspace name in the top bar.
    pub(super) fn open_workspace_menu(&mut self, at: gpui::Point<gpui::Pixels>) {
        let recent = if self.settings.vim { "Space fw" } else { "Ctrl-O" };
        let mut items = vec![
            MenuItem::new("Open a folder…", MenuAction::Browse(dialogs::Browse::Workspace)).icon(Icon::FolderOpen),
            MenuItem::new("Recent workspaces…", MenuAction::Run("open".into())).icon(Icon::Folder).hint(recent),
        ];
        if !self.workspace.root.as_os_str().is_empty() {
            items.push(MenuItem::new("Import from Postman…", MenuAction::Browse(dialogs::Browse::Import)).icon(Icon::Import));
            items.push(MenuItem::new("Export to Postman…", MenuAction::Browse(dialogs::Browse::Export)).icon(Icon::Export));
        }
        self.open_menu(at, None, items);
    }

    /// Right-click on a request in the sidebar. It opens first, so every
    /// item works on the request you clicked.
    pub(super) fn open_request_menu(&mut self, id: String, at: gpui::Point<gpui::Pixels>) {
        if self.current.as_deref() != Some(id.as_str()) {
            self.open_in_tab(Some(id.clone()));
        }
        let items = vec![
            MenuItem::new("Send", MenuAction::Run("send".into())).icon(Icon::Send).hint("Ctrl-Enter"),
            MenuItem::new("Rename…", MenuAction::Prompt(format!("rename {id}"))).icon(Icon::Pencil),
            MenuItem::new("Duplicate", MenuAction::Run("duplicate".into())).icon(Icon::Copy),
            MenuItem::new("Copy as curl", MenuAction::Run("curl".into())).icon(Icon::Terminal),
            MenuItem::new("Delete…", MenuAction::ConfirmDelete(id.clone())).icon(Icon::Trash).danger(),
        ];
        self.open_menu(at, Some(id), items);
    }

    /// Right-click in a text pane.
    pub(super) fn open_editor_menu(&mut self, pane: Pane, at: gpui::Point<gpui::Pixels>) {
        let (rt, st) = (self.request_tab, self.response_tab);
        let read_only = self.text_pane_mut(pane, rt, st).is_some_and(|p| p.editor.is_read_only());
        let mut items = Vec::new();
        if !read_only {
            items.push(MenuItem::new("Cut", MenuAction::Cut(pane)).icon(Icon::Scissors).hint("Ctrl-X"));
        }
        items.push(MenuItem::new("Copy", MenuAction::Copy(pane)).icon(Icon::Copy).hint("Ctrl-C"));
        if !read_only {
            items.push(MenuItem::new("Paste", MenuAction::Paste(pane)).icon(Icon::Clipboard).hint("Ctrl-V"));
        }
        items.push(MenuItem::new("Select all", MenuAction::SelectAll(pane)).icon(Icon::SelectAll).hint("Ctrl-A"));
        if pane == Pane::Url {
            items.push(MenuItem::new("Fill from curl on the clipboard", MenuAction::Run("curl paste".into())).icon(Icon::Terminal));
        }
        if pane == Pane::Response && self.response_tab == ResponseTab::Body {
            items.push(MenuItem::new("Set as variable…", MenuAction::Run("pickvar".into())).icon(Icon::Variable));
        }
        if !read_only || pane == Pane::Response {
            items.push(
                MenuItem::new("Find…", MenuAction::Run(if read_only { "find" } else { "replace" }.into()))
                    .icon(Icon::Search)
                    .hint(if self.settings.vim { "/" } else { "Ctrl-F" }),
            );
        }
        if pane == Pane::Response {
            items.push(MenuItem::new("Keep as a sample", MenuAction::Run("sample".into())).icon(Icon::Bookmark));
            items.push(MenuItem::new("Save to a file…", MenuAction::Browse(dialogs::Browse::SaveResponse)).icon(Icon::Download));
        }
        self.open_menu(at, None, items);
    }

    /// Asked before a request's file is deleted.
    pub(super) fn confirm_delete(&mut self, id: String, at: gpui::Point<gpui::Pixels>) {
        let items = vec![
            MenuItem::new(format!("Delete {id}"), MenuAction::Run(format!("delete {id}"))).icon(Icon::Trash).danger(),
            MenuItem::new("Cancel", MenuAction::Close).icon(Icon::X),
        ];
        self.open_menu(at, Some("Delete this request's file?".into()), items);
        if let Some(menu) = &mut self.menu {
            menu.selected = 1; // Enter alone doesn't delete
        }
    }

    pub(super) fn menu_key(&mut self, key: KeyPress, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.as_mut() else { return };
        let len = menu.items.len();
        match (key.key, key.ctrl) {
            (Key::Esc, _) | (Key::Char('c' | '['), true) => self.menu = None,
            (Key::Down | Key::Tab, false) | (Key::Char('j'), false) | (Key::Char('n'), true) => menu.selected = (menu.selected + 1) % len,
            (Key::Up | Key::BackTab, _) | (Key::Char('k'), false) | (Key::Char('p'), true) => {
                menu.selected = (menu.selected + len - 1) % len
            }
            (Key::Enter | Key::Char(' '), false) => {
                let index = menu.selected;
                self.choose_menu_item(index, window, cx);
            }
            _ => {}
        }
    }

    pub(super) fn choose_menu_item(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else { return };
        let at = menu.at;
        let Some(item) = menu.items.into_iter().nth(index) else { return };
        let (rt, st) = (self.request_tab, self.response_tab);
        match item.action {
            MenuAction::Run(command) => self.run_command(&command, window, cx),
            MenuAction::Prompt(text) => self.open_command_line(text),
            MenuAction::Browse(what) => self.browse(what, cx),
            MenuAction::ConfirmDelete(id) => self.confirm_delete(id, at),
            MenuAction::ConfirmDeleteEnv(name) => self.confirm_delete_env(name, at),
            MenuAction::InitWorkspace(dir) => {
                let name = dir.file_name().map_or("workspace".into(), |n| n.to_string_lossy().into_owned());
                let result = Workspace::create(&dir, &name)
                    .and_then(|_| self.open_workspace(&dir))
                    .map(|_| Some(format!("Started a new workspace in {}", paths::display_short(&dir, &self.path_style))));
                self.report(result);
            }
            MenuAction::CollapseAllFolders(collapse) => {
                if collapse {
                    for r in &self.workspace.requests {
                        let mut acc = String::new();
                        for part in r.folder().split('/').filter(|p| !p.is_empty()) {
                            if !acc.is_empty() {
                                acc.push('/');
                            }
                            acc.push_str(part);
                            self.collapsed.insert(acc.clone());
                        }
                    }
                } else {
                    self.collapsed.clear();
                }
            }
            MenuAction::ShowSample(index) => {
                self.show_sample(index);
                self.pane = Pane::Response;
                self.response_tab = ResponseTab::Body;
            }
            MenuAction::Close => {}
            MenuAction::PickNoEnvironment => {
                self.select_environment(None);
                self.info("No environment");
            }
            MenuAction::Cut(pane) | MenuAction::Copy(pane) | MenuAction::Paste(pane) | MenuAction::SelectAll(pane) => {
                let action = item.action.clone();
                self.move_pane(pane);
                let Some(p) = self.text_pane_mut(pane, rt, st) else { return };
                let mut clipboard = SystemClipboard(cx);
                match action {
                    MenuAction::Cut(_) => p.editor.menu_cut(&mut clipboard),
                    MenuAction::Copy(_) => p.editor.menu_copy(&mut clipboard),
                    MenuAction::Paste(_) => p.editor.menu_paste(&mut clipboard),
                    _ => p.editor.menu_select_all(),
                }
                if let Some((start, end)) = p.editor.take_yank_highlight() {
                    self.flash_yank(pane, start, end, cx);
                }
            }
        }
    }

    /// The open menu, over a backdrop that closes it when clicked.
    pub(super) fn render_menu(&self, window_size: gpui::Size<gpui::Pixels>, cx: &mut Context<Self>) -> Option<Div> {
        let menu = self.menu.as_ref()?;
        let t = &self.theme;
        let row = (self.settings.ui_font_size * 2.0).round().max(28.);
        let height = row * (menu.items.len() + usize::from(menu.title.is_some())) as f32 + 12.;
        // Keep it inside the window.
        let x = f32::from(menu.at.x).min(f32::from(window_size.width) - MENU_WIDTH - 8.).max(4.);
        let y = f32::from(menu.at.y).min(f32::from(window_size.height) - height - 8.).max(4.);

        let icon_size = self.settings.ui_font_size;
        let rows = menu.items.iter().enumerate().map(|(i, item)| {
            let on = i == menu.selected;
            let color = if item.danger {
                t.error
            } else if let Some(color) = item.color {
                color
            } else if on {
                t.fg
            } else {
                t.muted
            };
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(row))
                .px(px(10.))
                .mx(px(4.))
                .rounded(px(5.))
                .cursor_pointer()
                .when(on, |d| d.bg(rgb(t.selection)))
                .text_color(rgb(color))
                .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                    if let Some(menu) = &mut this.menu {
                        if menu.selected != i {
                            menu.selected = i;
                            cx.notify();
                        }
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.choose_menu_item(i, window, cx);
                        cx.notify();
                    }),
                )
                .child(div().w(px(icon_size)).flex_none().children(item.icon.map(|i| i.draw(icon_size, color))))
                .child(div().flex_1().truncate().child(item.label.clone()))
                .child(div().text_size(px(11.5)).text_color(rgb(t.muted)).child(item.hint))
        });

        let panel = div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(MENU_WIDTH))
            .py(px(4.))
            .bg(rgb(t.surface))
            .border_1()
            .border_color(rgb(t.strong_border))
            .rounded(px(8.))
            .shadow(t.popover_shadow())
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()))
            .children(menu.title.clone().map(|title| {
                div()
                    .h(px(26.))
                    .px(px(12.))
                    .mb(px(4.))
                    .border_b_1()
                    .border_color(rgb(t.border))
                    .flex()
                    .items_center()
                    .text_size(px(11.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(t.muted))
                    .truncate()
                    .child(title)
            }))
            .children(rows);
        Some(backdrop(cx, |this, _| this.menu = None).child(panel))
    }
}

/// A transparent layer over the whole window: a click on it (any button)
/// runs `close` and goes no further.
pub(super) fn backdrop(cx: &mut Context<Qurir>, close: impl Fn(&mut Qurir, &mut Window) + 'static) -> Div {
    backdrop_with(cx, None, close)
}

/// A subtly dimmed scrim over the whole window for centered modal dialogs.
pub(super) fn backdrop_scrim(cx: &mut Context<Qurir>, scrim: gpui::Rgba, close: impl Fn(&mut Qurir, &mut Window) + 'static) -> Div {
    backdrop_with(cx, Some(scrim), close)
}

fn backdrop_with(cx: &mut Context<Qurir>, scrim: Option<gpui::Rgba>, close: impl Fn(&mut Qurir, &mut Window) + 'static) -> Div {
    let close = std::rc::Rc::new(close);
    let right = close.clone();
    div()
        .absolute()
        .inset_0()
        .when_some(scrim, |d, color| d.bg(color))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                close(this, window);
                cx.stop_propagation();
                cx.notify();
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                right(this, window);
                cx.stop_propagation();
                cx.notify();
            }),
        )
}
