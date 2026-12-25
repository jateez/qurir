//! The `:` command line.

use super::*;

/// Every command, with what it does: Tab completes these names and the menu
/// shows the description. Short aliases (`w`, `q`, `e`, `h`) still work but
/// aren't offered.
pub(super) const COMMANDS: &[(&str, &str)] = &[
    ("auth", "auth type: inherit, none, bearer, basic, apikey"),
    ("body", "body type: json, text, xml, html, form, multipart, none"),
    ("browse", "pick with a Windows dialog:  :browse open|import|export|saveas"),
    ("cancel", "stop the request or chain in flight"),
    ("chain", "run a chain"),
    ("cookies", "see and remove this environment's cookies"),
    ("curl", "copy as curl (posix/ps);  :curl paste  fills this request;  :curl new  makes a new one"),
    ("delete", "delete a request's file (this one if no name)"),
    ("duplicate", "copy this request:  :duplicate [folder/name]"),
    ("edit", "reload the request from disk"),
    ("env", "switch environment;  :env new <name>,  :env edit,  :env delete [name]"),
    ("envcolor", "colour the environment, to tell them apart:  red, orange, yellow, green, blue, purple or none"),
    ("export", "export to Postman:  :export [folder]  (Downloads if none)"),
    ("font", "editor and UI font"),
    ("fontsize", "font size in points"),
    ("help", "list keys and commands"),
    ("import", "import a Postman collection or environment"),
    ("keys", "keyboard shortcuts"),
    ("let", "set a variable for this session:  name=value"),
    ("log", "open the log file"),
    ("method", "set the method:  :method POST"),
    ("mode", "dark, light or follow the system"),
    ("new", "new request:  folder/name"),
    ("open", "open a workspace folder, or pick a recent one"),
    ("quit", "close Qurir"),
    ("raw", "toggle pretty-printed / raw response body"),
    ("reload", "re-read settings.toml"),
    ("rename", "rename or move this request:  :rename folder/name"),
    ("sample", "save the response as a sample"),
    ("saveas", "save the response body to a file"),
    ("send", "send the request"),
    ("settings", "settings screen;  :settings file  opens the file"),
    ("setvar", "keep the value picked from the response as a variable:  :setvar name"),
    ("table", "headers, params and form fields as a table, or as text (bulk edit)"),
    ("tabclose", "close this tab"),
    ("tabnew", "open a new tab"),
    ("theme", "pick a theme"),
    ("trust", "let this workspace's scripts run"),
    ("unlet", "remove a session variable"),
    ("untrust", "stop this workspace's scripts"),
    ("vim", "vim keys on or off"),
    ("wrap", "wrap long lines on or off"),
    ("write", "save the request, or save it as a new name"),
    ("wsl", "WSL distro and home:  :wsl distro <name>,  :wsl home <path>"),
];

/// The command palette (Ctrl-Shift-P): plain-language names, the key that
/// does the same, and the `:` command it runs. A trailing space means it
/// needs a name or path, so the command line opens with it typed.
pub(super) const PALETTE: &[(&str, &str, &str)] = &[
    ("Send request", "Ctrl-Enter", "send"),
    ("Save request", "Ctrl-S", "w"),
    ("Save as…", "", "w "),
    ("New request…", "", "new "),
    ("Fill this request from curl on the clipboard", "", "curl paste"),
    ("Copy as curl", "", "curl"),
    ("Copy as curl (bash / WSL)", "", "curl posix"),
    ("Copy as curl (PowerShell)", "", "curl ps"),
    ("Toggle pretty / raw response", "", "raw"),
    ("Rename request…", "", "rename "),
    ("Duplicate request", "", "duplicate"),
    ("Delete request…", "", "delete"),
    ("Set method…", "", "method "),
    ("Set body type…", "", "body "),
    ("Set auth type…", "", "auth "),
    ("New tab", "Ctrl-T", "tabnew"),
    ("Close tab", "Ctrl-W", "tabclose"),
    ("Reopen closed tab", "Ctrl-Shift-T", "tabreopen"),
    ("Find…", "Ctrl-F", "find"),
    ("Find and replace…", "Ctrl-H", "replace"),
    ("Set as variable (response value at the cursor)", "", "pickvar"),
    ("Headers and params as table / text", "", "table"),
    ("Cookies", "", "cookies"),
    ("Keyboard shortcuts", "Ctrl-/", "keys"),
    ("Bigger text", "Ctrl-=", "zoom in"),
    ("Smaller text", "Ctrl--", "zoom out"),
    ("Default text size", "Ctrl-0", "zoom reset"),
    ("Switch environment", "Ctrl-E", "env"),
    ("New environment…", "", "env new "),
    ("Edit environment variables", "", "env edit"),
    ("Switch workspace", "", "open"),
    ("Open a folder…", "", "browse open"),
    ("Open a folder by path…", "", "open "),
    ("Search all workspaces", "", "searchall"),
    ("Run a chain", "", "chain"),
    ("Import from Postman…", "", "browse import"),
    ("Export to Postman", "", "export"),
    ("Export to Postman, into a folder…", "", "browse export"),
    ("Save the response to a file…", "", "browse saveas"),
    ("Save response as sample", "", "sample"),
    ("Save response to a file…", "", "saveas "),
    ("Show samples", "", "samples"),
    ("Show history", "", "history"),
    ("Show variables", "", "variables"),
    ("Pick a theme", "", "theme"),
    ("Dark mode", "", "mode dark"),
    ("Light mode", "", "mode light"),
    ("Follow Windows light/dark", "", "mode system"),
    ("Wrap long lines on/off", "", "wrap"),
    ("Vim keys on/off", "", "vim"),
    ("Settings", "Ctrl-,", "settings"),
    ("Open settings.toml", "", "settings file"),
    ("Reload settings", "", "reload"),
    ("Let this workspace's scripts run", "", "trust"),
    ("Stop this workspace's scripts", "", "untrust"),
    ("Open the log", "", "log"),
    ("Cancel the request in flight", "Esc", "cancel"),
    ("Quit", "", "quit"),
];
impl Qurir {
    /// Tab on the command line: what can go where the cursor is.
    pub(super) fn complete_command(&self, target: Target, cx: &App) -> Candidates {
        let all = |items: Vec<String>| Candidates { from: 0, items };
        let Target::Arg { command, arg } = target else {
            return all(COMMANDS.iter().map(|(name, _)| name.to_string()).collect());
        };
        match command {
            "open" | "import" | "saveas" => all(paths::complete(arg, &self.path_style)),
            "env" => all(["new ".to_string(), "edit".to_string(), "delete ".to_string()]
                .into_iter()
                .chain(self.workspace.environments.iter().map(|e| e.file.name.clone()))
                .collect()),
            "chain" => all(self.workspace.chains.iter().map(|c| c.id.clone()).collect()),
            "theme" => all(self.palettes.iter().map(|p| p.name.clone()).collect()),
            "mode" => all(vec!["dark".into(), "light".into(), "system".into()]),
            "font" => all(cx.text_system().all_font_names()),
            "settings" => all(vec!["file".into()]),
            "curl" => all(vec!["paste".into(), "new".into(), "posix".into(), "ps".into()]),
            "vim" => all(vec!["on".into(), "off".into()]),
            "browse" => all(vec!["open".into(), "import".into(), "export".into(), "saveas".into()]),
            "method" => all(crate::form::METHODS.iter().map(|m| m.to_string()).collect()),
            "export" => all(paths::complete(arg, &self.path_style)),
            "delete" | "rename" | "duplicate" if !arg.contains(' ') => all(self.workspace.requests.iter().map(|r| r.id.clone()).collect()),
            "wrap" => all(vec!["on".into(), "off".into()]),
            "body" => all(BODY_TYPES.iter().map(|(name, _)| name.to_string()).collect()),
            "auth" => all(crate::form::AUTH_TYPES.iter().map(|(name, _)| name.to_string()).collect()),
            "table" => all(vec!["on".into(), "off".into()]),
            "envcolor" => all(qurir_core::model::ENV_COLORS.iter().map(|c| c.to_string()).chain(["none".to_string()]).collect()),
            "unlet" => all(self.vars.keys().cloned().collect()),
            "let" if !arg.contains('=') => all(self.vars.keys().map(|k| format!("{k}=")).collect()),
            // Folders of existing requests, for `:new folder/name`.
            "new" | "write" | "w" => {
                let mut folders: Vec<String> =
                    self.workspace.requests.iter().filter_map(|r| r.id.rsplit_once('/').map(|(f, _)| format!("{f}/"))).collect();
                folders.sort();
                folders.dedup();
                all(folders)
            }
            "wsl" => match arg.split_once(' ') {
                None => all(vec!["distro".into(), "home".into()]),
                Some(("home", value)) => Candidates { from: arg.len() - value.len(), items: paths::complete(value, &self.path_style) },
                Some(_) => Candidates::default(),
            },
            _ => Candidates::default(),
        }
    }
    pub(super) fn run_command(&mut self, line: &str, window: &mut Window, cx: &mut Context<Self>) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        // Editor commands first (:42, :s/a/b/g, :%s/...).
        let (pane, rt, st) = (self.pane, self.request_tab, self.response_tab);
        if let Some(p) = self.text_pane_mut(pane, rt, st) {
            match p.editor.ex(line) {
                Ok(msg) => return if msg.is_empty() { self.note = None } else { self.info(msg) },
                Err(e) if !e.starts_with("not an editor command") => return self.error(e),
                Err(_) => {}
            }
        }

        let (name, arg) = match line.split_once(char::is_whitespace) {
            Some((name, arg)) => (name, Some(arg.trim()).filter(|a| !a.is_empty())),
            None => (line, None),
        };
        let result: Result<Option<String>> = match name {
            "w" | "write" => self.save(arg).map(Some),
            "wq" | "x" => self.save(arg).map(|_| {
                self.save_session(window);
                cx.quit();
                None
            }),
            "q" | "q!" | "qa" | "qa!" | "quit" => {
                self.save_session(window);
                cx.quit();
                Ok(None)
            }
            "send" => {
                self.send(cx);
                Ok(None)
            }
            "cancel" => {
                self.cancel_send();
                self.cancel_chain();
                Ok(None)
            }
            "new" => arg.ok_or_else(|| anyhow!("usage: :new folder/name")).and_then(|a| self.new_request(a)).map(Some),
            "e" | "edit" if arg.is_none() || arg == Some("!") => {
                if let Some(id) = &self.current {
                    self.drafts.remove(id);
                }
                let id = self.current.take();
                self.open_request(id);
                Ok(Some("Reloaded from disk".into()))
            }
            "open" => match arg {
                Some(path) => {
                    let root = paths::resolve(path, &self.path_style);
                    self.open_or_discover_workspace(&root).map(Some)
                }
                None => {
                    self.open_picker(PickerKind::Workspace);
                    Ok(None)
                }
            },
            "envcolor" => self.set_env_color(arg).map(Some),
            "env" => match arg {
                Some(new) if new.starts_with("new ") => self.new_environment(&new[4..]).map(Some),
                Some("edit") => self.edit_environment(None).map(|_| None),
                Some(edit) if edit.starts_with("edit ") => self.edit_environment(Some(edit[5..].trim())).map(|_| None),
                Some("delete") => self.delete_environment(None).map(Some),
                Some(del) if del.starts_with("delete ") => self.delete_environment(Some(del[7..].trim())).map(Some),
                Some(name) => {
                    let found = self.workspace.environment(name).map(|e| e.file.name.clone());
                    match found {
                        Some(name) => {
                            self.select_environment(Some(name.clone()));
                            Ok(Some(format!("Using {name}")))
                        }
                        None => Err(anyhow!("no environment named {name}")),
                    }
                }
                None => {
                    self.open_picker(PickerKind::Environment);
                    Ok(None)
                }
            },
            "let" => arg
                .and_then(|a| a.split_once('='))
                .map(|(k, v)| {
                    let k = k.trim().to_string();
                    self.vars.insert(k.clone(), v.trim().to_string());
                    self.refresh_completion_words();
                    Some(format!("{{{{{k}}}}} set for this session"))
                })
                .ok_or_else(|| anyhow!("usage: :let name=value")),
            "unlet" => arg
                .map(|k| {
                    self.vars.remove(k);
                    self.refresh_completion_words();
                    Some(format!("{{{{{k}}}}} removed"))
                })
                .ok_or_else(|| anyhow!("usage: :unlet name")),
            "curl" => match arg {
                Some("paste") => self.paste_curl(false, None, cx).map(Some),
                Some(new) if new == "new" || new.starts_with("new ") => {
                    let name = new.strip_prefix("new").map(str::trim).filter(|n| !n.is_empty());
                    self.paste_curl(true, name, cx).map(Some)
                }
                Some("posix" | "bash" | "wsl") => {
                    self.copy_curl_for(Some(curl::Shell::Posix), cx);
                    Ok(None)
                }
                Some("ps" | "powershell") => {
                    self.copy_curl_for(Some(curl::Shell::PowerShell), cx);
                    Ok(None)
                }
                _ => {
                    self.copy_curl(cx);
                    Ok(None)
                }
            },
            "raw" => {
                self.toggle_response_raw();
                Ok(None)
            }
            "vim" => {
                self.settings.vim = match arg {
                    Some("on") => true,
                    Some("off") => false,
                    _ => !self.settings.vim,
                };
                self.configure_editors();
                self.save_settings();
                Ok(Some(if self.settings.vim { "Vim keys on" } else { "Vim keys off: a normal editor, Ctrl-Shift-P for commands" }.into()))
            }
            "method" => match arg.filter(|m| crate::form::is_method(m)) {
                Some(m) => {
                    self.method = m.to_ascii_uppercase();
                    // A method typed into the URL bar would win; take it out.
                    let url = self.url.text();
                    if let Some((first, rest)) = url.trim().split_once(' ') {
                        if crate::form::is_method(first) {
                            self.url.editor.set_text(rest.trim());
                        }
                    }
                    Ok(None)
                }
                None => Err(anyhow!("usage: :method GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS")),
            },
            "rename" => self.rename_request(arg).map(Some),
            "duplicate" => self.duplicate_request(arg).map(Some),
            "delete" => self.delete_request(arg).map(Some),
            "export" => self.export_postman(arg).map(Some),
            "import" => arg.ok_or_else(|| anyhow!("usage: :import <postman.json>")).and_then(|a| self.import(a)).map(Some),
            "saveas" => arg.ok_or_else(|| anyhow!("usage: :saveas <file>")).and_then(|a| self.save_response(a)).map(Some),
            "sample" => self.save_sample(arg).map(Some),
            "trust" => {
                let root = self.workspace.root.clone();
                if !self.settings.is_trusted(&root) {
                    self.settings.trusted_workspaces.push(root);
                    self.save_settings();
                }
                self.trusted = true;
                Ok(Some("Scripts in this workspace will run".into()))
            }
            "untrust" => {
                let root = self.workspace.root.clone();
                self.settings.trusted_workspaces.retain(|p| p != &root);
                self.save_settings();
                self.trusted = false;
                Ok(Some("Scripts in this workspace are off".into()))
            }
            "theme" => {
                match arg {
                    Some(name) => self.set_theme(name, false, cx),
                    None => self.open_picker(PickerKind::Theme),
                }
                Ok(None)
            }
            "mode" => {
                let mode = match arg {
                    Some("dark") => Some(ThemeMode::Dark),
                    Some("light") => Some(ThemeMode::Light),
                    Some("system") => Some(ThemeMode::System),
                    _ => None,
                };
                match mode {
                    Some(mode) => {
                        self.settings.theme_mode = mode;
                        self.apply_theme(window.appearance());
                        self.save_settings();
                        Ok(None)
                    }
                    None => Err(anyhow!("usage: :mode dark|light|system")),
                }
            }
            "font" | "fontsize" => self.set_font(name, arg, cx).map(Some),
            "settings" if arg.is_none() => {
                self.settings_row = Some(0);
                Ok(None)
            }
            "chain" => {
                match arg {
                    Some(name) => {
                        let found = self
                            .workspace
                            .chains
                            .iter()
                            .find(|c| c.id == name || c.file.name.eq_ignore_ascii_case(name))
                            .map(|c| c.id.clone());
                        match found {
                            Some(id) => self.run_chain(&id, cx),
                            None => self.error(format!("no chain named {name}")),
                        }
                    }
                    None => self.open_picker(PickerKind::Chain),
                }
                Ok(None)
            }
            "settings" => match Settings::dir() {
                Some(dir) => {
                    self.save_settings();
                    cx.open_url(&dir.join("settings.toml").to_string_lossy());
                    Ok(Some("Opened settings.toml. Run :reload after saving it".into()))
                }
                None => Err(anyhow!("no settings folder on this system")),
            },
            "log" => match crate::logging::path() {
                Some(path) if path.exists() => {
                    log::logger().flush();
                    cx.open_url(&path.to_string_lossy());
                    Ok(Some(format!("Opened {}", path.display())))
                }
                _ => Err(anyhow!("no log yet: nothing has gone wrong")),
            },
            "reload" => {
                let (settings, problem) = Settings::load();
                self.settings = settings;
                self.refresh_clients();
                self.ui_font = pick_ui_font(cx, &self.settings.ui_font);
                self.editor_font = pick_font(cx, &self.settings.editor_font);
                self.path_style = PathStyle::native(&self.settings.wsl_distro, self.settings.wsl_home.as_deref());
                self.apply_theme(window.appearance());
                self.configure_editors();
                match problem {
                    Some(p) => Err(anyhow!(p)),
                    None => Ok(Some("Settings reloaded".into())),
                }
            }
            "wrap" => {
                self.settings.wrap = match arg {
                    Some("on") => true,
                    Some("off") => false,
                    _ => !self.settings.wrap,
                };
                self.configure_editors();
                self.save_settings();
                Ok(Some(if self.settings.wrap { "Long lines wrap" } else { "Long lines scroll sideways" }.into()))
            }
            "body" => match arg {
                None => Ok(Some(format!(
                    "The body is {}. Change it with :body json, text, xml, html, form, multipart or none",
                    self.body_type_name()
                ))),
                Some(name) => {
                    match BODY_TYPES.iter().find(|(short, kind)| short.eq_ignore_ascii_case(name) || kind.eq_ignore_ascii_case(name)) {
                        None => Err(anyhow!("no body type {name}: try json, text, xml, html, form, multipart or none")),
                        Some(&(_, kind)) => {
                            self.set_body_kind(kind);
                            Ok(Some(match kind {
                                "multipart-form" => "Multipart form: one name=value per line, name=@path to upload a file".into(),
                                "form-urlencoded" => "Form: one name=value per line".into(),
                                "none" => "No body".into(),
                                _ => format!("The body is sent as {kind}"),
                            }))
                        }
                    }
                }
            },
            "wsl" => self.set_wsl(arg).map(Some),
            "auth" => match arg {
                None => Ok(Some(format!("Auth: {}. Change it with :auth inherit, none, bearer, basic or apikey", self.auth_kind))),
                Some(kind) => self.set_auth_kind(kind).map(Some),
            },
            "setvar" => self.finish_set_variable(arg).map(Some),
            "pickvar" => {
                self.set_as_variable();
                Ok(None)
            }
            "cookies" => {
                self.overlay = None;
                self.toggle_overlay(overlays::Overlay::Cookies);
                Ok(None)
            }
            "keys" => {
                self.overlay = Some(overlays::Overlay::Shortcuts);
                Ok(None)
            }
            "tabnew" => {
                self.open_in_tab(None);
                self.move_pane(Pane::Url);
                Ok(None)
            }
            "tabclose" => {
                self.close_tab(self.active_tab);
                Ok(None)
            }
            "tabreopen" => {
                self.reopen_tab();
                Ok(None)
            }
            "find" | "replace" => {
                if self.pane == Pane::Sidebar {
                    self.move_pane(Pane::Response);
                }
                self.open_find(name == "replace");
                Ok(None)
            }
            "zoom" => {
                self.zoom(match arg {
                    Some("in") => 1.,
                    Some("out") => -1.,
                    _ => 0.,
                });
                Ok(None)
            }
            "table" => {
                self.settings.kv_table = match arg {
                    Some("on") => true,
                    Some("off") => false,
                    _ => !self.settings.kv_table,
                };
                self.refresh_tables();
                self.save_settings();
                Ok(Some(
                    if self.settings.kv_table {
                        "Tables: one row per header or parameter"
                    } else {
                        "Text: one header or parameter per line (bulk edit)"
                    }
                    .into(),
                ))
            }
            "browse" => match arg.and_then(dialogs::Browse::parse) {
                Some(what) => {
                    self.browse(what, cx);
                    Ok(None)
                }
                None => Err(anyhow!("usage: :browse open|import|export|saveas")),
            },
            "searchall" => {
                self.open_picker_any(cx);
                Ok(None)
            }
            "samples" | "history" | "variables" => {
                self.open_picker(match name {
                    "samples" => PickerKind::Sample,
                    "history" => PickerKind::History,
                    _ => PickerKind::Variable,
                });
                Ok(None)
            }
            "help" | "h" => {
                self.overlay = Some(overlays::Overlay::Shortcuts);
                Ok(None)
            }
            _ => Err(anyhow!("unknown command :{name}. Try :help")),
        };
        self.report(result);
    }

    /// Show a command's outcome in the status bar.
    pub(super) fn report(&mut self, result: Result<Option<String>>) {
        match result {
            Ok(Some(msg)) => self.info(msg),
            Ok(None) => {}
            Err(e) => self.error(format!("{e:#}")),
        }
    }

    /// `:rename new` (this request) or `:rename old new`.
    pub(super) fn rename_request(&mut self, arg: Option<&str>) -> Result<String> {
        let arg = arg.ok_or_else(|| anyhow!("usage: :rename folder/name"))?;
        let (old, new) = match arg.split_once(' ') {
            Some((old, new)) => (old.to_string(), new.trim()),
            None => (self.current.clone().ok_or_else(|| anyhow!("save the request first"))?, arg),
        };
        let new = request_id(new)?;
        if old == new {
            return Ok(String::new());
        }
        // Keep unsaved edits: they move with the request.
        let open = self.current.as_deref() == Some(old.as_str());
        let draft = if open && self.is_dirty() { Some(self.current_text()) } else { self.drafts.remove(&old) };
        Arc::make_mut(&mut self.workspace).rename_request(&old, &new)?;
        self.retarget_tabs(&old, Some(&new));
        if let Some(draft) = draft {
            self.drafts.insert(new.clone(), draft);
        }
        if open {
            self.current = None;
            self.open_request(Some(new.clone()));
        }
        Ok(format!("Renamed to {new}"))
    }

    /// `:duplicate [new]`: the request as it is now, unsaved edits included.
    pub(super) fn duplicate_request(&mut self, name: Option<&str>) -> Result<String> {
        let id = self.current.clone().ok_or_else(|| anyhow!("save the request first"))?;
        let new = match name {
            Some(name) => request_id(name)?,
            None => (1..)
                .map(|n| if n == 1 { format!("{id}-copy") } else { format!("{id}-copy-{n}") })
                .find(|c| self.workspace.request(c).is_none())
                .unwrap_or_default(),
        };
        if self.workspace.request(&new).is_some() {
            bail!("{new} already exists");
        }
        let text = self.current_text();
        let mut file = self.workspace.request(&id).map(|e| e.file.clone()).unwrap_or_default();
        file.info.name = new.rsplit('/').next().unwrap_or(&new).to_string();
        file.info.seq = None;
        let mut http = file.http.take().unwrap_or_default();
        text.apply_to(&mut http);
        file.http = Some(http);
        Arc::make_mut(&mut self.workspace).save_request(&new, file)?;
        self.open_request(Some(new.clone()));
        Ok(format!("Duplicated as {new}"))
    }

    /// `:delete [id]`. The menus ask first; typing it is the asking.
    pub(super) fn delete_request(&mut self, id: Option<&str>) -> Result<String> {
        let id = match id {
            Some(id) => id.to_string(),
            None => self.current.clone().ok_or_else(|| anyhow!("nothing to delete: this request isn't saved"))?,
        };
        let index = self.workspace.requests.iter().position(|r| r.id == id).ok_or_else(|| anyhow!("no request {id}"))?;
        Arc::make_mut(&mut self.workspace).delete_request(&id)?;
        self.drafts.remove(&id);
        if self.current.as_deref() == Some(id.as_str()) {
            // Open the neighbour, like closing a tab (unless it has a tab of its own).
            self.current = None;
            let next = self.workspace.requests.get(index.min(self.workspace.requests.len().saturating_sub(1))).map(|r| r.id.clone());
            let elsewhere = next.as_ref().is_some_and(|n| self.tabs.iter().any(|t| t.id.as_ref() == Some(n)));
            self.open_request(if elsewhere { None } else { next });
        }
        self.retarget_tabs(&id, None);
        Ok(format!("Deleted {id}"))
    }

    /// `:export [folder]`: a Postman collection and environments.
    pub(super) fn export_postman(&mut self, dir: Option<&str>) -> Result<String> {
        if self.workspace.root.as_os_str().is_empty() {
            bail!("open a workspace folder first");
        }
        let dir = match dir {
            Some(dir) => paths::resolve(dir, &self.path_style),
            None => dirs::download_dir().or_else(dirs::home_dir).ok_or_else(|| anyhow!("usage: :export <folder>"))?,
        };
        let report = postman::export_workspace(&self.workspace, &dir)?;
        let skipped = match report.rhai_scripts_skipped {
            0 => String::new(),
            n => format!(" ({n} Rhai script{} left out: Postman runs JavaScript)", if n == 1 { "" } else { "s" }),
        };
        Ok(format!(
            "Exported {} requests and {} environments to {}{skipped}. In Postman: Import, then pick the files",
            report.requests,
            report.files.len() - 1,
            dir.display()
        ))
    }
    /// The body type as `:body` names it; a body with no type set shows
    /// what it will be guessed as.
    pub(super) fn body_type_name(&self) -> String {
        match self.body_kind.as_deref() {
            Some(kind) => BODY_TYPES.iter().find(|(_, k)| *k == kind).map_or(kind, |(short, _)| short).to_string(),
            None if self.body.editor.buffer.line_count() == 1 && self.body.editor.buffer.line(0).trim().is_empty() => "none".into(),
            None => "auto".into(),
        }
    }

    /// `:auth bearer` and the Auth tab's dropdown. Values the old type
    /// shares with the new one stay.
    pub(super) fn set_auth_kind(&mut self, kind: &str) -> Result<String> {
        let (kind, label) = crate::form::AUTH_TYPES
            .iter()
            .find(|(k, label)| k.eq_ignore_ascii_case(kind) || label.eq_ignore_ascii_case(kind))
            .copied()
            .ok_or_else(|| anyhow!("no auth type {kind}: try inherit, none, bearer, basic or apikey"))?;
        if kind != self.auth_kind {
            let text = crate::form::auth_template(kind, &self.auth.text());
            // Replace all text as one undo step, keeping undo history.
            let mut clipboard = qurir_vim::MemoryClipboard::default();
            let editor = &mut self.auth.editor;
            if editor.is_modal() {
                for c in "ggcG".chars() {
                    editor.handle(KeyPress::char(c), &mut clipboard);
                }
                editor.type_text(&text);
                editor.handle(KeyPress::key(Key::Esc), &mut clipboard);
            } else {
                editor.select_all();
                if text.is_empty() {
                    editor.handle(KeyPress::key(Key::Backspace), &mut clipboard);
                } else {
                    editor.type_text(&text);
                }
            }
            self.auth_kind = kind.to_string();
        }
        self.request_tab = RequestTab::Auth;
        // Put the cursor in the first value, ready to type.
        if self.auth.editor.buffer.line_count() > 0 && !crate::form::auth_fields(kind).is_empty() {
            self.auth.start_value(0);
        }
        Ok(format!("Auth: {label}"))
    }

    /// Switch the body type. `none` empties the body (`u` / Ctrl-Z brings it back).
    pub(super) fn set_body_kind(&mut self, kind: &str) {
        if kind == "none" {
            // One undo step, leaving the system clipboard alone, in both vim and plain modes.
            let mut clipboard = qurir_vim::MemoryClipboard::default();
            let editor = &mut self.body.editor;
            if editor.is_modal() {
                for c in "ggdG".chars() {
                    editor.handle(KeyPress::char(c), &mut clipboard);
                }
            } else {
                editor.select_all();
                editor.handle(KeyPress::key(Key::Backspace), &mut clipboard);
            }
        }
        self.body_kind = Some(kind.to_string());
        self.body.language = body_language(Some(kind));
        self.refresh_tables();
    }

    pub(super) fn set_font(&mut self, which: &str, arg: Option<&str>, cx: &mut Context<Self>) -> Result<String> {
        let arg = arg.ok_or_else(|| anyhow!("usage: :font <name>  or  :fontsize <points>"))?;
        if which == "fontsize" {
            let size: f32 = arg.parse().map_err(|_| anyhow!("not a number: {arg}"))?;
            if !(8.0..=40.0).contains(&size) {
                bail!("pick a size from 8 to 40");
            }
            self.settings.editor_font_size = size;
            self.settings.ui_font_size = (size - 1.0).max(8.0);
        } else {
            self.settings.editor_font = arg.to_string();
            self.settings.ui_font = arg.to_string();
            self.editor_font = pick_font(cx, arg);
            self.ui_font = self.editor_font.clone();
        }
        self.save_settings();
        Ok(format!("Font: {} {}", self.editor_font, self.settings.editor_font_size))
    }

    /// `:wsl` shows the WSL settings; `:wsl distro <name>` and
    /// `:wsl home <path>` change them.
    pub(super) fn set_wsl(&mut self, arg: Option<&str>) -> Result<String> {
        fn summary(s: &Settings) -> String {
            format!("WSL distro {}, home {}", s.wsl_distro, s.wsl_home.as_deref().unwrap_or("(not set)"))
        }
        let Some(arg) = arg else { return Ok(summary(&self.settings)) };
        let (key, value) = arg
            .split_once(char::is_whitespace)
            .map(|(k, v)| (k, v.trim()))
            .ok_or_else(|| anyhow!("usage: :wsl distro <name>  or  :wsl home </home/you>"))?;
        match key {
            // Distro names are letters, digits, `.`, `-` and `_`; anything else
            // could change what the `\\wsl.localhost\` path points at.
            "distro" if !value.is_empty() && value.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')) => {
                self.settings.wsl_distro = value.to_string();
            }
            "home" if value.starts_with('/') && !value.contains("..") => self.settings.wsl_home = Some(value.to_string()),
            "distro" | "home" => bail!("not a valid {key}: {value}"),
            _ => bail!("usage: :wsl distro <name>  or  :wsl home </home/you>"),
        }
        self.path_style = PathStyle::native(&self.settings.wsl_distro, self.settings.wsl_home.as_deref());
        self.save_settings();
        Ok(summary(&self.settings))
    }

    pub(super) fn import(&mut self, path: &str) -> Result<String> {
        let path = paths::resolve(path, &self.path_style);
        let text = std::fs::read_to_string(&path).with_context(|| format!("can't read {}", path.display()))?;
        if self.workspace.root.as_os_str().is_empty() {
            bail!("open a folder first (top left, or Ctrl-O), then import");
        }
        let root = self.workspace.root.clone();
        let json: serde_json::Value = serde_json::from_str(&text).context("not a Postman JSON file")?;
        let message = if json.get("values").is_some() {
            let name = postman::import_environment(&text, &root)?;
            format!("Imported environment {name}")
        } else {
            let report = postman::import_collection(&text, &root)?;
            let mut msg = format!("Imported {} requests in {} folders", report.requests, report.folders);
            if report.scripts_to_port > 0 {
                msg.push_str(&format!(". {} JavaScript scripts were kept but won't run until ported to Rhai", report.scripts_to_port));
            }
            msg
        };
        self.open_workspace(&root)?;
        Ok(message)
    }

    pub(super) fn save_response(&mut self, path: &str) -> Result<String> {
        let last = self.last.as_ref().ok_or_else(|| anyhow!("no response to save"))?;
        let dest = paths::resolve(path, &self.path_style);
        last.response.save_to(&dest)?;
        Ok(format!("Saved {} to {}", human_size(last.response.size()), dest.display()))
    }

    pub(super) fn open_url(&mut self, url: &str, cx: &mut Context<Self>) {
        // Only web links: never hand file:, javascript: or custom schemes to the OS.
        let lower = url.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            cx.open_url(url);
        } else {
            self.error(format!("Only http(s) links open: {url}"));
        }
    }
}
