//! Running a chain in the background, with live progress.

use super::*;

impl Qurir {
    /// Run a chain on a background thread. Steps show up in the response
    /// pane as they finish; Esc stops before the next step.
    pub(super) fn run_chain(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.chain.is_some() {
            return self.error("A chain is already running (Esc to stop it)");
        }
        let Some(entry) = self.workspace.chains.iter().find(|c| c.id == id).cloned() else {
            return self.error(format!("no chain named {id}"));
        };
        let client = match self.client() {
            Ok(client) => client,
            Err(e) => return self.error(format!("{e:#}")),
        };
        let name = if entry.file.name.is_empty() { entry.id.clone() } else { entry.file.name.clone() };
        let steps: Arc<Mutex<Vec<StepResult>>> = Arc::default();
        let cancel = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));

        let workspace = self.workspace.clone();
        let mut vars = self.vars.clone();
        let scripts = if self.trusted { Scripts::Run } else { Scripts::Skip };
        let spill_dir = std::env::temp_dir().join("qurir");
        let (progress, stop, finished) = (steps.clone(), cancel.clone(), done.clone());
        let executor = cx.background_executor().clone();

        let work = executor.spawn(async move {
            let _ = std::fs::create_dir_all(&spill_dir);
            let on_step = |step: &StepResult| {
                if let Ok(mut steps) = progress.lock() {
                    steps.push(step.clone());
                }
            };
            chain::run(&workspace, &entry.file, &mut vars, Sender { client: &client, spill_dir: &spill_dir, scripts }, &stop, on_step);
            finished.store(true, Ordering::Release);
            vars
        });
        let task = cx.spawn(async move |this, cx| {
            // Redraw while it runs so each step appears as soon as it ends.
            while !done.load(Ordering::Acquire) {
                executor.timer(Duration::from_millis(100)).await;
                if this
                    .update(cx, |this, cx| {
                        this.show_chain_progress();
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let vars = work.await;
            let _ = this.update(cx, |this, cx| {
                this.finish_chain(vars);
                cx.notify();
            });
        });

        self.chain = Some(ChainRun { name, total: steps_len(&self.workspace, id), steps, cancel, shown: None, _task: task });
        self.show_chain_progress();
        self.pane = Pane::Response;
        self.response_tab = ResponseTab::Body;
    }

    pub(super) fn cancel_chain(&mut self) {
        if let Some(run) = &self.chain {
            run.cancel.store(true, Ordering::Release);
            self.info(format!("Stopping {} after the current step", run.name));
        }
    }

    pub(super) fn show_chain_progress(&mut self) {
        let secrets = self.secret_values();
        let Some(run) = &mut self.chain else { return };
        let steps = run.steps.lock().map(|s| s.clone()).unwrap_or_default();
        // Only redraw when a step finished, so the report can be scrolled meanwhile.
        if run.shown == Some(steps.len()) {
            return;
        }
        run.shown = Some(steps.len());
        let ok = steps.iter().filter(|s| s.ok()).count();
        let text = chain_report(&run.name, run.total, &steps, &secrets, true);
        let failed = steps.iter().any(|s| !s.ok());
        let line = format!("Chain {}  ·  {ok}/{} ok", run.name, run.total);
        self.status_line = Some(StatusInfo::new(if failed { 500 } else { 200 }, line));
        self.response.editor.set_text(&text);
        self.response.language = Language::Plain;
    }

    pub(super) fn finish_chain(&mut self, vars: Vars) {
        self.show_chain_progress();
        self.save_cookies();
        if let Some(run) = self.chain.take() {
            let steps = run.steps.lock().map(|s| s.clone()).unwrap_or_default();
            let secrets = self.secret_values();
            self.response.editor.set_text(&chain_report(&run.name, run.total, &steps, &secrets, false));
            let stopped = run.cancel.load(Ordering::Acquire) && steps.len() < run.total;
            let failed = steps.iter().filter(|s| !s.ok()).count();
            self.info(match (stopped, failed) {
                (true, _) => format!("Stopped {} after {} steps", run.name, steps.len()),
                (false, 0) => format!("{} finished: all {} steps ok", run.name, steps.len()),
                (false, n) => format!("{} finished with {n} failed step{}", run.name, if n == 1 { "" } else { "s" }),
            });
        }
        self.vars = vars;
        self.persist_vars();
        self.refresh_completion_words();
    }
}

pub(super) fn steps_len(ws: &Workspace, chain_id: &str) -> usize {
    ws.chains.iter().find(|c| c.id == chain_id).map_or(0, |c| c.file.steps.len())
}

/// The chain's progress as plain text, so it can be searched and yanked.
/// Captured values are masked when secret and shortened.
pub(super) fn chain_report(name: &str, total: usize, steps: &[StepResult], secrets: &[String], running: bool) -> String {
    let mut out = format!("Chain {name}  ·  {total} step{}\n\n", if total == 1 { "" } else { "s" });
    for step in steps {
        let mark = if step.ok() { "✓" } else { "✗" };
        let status = step.status.map_or("---".to_string(), |s| s.to_string());
        out.push_str(&format!("{mark} {status}  {:>6} ms  {}\n", step.elapsed.as_millis(), step.request_id));
        for (name, value) in &step.captured {
            out.push_str(&format!("      {name} = {}\n", truncate(&env::mask(value, secrets), 48)));
        }
        if let Some(error) = &step.error {
            out.push_str(&format!("      {error}\n"));
        }
    }
    if running && steps.len() < total {
        out.push_str("…  running\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chain_reports_mask_secrets() {
        let steps = vec![
            StepResult {
                request_id: "auth/login".into(),
                status: Some(200),
                elapsed: Duration::from_millis(120),
                captured: vec![("token".into(), "secret-token-value".into())],
                error: None,
            },
            StepResult {
                request_id: "auth/otp".into(),
                status: Some(500),
                elapsed: Duration::from_millis(80),
                captured: vec![],
                error: Some("boom".into()),
            },
        ];
        let report = chain_report("login", 3, &steps, &["secret-token-value".into()], true);
        assert!(report.contains("✓ 200"));
        assert!(report.contains("token = ••••••"));
        assert!(!report.contains("secret-token-value"));
        assert!(report.contains("✗ 500"));
        assert!(report.ends_with("…  running\n"));
    }
}
