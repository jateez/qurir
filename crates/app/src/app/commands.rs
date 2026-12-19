//! The `:` command line.

use super::*;

/// Every command, with what it does: Tab completes these names and the menu
/// shows the description. Short aliases (`w`, `q`, `e`, `h`) still work but
/// aren't offered.
pub(super) const COMMANDS: &[(&str, &str)] = &[
    ("body", "body type: json, text, xml, html, form, multipart, none"),
    ("cancel", "stop the request or chain in flight"),
    ("chain", "run a chain"),
    ("curl", "copy as curl;  :curl paste  fills the request from one"),
    ("edit", "reload the request from disk"),
    ("env", "switch environment"),
    ("font", "editor and UI font"),
    ("fontsize", "font size in points"),
    ("help", "list keys and commands"),
    ("import", "import a Postman collection or environment"),
    ("let", "set a variable for this session:  name=value"),
    ("log", "open the log file"),
    ("mode", "dark, light or follow the system"),
    ("new", "new request:  folder/name"),
    ("open", "open a workspace folder, or pick a recent one"),
    ("quit", "close qurir"),
    ("reload", "re-read settings.toml"),
    ("sample", "save the response as a sample"),
    ("saveas", "save the response body to a file"),
    ("send", "send the request"),
    ("settings", "settings screen;  :settings file  opens the file"),
    ("theme", "pick a theme"),
    ("trust", "let this workspace's scripts run"),
    ("unlet", "remove a session variable"),
    ("untrust", "stop this workspace's scripts"),
    ("wrap", "wrap long lines on or off"),
    ("write", "save the request, or save it as a new name"),
    ("wsl", "WSL distro and home:  :wsl distro <name>,  :wsl home <path>"),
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
            "env" => all(self.workspace.environments.iter().map(|e| e.file.name.clone()).collect()),
            "chain" => all(self.workspace.chains.iter().map(|c| c.id.clone()).collect()),
            "theme" => all(self.palettes.iter().map(|p| p.name.clone()).collect()),
            "mode" => all(vec!["dark".into(), "light".into(), "system".into()]),
            "font" => all(cx.text_system().all_font_names()),
            "settings" => all(vec!["file".into()]),
            "curl" => all(vec!["paste".into()]),
            "wrap" => all(vec!["on".into(), "off".into()]),
            "body" => all(BODY_TYPES.iter().map(|(name, _)| name.to_string()).collect()),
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
                    self.open_workspace(&root).map(|_| None)
                }
                None => {
                    self.open_picker(PickerKind::Workspace);
                    Ok(None)
                }
            },
            "env" => match arg {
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
            "curl" => {
                if arg == Some("paste") {
                    self.paste_curl(cx);
                } else {
                    self.copy_curl(cx);
                }
                Ok(None)
            }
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
                    Some(name) => self.set_theme(name, cx),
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
                self.clients.clear();
                self.ui_font = pick_font(cx, &self.settings.ui_font);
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
            "help" | "h" => Ok(Some(HELP.into())),
            _ => Err(anyhow!("unknown command :{name}. Try :help")),
        };
        match result {
            Ok(Some(msg)) => self.info(msg),
            Ok(None) => {}
            Err(e) => self.error(format!("{e:#}")),
        }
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

    /// Switch the body type. `none` empties the body (`u` brings it back).
    pub(super) fn set_body_kind(&mut self, kind: &str) {
        if kind == "none" {
            // `ggdG`, so it is one undo step (and the system clipboard is left alone).
            let mut clipboard = qurir_vim::MemoryClipboard::default();
            for c in "ggdG".chars() {
                self.body.editor.handle(KeyPress::char(c), &mut clipboard);
            }
        }
        self.body_kind = Some(kind.to_string());
        self.body.language = body_language(Some(kind));
    }

    pub(super) fn set_font(&mut self, which: &str, arg: Option<&str>, cx: &mut Context<Self>) -> Result<String> {
        let arg = arg.ok_or_else(|| anyhow!("usage: :font <name>  or  :fontsize <points>"))?;
        if which == "fontsize" {
            let size: f32 = arg.parse().map_err(|_| anyhow!("not a number: {arg}"))?;
            if !(8.0..=40.0).contains(&size) {
                bail!("pick a size from 8 to 40");
            }
            self.settings.editor_font_size = size;
            self.settings.ui_font_size = size + 1.0;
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
            bail!("open a workspace folder first: :open <folder>");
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

pub(super) const HELP: &str = "Ctrl-Enter send · Ctrl-s save · Ctrl-h/j/k/l move · Tab next tab · ␣ff find · ␣fe env · ␣yc curl · :open :new :env :let :import :saveas :sample :trust :theme :mode :font :settings :reload";
