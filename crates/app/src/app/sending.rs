//! Sending the current request, and what comes back: responses, curl,
//! samples and history.

use super::*;

impl Qurir {
    pub(super) fn send(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id() else {
            return self.info("No open request: Ctrl-T for a new one");
        };
        let client = match self.client() {
            Ok(client) => client,
            Err(e) => return self.error(format!("{e:#}")),
        };
        let workspace = self.workspace.clone();
        let origin_id = self.current.clone().unwrap_or_default();
        let mut http = self.current_spec();
        resolve_file_fields(&mut http, &self.path_style);
        let mut vars = self.vars.clone();
        let scripts = if self.trusted { Scripts::Run } else { Scripts::Skip };
        let spill_dir = std::env::temp_dir().join("qurir");
        let history_path = self.history_path.clone();
        let secrets = self.secret_values();

        self.generation += 1;
        let generation = self.generation;
        self.note = None;

        let sent = http.clone();
        let bg = cx.background_executor().clone();
        let bg_for_tick = bg.clone();
        let origin_for_work = origin_id.clone();
        let work = bg.spawn(async move {
            let _ = std::fs::create_dir_all(&spill_dir);
            let result =
                runner::execute(&workspace, &origin_for_work, &http, &mut vars, Sender { client: &client, spill_dir: &spill_dir, scripts });
            let shown = result.as_ref().ok().map(|exec| show_body(&exec.response));
            // Record SQLite history off the UI thread so frame redraws never hitch.
            let history_err = match (&result, history_path) {
                (Ok(exec), Some(path)) => History::open(&path)
                    .and_then(|h| h.record(&origin_for_work, &exec.request, &exec.response, &secrets))
                    .err()
                    .map(|e| format!("history: {e:#}")),
                _ => None,
            };
            (result, shown, vars, history_err)
        });
        let task = cx.spawn(async move |this, cx| {
            let (result, shown, vars, history_err) = work.await;
            let _ = this.update(cx, |this, cx| {
                this.finish_send(tab_id, generation, &origin_id, result, shown, vars, sent, history_err);
                cx.notify();
            });
        });
        // Smooth 100ms elapsed-time ticker while this tab stays in view.
        let ticker = cx.spawn(async move |this, cx| loop {
            bg_for_tick.timer(Duration::from_millis(100)).await;
            let keep_going = this.update(cx, |this, cx| {
                let alive = this.in_flight.get(&tab_id).is_some_and(|f| f.generation == generation);
                if alive && this.active_tab_id() == Some(tab_id) {
                    cx.notify();
                }
                alive
            });
            if !matches!(keep_going, Ok(true)) {
                break;
            }
        });
        self.in_flight.insert(tab_id, InFlight { generation, started: Instant::now(), _task: task, _ticker: ticker });
    }

    pub(super) fn cancel_send(&mut self) {
        // Dropping the task drops the result; the request itself finishes
        // on its thread and is ignored.
        if let Some(tab_id) = self.active_tab_id() {
            if self.in_flight.remove(&tab_id).is_some() {
                self.generation += 1;
                self.info("Cancelled");
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn finish_send(
        &mut self,
        tab_id: u64,
        generation: u64,
        origin_id: &str,
        result: Result<Execution>,
        shown: Option<Shown>,
        vars: Vars,
        sent: HttpSpec,
        history_err: Option<String>,
    ) {
        if !self.in_flight.get(&tab_id).is_some_and(|f| f.generation == generation) {
            return;
        }
        self.in_flight.remove(&tab_id);
        let is_active = self.active_tab_id() == Some(tab_id);
        // Even a failed send may have set cookies on the way (redirects).
        self.save_cookies();
        let exec = match result {
            Ok(exec) => exec,
            Err(e) => {
                let message = format!("{e:#}");
                let err_status = StatusInfo::new(0, "Error");
                let body = format!("Request failed\n\n{message}");
                if is_active {
                    self.status_line = Some(err_status);
                    self.response.editor.set_text(&body);
                    self.response.language = Language::Plain;
                    self.response_headers.editor.set_text("");
                    self.response_raw = false;
                    self.last = None;
                } else if let Some(tab) = self.tabs.iter_mut().find(|t| t.tab_id == tab_id) {
                    tab.view = Some(tabs::ResponseView {
                        text: body,
                        language: Language::Plain,
                        headers: String::new(),
                        sent_text: String::new(),
                        raw: false,
                        status: Some(err_status),
                        last: None,
                    });
                }
                return self.error(message);
            }
        };
        self.vars = vars;
        self.persist_vars();
        self.refresh_completion_words();

        if let Some(err) = history_err {
            self.error(err);
        }
        for line in exec.logs.iter().rev().take(1) {
            self.info(format!("script: {line}"));
        }

        let secrets = self.secret_values();
        let res = &exec.response;
        let label = format!("{} {}", res.status, res.reason).trim_end().to_string();
        let status =
            StatusInfo { timing: Some((res.elapsed, res.waiting)), size: Some(res.size()), ..StatusInfo::new(res.status, label.clone()) };
        let shown = shown.unwrap_or(Shown { text: String::new(), language: Language::Plain });
        let headers = headers_text(&res.headers);
        let sent_text = format_sent_request(&exec.request, &res.final_url, &secrets);
        let last = LastResponse { response: exec.response, sent };

        if is_active {
            self.status_line = Some(status);
            self.response.editor.set_text(&shown.text);
            self.response.language = shown.language;
            self.response_headers.editor.set_text(&headers);
            self.response_sent.editor.set_text(&sent_text);
            self.response_raw = false;
            self.last = Some(last);
        } else if let Some(tab) = self.tabs.iter_mut().find(|t| t.tab_id == tab_id) {
            if shown.text.len() <= 2 * 1024 * 1024 {
                tab.view = Some(tabs::ResponseView {
                    text: shown.text,
                    language: shown.language,
                    headers,
                    sent_text,
                    raw: false,
                    status: Some(status),
                    last: Some(last).filter(|l| l.response.bytes().is_some()),
                });
            }
            let who = if origin_id.is_empty() { "New request" } else { origin_id };
            self.info(format!("{label}  ·  {who}"));
        }
    }

    /// Switch the response view between pretty-printed and raw body text.
    pub(super) fn toggle_response_raw(&mut self) {
        let Some(last) = &self.last else { return };
        let Some(bytes) = last.response.bytes() else { return };
        let kind = pretty::detect(last.response.content_type(), bytes);
        if kind == BodyKind::Binary {
            return;
        }
        self.response_raw = !self.response_raw;
        let text = String::from_utf8_lossy(bytes);
        if self.response_raw {
            self.response.editor.set_text(&text);
            self.response.language = Language::Plain;
            self.info("Raw response");
        } else {
            self.response.editor.set_text(&pretty::pretty(kind, &text));
            self.response.language = language_for(kind);
            self.info("Pretty response");
        }
    }

    /// Script captures that belong to the environment are written back to
    /// its file (or the keychain for secrets).
    pub(super) fn persist_vars(&mut self) {
        let Some(mut file) = self.environment_file().cloned() else { return };
        match env::store_vars(&mut file, &self.vars, &self.secrets) {
            Ok(true) => {
                if let Err(e) = Arc::make_mut(&mut self.workspace).save_environment(file) {
                    self.error(format!("can't save environment: {e:#}"));
                }
            }
            Ok(false) => {}
            Err(e) => self.error(format!("can't store secret: {e:#}")),
        }
    }

    pub(super) fn copy_curl(&mut self, cx: &mut Context<Self>) {
        self.copy_curl_for(None, cx);
    }

    pub(super) fn copy_curl_for(&mut self, override_shell: Option<curl::Shell>, cx: &mut Context<Self>) {
        let mut vars = self.vars.clone();
        let id = self.current.clone().unwrap_or_default();
        let scripts = if self.trusted { Scripts::Run } else { Scripts::Skip };
        match runner::preview(&self.workspace, &id, &self.current_spec(), &mut vars, scripts) {
            Ok(request) => {
                let shell = override_shell.unwrap_or(match self.settings.curl_shell {
                    crate::settings::CurlShell::Posix => curl::Shell::Posix,
                    crate::settings::CurlShell::PowerShell => curl::Shell::PowerShell,
                    crate::settings::CurlShell::Auto => {
                        if cfg!(windows) {
                            curl::Shell::PowerShell
                        } else {
                            curl::Shell::Posix
                        }
                    }
                });
                cx.write_to_clipboard(ClipboardItem::new_string(curl::to_curl(&request, shell)));
                let kind = if shell == curl::Shell::PowerShell { "PowerShell" } else { "bash/WSL" };
                self.info(format!("Copied as curl ({kind}; includes your auth headers)"));
            }
            Err(e) => self.error(format!("{e:#}")),
        }
    }

    /// A curl command on the clipboard: fill this request with it, or make a
    /// new request from it. A response pasted with it (`curl -i` or `-v`
    /// output) shows in the response pane and is kept as a sample.
    pub(super) fn paste_curl(&mut self, new: bool, name: Option<&str>, cx: &mut Context<Self>) -> Result<String> {
        let text = cx.read_from_clipboard().and_then(|c| c.text()).ok_or_else(|| anyhow!("the clipboard has no text"))?;
        self.apply_curl(&text, new, name)
    }

    pub(super) fn apply_curl(&mut self, text: &str, new: bool, name: Option<&str>) -> Result<String> {
        let pasted = curl::from_paste(text).map_err(|e| anyhow!("not a curl command: {e:#}"))?;
        let sample = pasted.response.clone().map(|response| Sample {
            name: if response.status == 0 { "Pasted response".into() } else { format!("{} (pasted)", response.status) },
            request: Some(pasted.request.clone()),
            response,
        });

        let message = if new {
            if self.workspace.root.as_os_str().is_empty() {
                bail!("open a workspace folder first");
            }
            let id = match name {
                Some(name) => request_id(name)?,
                None => self.name_for(&pasted.request),
            };
            if self.workspace.request(&id).is_some() {
                bail!("{id} already exists");
            }
            // Saved as parsed, so what the editors don't show (basic auth
            // from -u) is kept.
            let file = ItemFile {
                info: Info { name: id.rsplit('/').next().unwrap_or(&id).to_string(), kind: "http".into(), ..Default::default() },
                http: Some(pasted.request.clone()),
                samples: sample.iter().cloned().collect(),
                ..Default::default()
            };
            Arc::make_mut(&mut self.workspace).save_request(&id, file)?;
            self.open_in_tab(Some(id.clone()));
            self.move_pane(Pane::Url);
            match &sample {
                Some(_) => format!("Made {id} from curl, with the pasted response as a sample"),
                None => format!("Made {id} from curl"),
            }
        } else {
            self.show_request_text(&RequestText::from_spec(&pasted.request));
            match (self.current.clone(), sample) {
                (Some(id), Some(sample)) => {
                    let name = sample.name.clone();
                    let mut file = self.workspace.request(&id).map(|e| e.file.clone()).ok_or_else(|| anyhow!("no request {id}"))?;
                    file.samples.push(sample);
                    Arc::make_mut(&mut self.workspace).save_request(&id, file)?;
                    format!("Filled from curl; the response is saved as sample \"{name}\". Ctrl-S keeps the request")
                }
                (None, Some(sample)) => {
                    self.pending_sample = Some(sample);
                    "Filled from curl. Save it (Ctrl-S or :w folder/name) to keep it and its response as a sample".into()
                }
                (_, None) => "Filled from curl. Ctrl-S (or :w folder/name) keeps it".into(),
            }
        };
        if let Some(response) = &pasted.response {
            self.show_pasted_response(response);
        }
        Ok(message)
    }

    /// A name for a request made from curl: the end of its URL path,
    /// `-2`, `-3`... if taken.
    fn name_for(&self, http: &HttpSpec) -> String {
        let path = http.url.split(['?', '#']).next().unwrap_or("");
        let path = path.split_once("://").map_or(path, |(_, rest)| rest.split_once('/').map_or("", |(_, p)| p));
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty() && !p.starts_with("{{")).collect();
        let base = match parts.as_slice() {
            [.., parent, last] if last.chars().all(|c| c.is_ascii_digit()) => format!("{parent}-{last}"),
            [.., last] => last.to_string(),
            [] => "request".into(),
        };
        let base = request_id(&base).unwrap_or_else(|_| "request".into());
        let base = format!("{}-{base}", http.method.to_ascii_lowercase());
        (1..)
            .map(|n| if n == 1 { base.clone() } else { format!("{base}-{n}") })
            .find(|id| self.workspace.request(id).is_none())
            .unwrap_or(base)
    }

    fn show_pasted_response(&mut self, response: &SampleResponse) {
        let kind = pretty::detect("", response.body.as_bytes());
        self.response.editor.set_text(&pretty::pretty(kind, &response.body));
        self.response.language = language_for(kind);
        let headers: Vec<(String, String)> = response.headers.iter().map(|kv| (kv.name.clone(), kv.value.clone())).collect();
        self.response_headers.editor.set_text(&headers_text(&headers));
        let status = if response.status == 0 { "Response".to_string() } else { response.status.to_string() };
        self.status_line = Some(StatusInfo::new(response.status, status).note("pasted with the curl command"));
        self.last = None;
    }
    pub(super) fn save_sample(&mut self, name: Option<&str>) -> Result<String> {
        let id = self.current.clone().ok_or_else(|| anyhow!("save the request first (:w folder/name)"))?;
        let last = self.last.as_ref().ok_or_else(|| anyhow!("send the request first"))?;
        let res = &last.response;
        let mut body = res.text();
        body.truncate(floor_char_boundary(&body, SAMPLE_BODY_LIMIT));
        let mut file = self.workspace.request(&id).map(|e| e.file.clone()).ok_or_else(|| anyhow!("no request {id}"))?;
        let name = name.map(str::to_string).unwrap_or_else(|| format!("{} {}", res.status, res.reason));
        file.samples.push(Sample {
            name: name.clone(),
            request: Some(last.sent.clone()),
            response: SampleResponse { status: res.status, headers: res.headers.iter().map(|(k, v)| KeyValue::new(k, v)).collect(), body },
        });
        Arc::make_mut(&mut self.workspace).save_request(&id, file)?;
        Ok(format!("Saved sample \"{name}\""))
    }

    pub(super) fn show_sample(&mut self, index: usize) {
        let Some(sample) =
            self.current.as_deref().and_then(|id| self.workspace.request(id)).and_then(|e| e.file.samples.get(index)).cloned()
        else {
            return;
        };
        let kind = pretty::detect("", sample.response.body.as_bytes());
        self.response.editor.set_text(&pretty::pretty(kind, &sample.response.body));
        self.response.language = language_for(kind);
        let headers: Vec<(String, String)> = sample.response.headers.iter().map(|kv| (kv.name.clone(), kv.value.clone())).collect();
        self.response_headers.editor.set_text(&headers_text(&headers));
        self.status_line =
            Some(StatusInfo::new(sample.response.status, sample.response.status.to_string()).note(format!("sample \"{}\"", sample.name)));
        self.last = None;
    }

    pub(super) fn show_history(&mut self, id: i64) {
        let Some(entry) = self.history.as_ref().and_then(|h| h.get(id).ok().flatten()) else { return };
        let kind = pretty::detect("", entry.response_body.as_bytes());
        self.response.editor.set_text(&pretty::pretty(kind, &entry.response_body));
        self.response.language = language_for(kind);
        self.response_headers.editor.set_text(&headers_text(&entry.response_headers));
        let s = &entry.summary;
        let status = s.status.unwrap_or(0);
        self.status_line = Some(StatusInfo {
            timing: Some((Duration::from_millis(s.elapsed_ms.max(0) as u64), Duration::ZERO)),
            ..StatusInfo::new(status, status.to_string()).note(format!("from history: {} {}", s.method, s.url))
        });
        self.last = None;
    }
}

/// Form fields with `@/home/me/x.pdf` style paths become real paths.
pub(super) fn resolve_file_fields(http: &mut HttpSpec, style: &PathStyle) {
    let Some(body) = http.body.as_mut() else { return };
    if let Some(BodyData::Fields(fields)) = body.data.as_mut() {
        for field in fields.iter_mut().filter(|f| f.is_file()) {
            field.value = paths::resolve(&field.value, style).to_string_lossy().into_owned();
        }
    }
}

pub(super) fn show_body(res: &Response) -> Shown {
    let Some(bytes) = res.bytes() else {
        return Shown {
            text: format!("The body is {} and was kept on disk.\nSave it with :saveas <file>", human_size(res.size())),
            language: Language::Plain,
        };
    };
    let kind = pretty::detect(res.content_type(), bytes);
    if kind == BodyKind::Binary {
        let ct = if res.content_type().is_empty() { "unknown type" } else { res.content_type() };
        return Shown {
            text: format!("Binary body ({ct}, {}).\nSave it with :saveas <file>", human_size(res.size())),
            language: Language::Plain,
        };
    }
    let text = String::from_utf8_lossy(bytes);
    Shown { text: pretty::pretty(kind, &text), language: language_for(kind) }
}

pub(super) fn language_for(kind: BodyKind) -> Language {
    match kind {
        BodyKind::Json => Language::Json,
        BodyKind::Html | BodyKind::Xml => Language::Markup,
        BodyKind::Text | BodyKind::Binary => Language::Plain,
    }
}

pub(super) fn headers_text(headers: &[(String, String)]) -> String {
    headers.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join("\n")
}

/// Human-readable view of the resolved request that actually went over the wire
/// (secrets masked, final URL shown if redirected).
pub(super) fn format_sent_request(req: &qurir_core::request::PreparedRequest, final_url: &str, secrets: &[String]) -> String {
    let mask = |s: &str| env::mask(s, secrets);
    let mut out = format!("{} {}\n", req.method, mask(&req.url));
    if !final_url.is_empty() && final_url != req.url {
        out.push_str(&format!("→ Final URL: {}\n", mask(final_url)));
    }
    if !req.headers.is_empty() {
        out.push('\n');
        for (k, v) in &req.headers {
            let masked = if matches!(k.to_ascii_lowercase().as_str(), "authorization" | "cookie" | "x-api-key" | "proxy-authorization") {
                "••••••".to_string()
            } else {
                mask(v)
            };
            out.push_str(&format!("{k}: {masked}\n"));
        }
    }
    match &req.body {
        qurir_core::request::PreparedBody::None => {}
        qurir_core::request::PreparedBody::Text(text) => {
            out.push('\n');
            out.push_str(&mask(text));
        }
        qurir_core::request::PreparedBody::Form(fields) => {
            out.push('\n');
            for (k, v) in fields {
                out.push_str(&format!("{k}={}\n", mask(v)));
            }
        }
        qurir_core::request::PreparedBody::Multipart(parts) => {
            out.push('\n');
            for part in parts {
                match &part.value {
                    qurir_core::request::PartValue::Text(v) => out.push_str(&format!("{}={}\n", part.name, mask(v))),
                    qurir_core::request::PartValue::File(p) => out.push_str(&format!("{}=@{p}\n", part.name)),
                }
            }
        }
        qurir_core::request::PreparedBody::File(path) => {
            out.push_str(&format!("\n<file: {path}>"));
        }
    }
    out.trim_end().to_string()
}
