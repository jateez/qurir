//! Fuzzy pickers: requests, environments, variables, history, samples,
//! chains and themes.

use super::*;

impl Qurir {
    /// Open `PickerKind::AnyRequest` immediately with the current workspace,
    /// and scan other recent workspaces off the UI thread so WSL / slow mounts
    /// never freeze typing.
    pub(super) fn open_picker_any(&mut self, cx: &mut Context<Self>) {
        let mut initial = Vec::new();
        if !self.workspace.root.as_os_str().is_empty() {
            let name = self.workspace.name();
            let root = self.workspace.root.to_string_lossy();
            for r in &self.workspace.requests {
                initial.push(request_item(r, format!("{name} › {}", r.id), format!("{root}\n{}", r.id)));
            }
        }
        let open = self.workspace.root.clone();
        let others: Vec<PathBuf> = self.settings.recent_workspaces.iter().filter(|p| *p != &open).cloned().collect();
        if initial.is_empty() && others.is_empty() {
            return self.info("No requests yet");
        }
        self.picker = Some(Picker::new(PickerKind::AnyRequest, initial));
        if others.is_empty() {
            self.picker_task = None;
            return;
        }
        let work = cx.background_executor().spawn(async move {
            let mut extra = Vec::new();
            for root in others {
                let Ok(ws) = Workspace::load(&root) else { continue };
                let name = ws.name();
                let root_str = ws.root.to_string_lossy();
                for r in &ws.requests {
                    extra.push(request_item(r, format!("{name} › {}", r.id), format!("{root_str}\n{}", r.id)));
                }
            }
            extra
        });
        self.picker_task = Some(cx.spawn(async move |this, cx| {
            let extra = work.await;
            let _ = this.update(cx, |this, cx| {
                this.picker_task = None;
                if let Some(picker) = this.picker.as_mut().filter(|p| p.kind == PickerKind::AnyRequest) {
                    picker.extend_items(extra);
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn open_picker(&mut self, kind: PickerKind) {
        self.picker_task = None;
        let items: Vec<PickerItem> = match kind {
            PickerKind::Request => self.workspace.requests.iter().map(|r| request_item(r, r.id.clone(), r.id.clone())).collect(),
            PickerKind::AnyRequest => self.all_requests(),
            PickerKind::Workspace => self.workspace_items(),
            PickerKind::Environment => std::iter::once(PickerItem::new("(none)", "", ""))
                .chain(
                    self.workspace
                        .environments
                        .iter()
                        .map(|e| PickerItem::new(&e.file.name, format!("{} variables", e.file.variables.len()), &e.file.name)),
                )
                .collect(),
            PickerKind::Theme => self
                .palettes
                .iter()
                // From a settings row: only the themes that row can use.
                .filter(|p| self.theme_only.is_none_or(|dark| (p.appearance == Appearance::Dark) == dark))
                .map(|p| PickerItem::new(&p.name, if p.appearance == Appearance::Dark { "dark" } else { "light" }, &p.name))
                .collect(),
            PickerKind::Variable => {
                let secrets = self.secret_values();
                let mut items: Vec<PickerItem> = self
                    .vars
                    .iter()
                    .map(|(k, v)| PickerItem::new(k, truncate(&env::mask(v, &secrets), 60), format!("{{{{{k}}}}}")))
                    .collect();
                items.sort_by(|a, b| a.label.cmp(&b.label));
                items
            }
            PickerKind::History => self
                .history
                .as_ref()
                .and_then(|h| h.page(0, 200).ok())
                .unwrap_or_default()
                .into_iter()
                .map(|s| {
                    let status = s.status.map_or("error".into(), |s| s.to_string());
                    PickerItem::new(
                        format!("{} {}", s.method, s.url),
                        format!("{status} · {} ms · {}", s.elapsed_ms, ago(s.at)),
                        s.id.to_string(),
                    )
                })
                .collect(),
            PickerKind::Chain => self
                .workspace
                .chains
                .iter()
                .map(|c| {
                    let label = if c.file.name.is_empty() { &c.id } else { &c.file.name };
                    PickerItem::new(label, format!("{} steps", c.file.steps.len()), &c.id).hidden(&c.id)
                })
                .collect(),
            PickerKind::Sample => self
                .current
                .as_deref()
                .and_then(|id| self.workspace.request(id))
                .map(|e| {
                    e.file
                        .samples
                        .iter()
                        .enumerate()
                        .map(|(i, s)| PickerItem::new(&s.name, s.response.status.to_string(), i.to_string()))
                        .collect()
                })
                .unwrap_or_default(),
            PickerKind::Command => super::commands::PALETTE
                .iter()
                .map(|(label, keys, command)| PickerItem::new(*label, *keys, *command).hidden(command.trim()))
                .collect(),
        };
        if items.is_empty() {
            return self.info(format!("No {} yet", kind.title().to_lowercase()));
        }
        let mut picker = Picker::new(kind, items);
        if kind == PickerKind::Theme {
            // Start on the theme in use, so moving previews its neighbours.
            picker.select(|item| item.value == self.theme.name);
        }
        self.picker = Some(picker);
    }

    pub(super) fn pick(&mut self, kind: PickerKind, item: PickerItem, window: &mut Window, cx: &mut Context<Self>) {
        match kind {
            PickerKind::Request => {
                self.open_in_tab(Some(item.value));
                self.pane = Pane::Url;
            }
            PickerKind::Workspace => {
                if let Err(e) = self.open_workspace(Path::new(&item.value)) {
                    self.error(format!("{e:#}"));
                }
            }
            PickerKind::AnyRequest => {
                let Some((root, id)) = item.value.split_once('\n') else { return };
                if Path::new(root) != self.workspace.root {
                    if let Err(e) = self.open_workspace(Path::new(root)) {
                        return self.error(format!("{e:#}"));
                    }
                }
                self.open_in_tab(Some(id.to_string()));
                self.pane = Pane::Url;
            }
            PickerKind::Environment => {
                self.select_environment((!item.value.is_empty()).then_some(item.value));
                let name = self.environment.clone().unwrap_or_else(|| "no environment".into());
                self.info(format!("Using {name}"));
            }
            PickerKind::Theme => {
                // Picked for a settings row: that row's theme, the look stays.
                let for_row = self.theme_only.take().is_some();
                self.set_theme(&item.value, for_row, cx);
            }
            PickerKind::Variable => {
                cx.write_to_clipboard(ClipboardItem::new_string(item.value.clone()));
                self.info(format!("Copied {}", item.value));
            }
            PickerKind::History => {
                if let Ok(id) = item.value.parse() {
                    self.show_history(id);
                    self.pane = Pane::Response;
                }
            }
            PickerKind::Chain => self.run_chain(&item.value, cx),
            PickerKind::Sample => {
                if let Ok(i) = item.value.parse() {
                    self.show_sample(i);
                    self.pane = Pane::Response;
                }
            }
            // Entries ending in a space need a name or path: they open the
            // command line with it typed. Delete asks first.
            PickerKind::Command => match item.value.as_str() {
                "delete" => match self.current.clone() {
                    Some(id) => {
                        let at = gpui::point(window.viewport_size().width / 2. - px(120.), px(90.));
                        self.confirm_delete(id, at)
                    }
                    None => self.info("Nothing to delete: this request isn't saved"),
                },
                value if value.ends_with(' ') => self.open_command_line(value),
                value => self.run_command(value, window, cx),
            },
        }
    }

    pub(super) fn open_palette(&mut self) {
        self.menu = None;
        self.settings_row = None;
        self.open_picker(PickerKind::Command);
    }

    /// Recent workspaces, the open one first, with readable WSL/short paths.
    fn workspace_items(&self) -> Vec<PickerItem> {
        let open = &self.workspace.root;
        let mut roots: Vec<&PathBuf> = self.settings.recent_workspaces.iter().filter(|p| p.is_dir()).collect();
        roots.sort_by_key(|p| *p != open);
        roots
            .into_iter()
            .map(|root| {
                let name = root.file_name().map_or_else(|| root.display().to_string(), |n| n.to_string_lossy().into_owned());
                let short = paths::display_short(root, &self.path_style);
                let detail = if root == open { format!("open · {short}") } else { short };
                PickerItem::new(name, detail, root.to_string_lossy()).hidden(root.to_string_lossy())
            })
            .collect()
    }

    /// Every request in every recent workspace, labelled `workspace › id`.
    /// Other workspaces are read from disk each time, so the list is never
    /// stale; ones that fail to load are skipped.
    fn all_requests(&self) -> Vec<PickerItem> {
        let open = &self.workspace.root;
        let others = self.settings.recent_workspaces.iter().filter(|p| *p != open).filter_map(|root| Workspace::load(root).ok());
        let mut items = Vec::new();
        let mut add = |ws: &Workspace| {
            let name = ws.name();
            let root = ws.root.to_string_lossy();
            for r in &ws.requests {
                items.push(request_item(r, format!("{name} › {}", r.id), format!("{root}\n{}", r.id)));
            }
        };
        if !open.as_os_str().is_empty() {
            add(&self.workspace);
        }
        for ws in others {
            add(&ws);
        }
        items
    }

    pub(super) fn set_theme(&mut self, name: &str, keep_look: bool, cx: &mut Context<Self>) {
        let Some(palette) = self.palettes.iter().find(|p| p.name.eq_ignore_ascii_case(name)) else {
            return self.error(format!("no theme named {name}"));
        };
        match palette.appearance {
            Appearance::Dark => self.settings.dark_theme = palette.name.clone(),
            Appearance::Light => self.settings.light_theme = palette.name.clone(),
        }
        // Picking a light theme while the system is dark should show it.
        let system_dark = matches!(cx.window_appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
        let showing_dark = match self.settings.theme_mode {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => system_dark,
        };
        if !keep_look && showing_dark != (palette.appearance == Appearance::Dark) {
            self.settings.theme_mode = if palette.appearance == Appearance::Dark { ThemeMode::Dark } else { ThemeMode::Light };
        }
        self.apply_theme(cx.window_appearance());
        self.save_settings();
    }
}

/// A request as a search row: its id, then method and URL to the right.
/// The request's display name is searched too.
fn request_item(r: &qurir_core::workspace::RequestEntry, label: String, value: String) -> PickerItem {
    let http = r.http();
    PickerItem::new(label, format!("{}  {}", http.method, http.url), value).hidden(r.name())
}
