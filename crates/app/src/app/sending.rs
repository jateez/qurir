//! Sending the current request, and what comes back: responses, curl,
//! samples and history.

use super::*;

impl Qurir {
    pub(super) fn send(&mut self, cx: &mut Context<Self>) {
        let client = match self.client() {
            Ok(client) => client,
            Err(e) => return self.error(format!("{e:#}")),
        };
        let workspace = self.workspace.clone();
        let id = self.current.clone().unwrap_or_default();
        let mut http = self.current_spec();
        resolve_file_fields(&mut http, &self.path_style);
        let mut vars = self.vars.clone();
        let scripts = if self.trusted { Scripts::Run } else { Scripts::Skip };
        let spill_dir = std::env::temp_dir().join("qurir");

        self.generation += 1;
        let generation = self.generation;
        self.send_started = Some(Instant::now());
        self.note = None;

        let sent = http.clone();
        let work = cx.background_executor().spawn(async move {
            let _ = std::fs::create_dir_all(&spill_dir);
            let result = runner::execute(&workspace, &id, &http, &mut vars, Sender { client: &client, spill_dir: &spill_dir, scripts });
            let shown = result.as_ref().ok().map(|exec| show_body(&exec.response));
            (result, shown, vars)
        });
        self.sending = Some(cx.spawn(async move |this, cx| {
            let (result, shown, vars) = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.finish_send(result, shown, vars, sent);
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn cancel_send(&mut self) {
        // Dropping the task drops the result; the request itself finishes
        // on its thread and is ignored.
        if self.sending.take().is_some() {
            self.generation += 1;
            self.send_started = None;
            self.info("Cancelled");
        }
    }

    pub(super) fn finish_send(&mut self, result: Result<Execution>, shown: Option<Shown>, vars: Vars, sent: HttpSpec) {
        self.sending = None;
        self.send_started = None;
        let exec = match result {
            Ok(exec) => exec,
            Err(e) => {
                self.status_line = None;
                return self.error(format!("{e:#}"));
            }
        };
        self.vars = vars;
        self.persist_vars();
        self.refresh_completion_words();

        let secrets = self.secret_values();
        if let Some(history) = &self.history {
            let id = self.current.clone().unwrap_or_default();
            if let Err(e) = history.record(&id, &exec.request, &exec.response, &secrets) {
                self.error(format!("history: {e:#}"));
            }
        }
        for line in exec.logs.iter().rev().take(1) {
            self.info(format!("script: {line}"));
        }

        let res = &exec.response;
        self.status_line =
            Some((res.status, format!("{} {}  ·  {} ms  ·  {}", res.status, res.reason, res.elapsed.as_millis(), human_size(res.size()))));
        let shown = shown.unwrap_or(Shown { text: String::new(), language: Language::Plain });
        self.response.editor.set_text(&shown.text);
        self.response.language = shown.language;
        self.response_headers.editor.set_text(&headers_text(&res.headers));
        self.last = Some(LastResponse { response: exec.response, sent });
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
        let mut vars = self.vars.clone();
        let id = self.current.clone().unwrap_or_default();
        let scripts = if self.trusted { Scripts::Run } else { Scripts::Skip };
        match runner::preview(&self.workspace, &id, &self.current_spec(), &mut vars, scripts) {
            Ok(request) => {
                let shell = if cfg!(windows) { curl::Shell::PowerShell } else { curl::Shell::Posix };
                cx.write_to_clipboard(ClipboardItem::new_string(curl::to_curl(&request, shell)));
                self.info("Copied as curl (it includes your auth headers)");
            }
            Err(e) => self.error(format!("{e:#}")),
        }
    }

    /// Replace the current request with a curl command from the clipboard.
    pub(super) fn paste_curl(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return self.error("The clipboard has no text");
        };
        match curl::from_curl(&text) {
            Ok(http) => {
                let text = RequestText::from_spec(&http);
                self.url.editor.set_text(&text.url);
                self.headers.editor.set_text(&text.headers);
                self.params.editor.set_text(&text.params);
                self.body.editor.set_text(&text.body);
                self.info("Filled from curl. :w folder/name to keep it");
            }
            Err(e) => self.error(format!("not a curl command: {e:#}")),
        }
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
        self.status_line = Some((sample.response.status, format!("{}  ·  sample \"{}\"", sample.response.status, sample.name)));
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
        self.status_line = Some((status, format!("{status}  ·  {} ms  ·  from history: {} {}", s.elapsed_ms, s.method, s.url)));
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
