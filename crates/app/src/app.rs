//! The window: sidebar, URL bar, request and response panes, command line,
//! pickers and status bar.
//!
//! Every key goes to the focused pane's vim editor first. What the editor
//! doesn't use (`:`, Enter, Tab, Ctrl-h/j/k/l, the space leader) is handled
//! here, so the whole app works from the keyboard.
//!
//! Requests run on a background thread; the window never waits on the
//! network. Timers (cursor blink, yank flash, sending) are tasks stored in
//! fields, so they stop when replaced or when the window closes.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context as _, Result};
use gpui::{
    div, prelude::*, px, rgb, App, ClipboardItem, Context, Div, FocusHandle, HighlightStyle, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, ScrollEvent, SharedString, StyledText, Subscription, Task, Window, WindowAppearance,
};
use qurir_core::chain::{self, StepResult};
use qurir_core::highlight::Language;
use qurir_core::history::History;
use qurir_core::http::{HttpClient, HttpSettings, Response};
use qurir_core::model::{BodyData, HttpSpec, Info, ItemFile, KeyValue, Sample, SampleResponse};
use qurir_core::pretty::{self, BodyKind};
use qurir_core::runner::{self, Execution, Scripts, Sender};
use qurir_core::vars::Vars;
use qurir_core::workspace::{is_safe_id, slug};
use qurir_core::{curl, env, postman, Workspace};
use qurir_vim::{Clipboard, Effect, Key, KeyPress, Mode, Outcome, Pos};

use crate::cmdline::{Action, Candidates, CommandLine, Target};
use crate::form::{parse_url_line, RequestText};
use crate::icons::Icon;
use crate::keys::to_key_press;
use crate::pane::{Look, TextPane};
use crate::paths::{self, PathStyle};
use crate::picker::{Picker, PickerItem, PickerKind};
use crate::session::Session;
use crate::settings::{Settings, ThemeMode, FALLBACK_FONTS};
use crate::settings_view::{self, Follow};
use crate::theme::{all_palettes, Appearance, Palette, Theme};

/// Space-leader shortcuts and what the status bar calls them.
const LEADER: &[(&str, &str)] = &[
    ("ff", "find request"),
    ("fa", "search all workspaces"),
    ("fw", "switch workspace"),
    ("fc", "run chain"),
    ("fe", "environment"),
    ("fv", "variables"),
    ("fh", "history"),
    ("fs", "samples"),
    ("ft", "theme"),
    (",", "settings"),
    ("e", "sidebar"),
    ("x", "send"),
    ("w", "save"),
    ("yc", "copy as curl"),
    ("yr", "copy response"),
];

const COMMAND_HISTORY: usize = 50;
const SIDEBAR_WIDTH: f32 = 260.;
const SAMPLE_BODY_LIMIT: usize = 1024 * 1024;
const BLINK: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pane {
    Sidebar,
    Url,
    Request,
    Response,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequestTab {
    Body,
    Headers,
    Params,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResponseTab {
    Body,
    Headers,
}

/// One line of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
enum SidebarRow {
    Folder(String),
    /// An index into the workspace's requests.
    Request(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Note {
    Info(String),
    Error(String),
}

/// A response made ready for display off the UI thread.
struct Shown {
    text: String,
    language: Language,
}

struct LastResponse {
    response: Response,
    sent: HttpSpec,
}

/// A chain running in the background. Dropping it drops the task that
/// watches it; `cancel` stops the thread before its next step.
struct ChainRun {
    name: String,
    total: usize,
    steps: Arc<Mutex<Vec<StepResult>>>,
    cancel: Arc<AtomicBool>,
    /// Steps already drawn.
    shown: Option<usize>,
    _task: Task<()>,
}

/// The system clipboard (Windows clipboard on Windows) for the vim engine.
struct SystemClipboard<'a>(&'a App);

impl Clipboard for SystemClipboard<'_> {
    fn read(&mut self) -> Option<String> {
        self.0.read_from_clipboard()?.text()
    }
    fn write(&mut self, text: &str) {
        self.0.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
    }
}

pub struct Qurir {
    focus: FocusHandle,
    settings: Settings,
    palettes: Vec<Palette>,
    theme: Theme,
    ui_font: SharedString,
    editor_font: SharedString,
    path_style: PathStyle,

    workspace: Arc<Workspace>,
    trusted: bool,
    /// The workspace has Rhai scripts (cached; checked on open).
    has_scripts: bool,
    secrets: env::Secrets,
    history: Option<History>,
    /// Open request id; `None` is an unsaved scratch request.
    current: Option<String>,
    saved_text: RequestText,
    /// `saved_text.url` split, as the method button and URL bar show it.
    saved_method: String,
    saved_url: String,
    /// The method button. The URL bar holds only the URL (typing
    /// `POST https://...` there still works).
    method: String,
    /// A response pasted with a curl command, kept as a sample once the
    /// request is saved.
    pending_sample: Option<Sample>,
    /// The current request's body type, as :body set it or as saved.
    body_kind: Option<String>,
    /// Editor versions and whether they differed from `saved_text`.
    dirty_cache: Cell<Option<([u64; 4], bool)>>,
    /// Unsaved edits of requests you switched away from.
    drafts: HashMap<String, RequestText>,

    url: TextPane,
    body: TextPane,
    headers: TextPane,
    params: TextPane,
    response: TextPane,
    response_headers: TextPane,
    pane: Pane,
    request_tab: RequestTab,
    response_tab: ResponseTab,
    sidebar_open: bool,
    sidebar_index: usize,
    sidebar_top: usize,
    /// Folders folded shut in the sidebar.
    collapsed: HashSet<String>,
    /// An open dropdown or right-click menu.
    menu: Option<menus::PopupMenu>,

    environment: Option<String>,
    vars: Vars,
    clients: HashMap<String, Arc<HttpClient>>,
    last: Option<LastResponse>,
    status_line: Option<(u16, String)>,

    sending: Option<Task<()>>,
    send_started: Option<Instant>,
    generation: u64,

    command: Option<CommandLine>,
    command_history: Vec<String>,
    command_history_index: Option<usize>,
    picker: Option<Picker>,
    /// Selected row while the settings screen is open.
    settings_row: Option<usize>,
    chain: Option<ChainRun>,
    leader: Option<String>,
    note: Option<Note>,

    flash: Option<(Pane, Pos, Pos)>,
    flash_task: Option<Task<()>>,
    cursor_on: bool,
    blink_task: Option<Task<()>>,
    _appearance: Subscription,
}

impl Qurir {
    pub fn new(
        open: Option<PathBuf>,
        settings: Settings,
        settings_problem: Option<String>,
        session: Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (palettes, theme_problems) = all_palettes(Settings::themes_dir().as_deref());
        let appearance = window.appearance();
        let path_style = PathStyle::native(&settings.wsl_distro, settings.wsl_home.as_deref());
        let _appearance = cx.observe_window_appearance(window, |this, window, cx| {
            this.apply_theme(window.appearance());
            cx.notify();
        });

        let mut this = Self {
            focus: cx.focus_handle(),
            ui_font: pick_font(cx, &settings.ui_font),
            editor_font: pick_font(cx, &settings.editor_font),
            theme: Theme::from_palette(&palettes[0]),
            palettes,
            path_style,
            workspace: Arc::new(scratch_workspace()),
            trusted: false,
            has_scripts: false,
            secrets: env::Secrets::new("scratch"),
            history: None,
            current: None,
            saved_text: RequestText::default(),
            saved_method: "GET".into(),
            saved_url: String::new(),
            method: "GET".into(),
            pending_sample: None,
            body_kind: None,
            dirty_cache: Cell::new(None),
            drafts: HashMap::new(),
            url: TextPane::single_line(""),
            body: TextPane::new("", Language::Json),
            headers: TextPane::new("", Language::Plain),
            params: TextPane::new("", Language::Plain),
            response: TextPane::read_only("", Language::Plain),
            response_headers: TextPane::read_only("", Language::Plain),
            pane: Pane::Url,
            request_tab: RequestTab::Body,
            response_tab: ResponseTab::Body,
            sidebar_open: true,
            sidebar_index: 0,
            sidebar_top: 0,
            collapsed: HashSet::new(),
            menu: None,
            environment: None,
            vars: Vars::new(),
            clients: HashMap::new(),
            last: None,
            status_line: None,
            sending: None,
            send_started: None,
            generation: 0,
            command: None,
            command_history: Vec::new(),
            command_history_index: None,
            picker: None,
            settings_row: None,
            chain: None,
            leader: None,
            note: None,
            flash: None,
            flash_task: None,
            cursor_on: true,
            blink_task: None,
            _appearance,
            settings,
        };
        this.apply_theme(appearance);
        this.configure_editors();

        let start = open.or_else(|| this.settings.recent_workspaces.first().cloned());
        if let Some(root) = start {
            if let Err(e) = this.open_workspace(&root) {
                this.error(format!("{e:#}"));
            }
        }
        this.restore(session);
        if this.current.is_none() {
            // A clean scratch request, so it doesn't start out "unsaved".
            this.open_request(None);
        }
        let this_view = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = this_view.update(cx, |this, _| this.save_session(window));
            true
        });
        if let Some(problem) = settings_problem.or(theme_problems.into_iter().next()) {
            this.error(problem);
        }
        window.focus(&this.focus, cx);
        this
    }

    // ============================================================ setup

    fn apply_theme(&mut self, appearance: WindowAppearance) {
        let dark = match self.settings.theme_mode {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => matches!(appearance, WindowAppearance::Dark | WindowAppearance::VibrantDark),
        };
        let wanted = if dark { &self.settings.dark_theme } else { &self.settings.light_theme };
        let look = if dark { Appearance::Dark } else { Appearance::Light };
        let palette = self
            .palettes
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(wanted))
            .or_else(|| self.palettes.iter().find(|p| p.appearance == look))
            .unwrap_or(&self.palettes[0]);
        self.theme = Theme::from_palette(palette);
    }

    fn configure_editors(&mut self) {
        let auto = self.settings.auto_complete;
        let vim = self.settings.vim;
        for pane in [&mut self.url, &mut self.body, &mut self.headers, &mut self.params, &mut self.response, &mut self.response_headers] {
            pane.editor.set_modal(vim);
        }
        for pane in [&mut self.url, &mut self.body, &mut self.headers, &mut self.params] {
            pane.editor.set_auto_complete(auto);
        }
        for pane in [&mut self.body, &mut self.headers, &mut self.params, &mut self.response, &mut self.response_headers] {
            pane.wrap = self.settings.wrap;
        }
        self.body.editor.set_formatter(Box::new(format_body));
        self.response.editor.set_formatter(Box::new(format_body));
        self.refresh_completion_words();
    }

    /// `{{variables}}` everywhere, header names in the headers editor.
    fn refresh_completion_words(&mut self) {
        let mut vars: Vec<String> = self.vars.keys().map(|k| format!("{{{{{k}}}}}")).collect();
        vars.sort();
        vars.extend(["{{$uuid}}", "{{$timestamp}}", "{{$randomInt}}"].map(String::from));
        let mut header_words = vars.clone();
        header_words.extend(COMMON_HEADERS.iter().map(|h| h.to_string()));
        self.url.editor.set_completion_words(vars.clone());
        self.body.editor.set_completion_words(vars.clone());
        self.params.editor.set_completion_words(vars);
        self.headers.editor.set_completion_words(header_words);
    }

    fn open_workspace(&mut self, root: &Path) -> Result<()> {
        let workspace = Workspace::load(root).with_context(|| format!("can't open {}", root.display()))?;
        self.secrets = env::Secrets::new(&workspace.name());
        self.history = History::open(&workspace.local_dir().join("history.db")).ok();
        self.trusted = self.settings.is_trusted(&workspace.root);
        self.has_scripts = has_rhai_scripts(&workspace);
        self.workspace = Arc::new(workspace);
        self.drafts.clear();
        self.clients.clear();
        self.sidebar_index = 0;
        self.select_environment(None);

        self.settings.remember_workspace(root.to_path_buf());
        self.save_settings();

        let first = self.workspace.requests.first().map(|r| r.id.clone());
        self.open_request(first);
        if self.has_scripts && !self.trusted {
            self.info("This workspace has scripts. They stay off until you trust it with :trust");
        } else {
            self.info(format!("Opened {}", self.workspace.name()));
        }
        Ok(())
    }

    fn save_settings(&mut self) {
        if let Err(e) = self.settings.save() {
            self.error(format!("can't save settings: {e:#}"));
        }
    }

    // ============================================================ requests

    fn open_request(&mut self, id: Option<String>) {
        let dirty = self.is_dirty();
        if let Some(old) = self.current.take() {
            if dirty {
                self.drafts.insert(old, self.current_text());
            } else {
                self.drafts.remove(&old);
            }
        }
        let saved = match id.as_deref().and_then(|id| self.workspace.request(id)) {
            Some(entry) => RequestText::from_spec(&entry.http()),
            None => RequestText { url: "GET ".into(), ..Default::default() },
        };
        let shown = id.as_ref().and_then(|id| self.drafts.get(id)).cloned().unwrap_or_else(|| saved.clone());

        self.show_request_text(&shown);
        self.set_saved(saved);
        self.pending_sample = None;
        if let Some(id) = &id {
            if let Some(i) = self.workspace.requests.iter().position(|r| &r.id == id) {
                self.sidebar_index = i;
            }
        }
        self.current = id;
    }

    /// Put a request's text in the editors and the method button.
    fn show_request_text(&mut self, text: &RequestText) {
        let (method, url) = parse_url_line(&text.url);
        self.method = method;
        self.url.editor.set_text(&url);
        self.body.editor.set_text(&text.body);
        self.body_kind = text.body_kind.clone();
        self.body.language = body_language(self.body_kind.as_deref());
        self.headers.editor.set_text(&text.headers);
        self.params.editor.set_text(&text.params);
    }

    /// After a save: only the URL bar changes, and only if a method typed in
    /// it moved to the button. The other editors keep their cursor and undo.
    fn show_request_text_keeping_cursors(&mut self, text: &RequestText) {
        let (method, url) = parse_url_line(&text.url);
        self.method = method;
        if !self.url.editor.text_equals(&url) {
            self.url.editor.set_text(&url);
        }
    }

    /// `POST https://x`: the method button, unless the URL bar starts with
    /// a method of its own.
    fn url_line(&self) -> String {
        let url = self.url.text();
        let typed_method = url.split_whitespace().next().is_some_and(crate::form::is_method) && url.trim().contains(' ');
        if typed_method {
            url
        } else {
            format!("{} {}", self.method, url.trim())
        }
    }

    fn current_text(&self) -> RequestText {
        RequestText {
            url: self.url_line(),
            headers: self.headers.text(),
            params: self.params.text(),
            body: self.body.text(),
            body_kind: self.body_kind.clone(),
        }
    }

    /// Unsaved edits? Asked on every frame, so it compares in place (no
    /// copies) and only after an edit; otherwise the last answer is reused.
    fn is_dirty(&self) -> bool {
        if self.body_kind != self.saved_text.body_kind || self.method != self.saved_method {
            return true;
        }
        let editors = [&self.url, &self.headers, &self.params, &self.body];
        let versions = editors.map(|p| p.editor.version());
        if let Some((seen, dirty)) = self.dirty_cache.get() {
            if seen == versions {
                return dirty;
            }
        }
        let saved = [&self.saved_url, &self.saved_text.headers, &self.saved_text.params, &self.saved_text.body];
        let dirty = editors.iter().zip(saved).any(|(p, s)| !p.editor.text_equals(s));
        self.dirty_cache.set(Some((versions, dirty)));
        dirty
    }

    /// The saved text as the editors hold it (they drop `\r`), so the dirty
    /// check compares like with like.
    fn set_saved(&mut self, saved: RequestText) {
        let clean = |s: String| if s.contains('\r') { s.replace("\r\n", "\n") } else { s };
        self.saved_text = RequestText {
            url: clean(saved.url),
            headers: clean(saved.headers),
            params: clean(saved.params),
            body: clean(saved.body),
            body_kind: saved.body_kind,
        };
        let (method, url) = parse_url_line(&self.saved_text.url);
        self.saved_method = method;
        self.saved_url = url;
        self.dirty_cache.set(None);
    }

    /// The request as it is in the editors, on top of everything the
    /// editors don't show (auth, scripts, body type).
    fn current_spec(&self) -> HttpSpec {
        let mut http = self.current.as_deref().and_then(|id| self.workspace.request(id)).map(|e| e.http()).unwrap_or_default();
        self.current_text().apply_to(&mut http);
        http
    }

    fn save(&mut self, name: Option<&str>) -> Result<String> {
        let id = match (name, &self.current) {
            (Some(name), _) => request_id(name)?,
            (None, Some(id)) => id.clone(),
            (None, None) => bail!("name it first: :w folder/name"),
        };
        if self.workspace.root.as_os_str().is_empty() {
            bail!("open a workspace folder first: :open <folder>");
        }
        let http = self.current_spec();
        let mut file = self.workspace.request(&id).map(|e| e.file.clone()).unwrap_or_else(|| ItemFile {
            info: Info { name: id.rsplit('/').next().unwrap_or(&id).to_string(), kind: "http".into(), ..Default::default() },
            ..Default::default()
        });
        file.http = Some(http);
        let pasted = self.pending_sample.take();
        file.samples.extend(pasted.iter().cloned());
        Arc::make_mut(&mut self.workspace).save_request(&id, file)?;
        self.drafts.remove(&id);
        // What was saved, as the editors now show it (`POST x` typed in the
        // URL bar moves to the method button).
        let saved = self.current_text();
        self.show_request_text_keeping_cursors(&saved);
        self.set_saved(saved);
        self.current = Some(id.clone());
        if let Some(i) = self.workspace.requests.iter().position(|r| r.id == id) {
            self.sidebar_index = i;
        }
        Ok(match pasted {
            Some(sample) => format!("Saved {id}, with the pasted response as sample \"{}\"", sample.name),
            None => format!("Saved {id}"),
        })
    }

    fn new_request(&mut self, name: &str) -> Result<String> {
        let id = request_id(name)?;
        if self.workspace.request(&id).is_some() {
            bail!("{id} already exists");
        }
        self.open_request(None);
        // A new request starts with its URL.
        self.move_pane(Pane::Url);
        self.save(Some(&id))
    }

    // ============================================================ environments

    /// Pick up where the last session left off. Anything that no longer
    /// exists (a deleted request, another workspace) is skipped.
    fn restore(&mut self, session: Session) {
        if let Some(open) = session.sidebar_open {
            self.sidebar_open = open;
        }
        self.request_tab = match session.request_tab.as_str() {
            "headers" => RequestTab::Headers,
            "params" => RequestTab::Params,
            _ => RequestTab::Body,
        };
        self.response_tab = if session.response_tab == "headers" { ResponseTab::Headers } else { ResponseTab::Body };
        let pane = match session.pane.as_str() {
            "sidebar" => Pane::Sidebar,
            "request" => Pane::Request,
            "response" => Pane::Response,
            _ => Pane::Url,
        };
        self.move_pane(pane);

        let same_workspace = !self.workspace.root.as_os_str().is_empty() && session.workspace.as_ref() == Some(&self.workspace.root);
        if !same_workspace {
            return;
        }
        if let Some(name) = session.environment.filter(|n| self.workspace.environment(n).is_some()) {
            self.select_environment(Some(name));
        }
        if let Some(index) = session.request.as_deref().and_then(|id| self.workspace.requests.iter().position(|r| r.id == id)) {
            self.sidebar_index = index;
            self.open_request(session.request);
        }
    }

    /// Remember where we are, for next time.
    fn save_session(&self, window: &Window) {
        let bounds = window.window_bounds();
        let size = bounds.get_bounds().size;
        let name = |pane| match pane {
            Pane::Sidebar => "sidebar",
            Pane::Url => "url",
            Pane::Request => "request",
            Pane::Response => "response",
        };
        Session {
            workspace: (!self.workspace.root.as_os_str().is_empty()).then(|| self.workspace.root.clone()),
            request: self.current.clone(),
            environment: self.environment.clone(),
            pane: name(self.pane).into(),
            request_tab: match self.request_tab {
                RequestTab::Body => "body",
                RequestTab::Headers => "headers",
                RequestTab::Params => "params",
            }
            .into(),
            response_tab: if self.response_tab == ResponseTab::Headers { "headers" } else { "body" }.into(),
            sidebar_open: Some(self.sidebar_open),
            width: f32::from(size.width),
            height: f32::from(size.height),
            maximized: matches!(bounds, gpui::WindowBounds::Maximized(_)),
        }
        .save();
    }

    fn select_environment(&mut self, name: Option<String>) {
        let file = name.as_deref().and_then(|n| self.workspace.environment(n)).map(|e| &e.file);
        self.vars = env::load_vars(file, &self.secrets);
        self.environment = file.map(|f| f.name.clone());
        self.refresh_completion_words();
    }

    fn environment_file(&self) -> Option<&qurir_core::model::EnvironmentFile> {
        self.environment.as_deref().and_then(|n| self.workspace.environment(n)).map(|e| &e.file)
    }

    fn secret_values(&self) -> Vec<String> {
        env::secret_values(self.environment_file(), &self.vars)
    }

    /// One HTTP client (and cookie jar) per environment, so sessions don't mix.
    fn client(&mut self) -> Result<Arc<HttpClient>> {
        let key = self.environment.clone().unwrap_or_default();
        if let Some(client) = self.clients.get(&key) {
            return Ok(client.clone());
        }
        let settings = HttpSettings {
            timeout: Duration::from_secs(self.settings.request_timeout_secs.max(1)),
            follow_redirects: self.settings.follow_redirects,
            insecure: self.settings.allow_invalid_certs,
        };
        let client = Arc::new(HttpClient::new(&settings)?);
        self.clients.insert(key, client.clone());
        Ok(client)
    }

    // ============================================================ timers

    /// Show the cursor now and blink after a pause, like Zed.
    fn wake_cursor(&mut self, cx: &mut Context<Self>) {
        self.cursor_on = true;
        if !self.settings.cursor_blink {
            self.blink_task = None;
            return;
        }
        let executor = cx.background_executor().clone();
        self.blink_task = Some(cx.spawn(async move |this, cx| loop {
            executor.timer(BLINK).await;
            let alive = this.update(cx, |this, cx| {
                this.cursor_on = !this.cursor_on;
                cx.notify();
            });
            if alive.is_err() {
                break;
            }
        }));
    }

    fn flash_yank(&mut self, pane: Pane, start: Pos, end: Pos, cx: &mut Context<Self>) {
        if !self.settings.highlight_yank {
            return;
        }
        self.flash = Some((pane, start, end));
        let executor = cx.background_executor().clone();
        let duration = Duration::from_millis(self.settings.yank_highlight_ms.min(2_000));
        self.flash_task = Some(cx.spawn(async move |this, cx| {
            executor.timer(duration).await;
            let _ = this.update(cx, |this, cx| {
                this.flash = None;
                cx.notify();
            });
        }));
    }

    fn info(&mut self, msg: impl Into<String>) {
        self.note = Some(Note::Info(msg.into()));
    }

    /// Show an error in the status bar and keep it in the log file, with
    /// secret values masked.
    fn error(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        log::error!("{}", env::mask(&msg, &self.secret_values()));
        self.note = Some(Note::Error(msg));
    }
}

// ================================================================ helpers

const COMMON_HEADERS: &[&str] = &[
    "Accept",
    "Accept-Encoding",
    "Accept-Language",
    "Authorization",
    "Cache-Control",
    "Content-Type",
    "Cookie",
    "If-None-Match",
    "Origin",
    "Referer",
    "User-Agent",
    "X-Api-Key",
    "X-Request-ID",
    "X-Requested-With",
    "application/json",
    "application/x-www-form-urlencoded",
    "multipart/form-data",
    "text/plain",
    "Bearer",
];

fn scratch_workspace() -> Workspace {
    Workspace {
        root: PathBuf::new(),
        requests_root: PathBuf::new(),
        collection: Default::default(),
        base_url: None,
        folder_prefixes: Default::default(),
        folders: Default::default(),
        requests: Vec::new(),
        environments: Vec::new(),
        chains: Vec::new(),
    }
}

/// What the body editor colours: JSON unless the type says otherwise.
fn body_language(kind: Option<&str>) -> Language {
    match kind {
        None | Some("json") => Language::Json,
        Some("xml" | "html") => Language::Markup,
        Some(_) => Language::Plain,
    }
}

/// `:body` names to the stored body types.
pub(super) const BODY_TYPES: &[(&str, &str)] = &[
    ("json", "json"),
    ("text", "text"),
    ("xml", "xml"),
    ("html", "html"),
    ("form", "form-urlencoded"),
    ("multipart", "multipart-form"),
    ("none", "none"),
];

fn has_rhai_scripts(ws: &Workspace) -> bool {
    let item_has = |f: &ItemFile| f.scripts().iter().any(|s| s.is_rhai());
    ws.requests.iter().any(|r| item_has(&r.file))
        || ws.folders.values().any(item_has)
        || ws.collection.runtime.as_ref().is_some_and(|r| r.scripts.iter().any(|s| s.is_rhai()))
}

/// `Auth/Login Card` → `auth/login-card`.
fn request_id(name: &str) -> Result<String> {
    let id = name.split('/').map(slug).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("/");
    if !is_safe_id(&id) {
        bail!("not a usable name: {name}");
    }
    Ok(id)
}

/// `=` in body editors: JSON or markup, whichever parses.
fn format_body(text: &str) -> Option<String> {
    let trimmed = text.trim_start();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        pretty::pretty_json(text)
    } else if trimmed.starts_with('<') {
        Some(pretty::pretty_markup(text, trimmed.to_ascii_lowercase().contains("<html")))
    } else {
        None
    }
}

fn short_method(method: &str) -> String {
    match method {
        "DELETE" => "DEL".into(),
        "OPTIONS" => "OPT".into(),
        "PATCH" => "PATCH".into(),
        m => m.to_string(),
    }
}

fn human_size(bytes: u64) -> String {
    match bytes {
        b if b < 1024 => format!("{b} B"),
        b if b < 1024 * 1024 => format!("{:.1} KB", b as f64 / 1024.0),
        b => format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)),
    }
}

fn truncate(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &text[..i]),
        None => text.to_string(),
    }
}

fn floor_char_boundary(text: &str, max: usize) -> usize {
    if max >= text.len() {
        return text.len();
    }
    (0..=max).rev().find(|&i| text.is_char_boundary(i)).unwrap_or(0)
}

fn ago(unix_seconds: i64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    match now - unix_seconds {
        s if s < 60 => "just now".into(),
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 86_400 => format!("{} h ago", s / 3600),
        s => format!("{} d ago", s / 86_400),
    }
}

/// The first installed font of `wanted` and the fallbacks.
fn pick_font(cx: &App, wanted: &str) -> SharedString {
    let installed = cx.text_system().all_font_names();
    std::iter::once(wanted)
        .chain(FALLBACK_FONTS.iter().copied())
        .find(|f| installed.iter().any(|n| n.eq_ignore_ascii_case(f)))
        .unwrap_or(wanted)
        .to_string()
        .into()
}

mod chains;
mod commands;
mod dialogs;
mod input;
mod menus;
mod pickers;
mod render;
mod sending;
mod settings_panel;
mod toolbar;

#[cfg(test)]
mod window_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_ids_are_slugged_and_safe() {
        assert_eq!(request_id("Auth/Login Card").unwrap(), "auth/login-card");
        assert_eq!(request_id("../../etc/passwd").unwrap(), "etc/passwd");
        assert!(request_id("///").is_err());
    }

    #[test]
    fn sizes_and_truncation() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(2048), "2.0 KB");
        assert_eq!(truncate("héllo", 2), "hé…");
        assert_eq!(floor_char_boundary("héllo", 2), 1);
    }
}
