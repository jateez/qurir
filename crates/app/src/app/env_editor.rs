//! Adding and editing environments: a small window over the app holding
//! the variables as text (see `env_text`). Ctrl-S saves; Esc closes.

use super::*;
use crate::env_text::{self, SecretChange};
use qurir_core::model::{EnvVar, EnvironmentFile, ENV_COLORS};

pub(super) struct EnvEditor {
    pub name: String,
    pub text: TextPane,
    /// The text as last saved, to tell whether there are changes.
    saved: String,
    /// The pane to go back to on close.
    back: Pane,
    /// Esc was pressed once with unsaved changes.
    confirm_close: bool,
}

impl EnvEditor {
    pub fn is_dirty(&self) -> bool {
        self.text.text() != self.saved
    }
}

impl Qurir {
    /// Edit an environment (the selected one if `name` is None).
    pub(super) fn edit_environment(&mut self, name: Option<&str>) -> Result<()> {
        let name = name.map(str::to_string).or_else(|| self.environment.clone()).ok_or_else(|| anyhow!("pick an environment first"))?;
        let file = self.workspace.environment(&name).map(|e| e.file.clone()).ok_or_else(|| anyhow!("no environment named {name}"))?;
        let text = env_text::to_text(&file);
        let mut pane = TextPane::new(&text, Language::Plain);
        pane.editor.set_modal(self.settings.vim);
        pane.editor.set_auto_complete(self.settings.auto_complete);
        // Start on the first variable, or the empty line after the notes.
        let first = text.lines().position(|l| !l.starts_with("//")).unwrap_or(0);
        pane.editor.click(Pos::new(first, 0));
        let back = if self.pane == Pane::Env { Pane::Url } else { self.pane };
        self.env_editor = Some(EnvEditor { name: file.name, text: pane, saved: text, back, confirm_close: false });
        self.leave_insert();
        self.pane = Pane::Env;
        Ok(())
    }

    /// `:env new <name>`: a new environment with `baseUrl`, opened to edit.
    pub(super) fn new_environment(&mut self, name: &str) -> Result<String> {
        if self.workspace.root.as_os_str().is_empty() {
            bail!("open a folder first, then add environments");
        }
        let name = name.trim();
        if name.is_empty() {
            bail!("usage: :env new <name>");
        }
        if self.workspace.environment(name).is_some() {
            bail!("there's already an environment named {name}");
        }
        let file = EnvironmentFile {
            name: name.into(),
            variables: vec![EnvVar { name: "baseUrl".into(), value: Some(String::new()), ..Default::default() }],
            ..Default::default()
        };
        Arc::make_mut(&mut self.workspace).save_environment(file)?;
        self.select_environment(Some(name.into()));
        self.edit_environment(Some(name))?;
        Ok(format!("Added {name}. Fill in its variables, then Ctrl-S"))
    }

    /// Delete an environment (the selected one if `name` is None) and clean up
    /// its keychain secrets.
    pub(super) fn delete_environment(&mut self, name: Option<&str>) -> Result<String> {
        let name = name
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_string)
            .or_else(|| self.environment.clone())
            .ok_or_else(|| anyhow!("pick an environment first"))?;
        let file = self.workspace.environment(&name).map(|e| e.file.clone()).ok_or_else(|| anyhow!("no environment named {name}"))?;
        for var in file.variables.iter().filter(|v| v.in_keychain()) {
            let _ = self.secrets.delete(&file.name, &var.name);
        }
        Arc::make_mut(&mut self.workspace).delete_environment(&file.name)?;
        if self.environment.as_deref().is_some_and(|e| e.eq_ignore_ascii_case(&file.name)) {
            self.select_environment(None);
        }
        if self.env_editor.as_ref().is_some_and(|e| e.name.eq_ignore_ascii_case(&file.name)) {
            self.close_env_editor();
        }
        Ok(format!("Deleted environment {}", file.name))
    }

    /// `:envcolor <colour>`: the selected environment's colour (`none` clears it).
    pub(super) fn set_env_color(&mut self, color: Option<&str>) -> Result<String> {
        let name = self.environment.clone().ok_or_else(|| anyhow!("pick an environment first"))?;
        let color = match color.map(str::trim) {
            None | Some("" | "none") => None,
            Some(c) if ENV_COLORS.contains(&c) => Some(c.to_string()),
            Some(c) => bail!("no colour {c}: try {} or none", ENV_COLORS.join(", ")),
        };
        let mut file = self.workspace.environment(&name).map(|e| e.file.clone()).ok_or_else(|| anyhow!("no environment named {name}"))?;
        file.color = color.clone();
        Arc::make_mut(&mut self.workspace).save_environment(file)?;
        Ok(match color {
            Some(c) => format!("{name} is {c} now"),
            None => format!("{name} has no colour now"),
        })
    }

    /// The selected environment's colour, if it has one.
    pub(super) fn env_color(&self) -> Option<u32> {
        let name = self.environment.as_deref()?;
        let color = self.workspace.environment(name)?.file.color.as_deref()?;
        self.theme.env_color(color)
    }

    /// The colour dots in the environment window's title bar.
    fn render_env_swatches(&self, name: &str, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let current = self.workspace.environment(name).and_then(|e| e.file.color.clone());
        let swatch = |color: Option<&'static str>| {
            let fill = color.and_then(|c| t.env_color(c));
            let on = current.as_deref() == color;
            let id = color.unwrap_or("none");
            let env = name.to_string();
            div()
                .id(SharedString::from(format!("swatch-{id}")))
                .size(px(16.))
                .rounded_full()
                .cursor_pointer()
                .border_2()
                .when(on, |d| d.border_color(rgb(t.fg)))
                .when(!on, |d| d.border_color(gpui::transparent_black()))
                .when_some(fill, |d, c| d.bg(rgb(c)))
                .when(fill.is_none(), |d| d.child(Icon::X.draw(12., t.muted)).flex().items_center().justify_center())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        // The window edits `env`; the colour is for it, even if
                        // another one is selected.
                        let selected = this.environment.replace(env.clone());
                        let result = this.set_env_color(color);
                        this.environment = selected;
                        this.report(result.map(Some));
                        cx.notify();
                    }),
                )
        };
        div().flex().items_center().gap(px(4.)).children(ENV_COLORS.iter().map(|c| swatch(Some(c)))).child(swatch(None))
    }

    pub(super) fn save_env_editor(&mut self) -> Result<String> {
        let editor = self.env_editor.as_ref().ok_or_else(|| anyhow!("no environment open"))?;
        let old = self.workspace.environment(&editor.name).map(|e| e.file.clone()).ok_or_else(|| anyhow!("{} was removed", editor.name))?;
        let text = editor.text.text();
        let parsed = env_text::parse(&text, &old)?;
        for change in &parsed.secrets {
            match change {
                SecretChange::Set(var, value) => self.secrets.set(&old.name, var, value)?,
                SecretChange::Delete(var) => self.secrets.delete(&old.name, var)?,
            }
        }
        let count = parsed.variables.len();
        let name = old.name.clone();
        Arc::make_mut(&mut self.workspace).save_environment(EnvironmentFile { variables: parsed.variables, ..old })?;
        if self.environment.as_deref() == Some(name.as_str()) {
            self.select_environment(Some(name.clone()));
        }
        if let Some(editor) = &mut self.env_editor {
            editor.saved = text;
            editor.confirm_close = false;
        }
        Ok(format!("Saved {name}: {count} variable{}", if count == 1 { "" } else { "s" }))
    }

    pub(super) fn close_env_editor(&mut self) {
        if let Some(editor) = self.env_editor.take() {
            self.pane = editor.back;
        }
    }

    /// Esc closes; with unsaved changes it asks once.
    fn try_close_env_editor(&mut self) {
        let Some(editor) = &mut self.env_editor else { return };
        if editor.is_dirty() && !editor.confirm_close {
            editor.confirm_close = true;
            self.info("Unsaved changes: Ctrl-S saves, Esc again closes without saving");
        } else {
            self.close_env_editor();
        }
    }

    pub(super) fn env_key(&mut self, key: KeyPress, cx: &mut Context<Self>) {
        if key == KeyPress::ctrl('s') {
            let result = self.save_env_editor();
            return self.report(result.map(Some));
        }
        let vim = self.settings.vim;
        let Some(env) = &mut self.env_editor else { return };
        let editor = &mut env.text.editor;
        let quiet = if vim {
            editor.mode() == Mode::Normal && editor.pending_keys().is_empty()
        } else {
            editor.selection().is_none() && editor.completion().is_none()
        };
        if key.key == Key::Esc && !key.ctrl && quiet {
            return self.try_close_env_editor();
        }
        env.confirm_close = false;
        editor.handle(key, &mut SystemClipboard(cx));
        if let Some((start, end)) = editor.take_yank_highlight() {
            self.flash_yank(Pane::Env, start, end, cx);
        }
    }

    pub(super) fn render_env_editor(&self, window_size: gpui::Size<gpui::Pixels>, cx: &mut Context<Self>) -> Option<Div> {
        let editor = self.env_editor.as_ref()?;
        let t = &self.theme;
        let size = self.settings.ui_font_size;
        let dirty = editor.is_dirty();
        let lines = ENV_EDITOR_LINES as f32;
        let width = (f32::from(window_size.width) - 32.).clamp(320., ENV_EDITOR_WIDTH);
        let editor_h = (f32::from(window_size.height) - 180.).clamp(120., self.line_height() * lines + 12.);
        let top_pad = (f32::from(window_size.height) * 0.08).clamp(16., 60.);
        let panel = div()
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()))
            .w(px(width))
            .bg(rgb(t.surface))
            .border_1()
            .border_color(rgb(t.strong_border))
            .rounded(px(10.))
            .shadow(t.elevated_shadow())
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(16.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(rgb(t.border))
                    .child(Icon::Layers.draw(size, t.syntax.variable))
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(t.fg)).child(editor.name.clone()))
                    .when(dirty, |d| d.child(div().size(px(7.)).rounded_full().bg(rgb(t.warning))))
                    .child(div().flex_1())
                    .child(self.render_env_swatches(&editor.name, cx))
                    .child(div().w(px(6.)))
                    .child(self.icon_button(Icon::X, "Close  Esc", cx, |this, _, _, _| this.try_close_env_editor())),
            )
            .child(div().h(px(editor_h)).flex().flex_col().bg(rgb(t.bg)).child(self.render_text_area(Pane::Env, &editor.text, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(16.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(rgb(t.border))
                    .child(div().flex_1().text_size(px(12.)).text_color(rgb(t.muted)).child("Use {{name}} in URLs, headers, and bodies"))
                    .child(div().text_size(px(11.5)).text_color(rgb(t.muted)).child("Ctrl-S"))
                    .child(self.labeled(Icon::Save, "Save", toolbar::Style::Primary, cx, |this, _, _, _| {
                        let result = this.save_env_editor();
                        this.report(result.map(Some));
                    })),
            );
        Some(
            menus::backdrop_scrim(cx, t.scrim(), |this, _| this.try_close_env_editor())
                .flex()
                .justify_center()
                .pt(px(top_pad))
                .child(panel),
        )
    }
}

pub(super) const ENV_EDITOR_WIDTH: f32 = 680.;
pub(super) const ENV_EDITOR_LINES: usize = 14;
