//! Running one request end to end: inherit, fill variables, run scripts,
//! send, run scripts again.

use std::path::Path;

use anyhow::Result;

use crate::http::{HttpClient, Response};
use crate::model::HttpSpec;
use crate::request::{prepare, PreparedRequest};
use crate::script::{run_after, run_before};
use crate::vars::Vars;
use crate::workspace::Workspace;

#[derive(Debug, Clone)]
pub struct Execution {
    /// What was actually sent, after before-request scripts.
    pub request: PreparedRequest,
    pub response: Response,
    pub logs: Vec<String>,
}

/// Whether a workspace's scripts may run. Scripts can rewrite requests
/// (URL, headers), so a workspace from someone else must not run them
/// until the user trusts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scripts {
    Run,
    Skip,
}

fn resolve(workspace: &Workspace, id: &str, http: &HttpSpec, scripts: Scripts) -> crate::workspace::ResolvedSpec {
    let mut spec = workspace.resolve(id, http);
    if scripts == Scripts::Skip {
        spec.scripts.clear();
    }
    spec
}

/// Prepare without sending (for curl export and previews). Runs
/// before-request scripts so the preview matches what would be sent.
pub fn preview(workspace: &Workspace, id: &str, http: &HttpSpec, vars: &mut Vars, scripts: Scripts) -> Result<PreparedRequest> {
    let spec = resolve(workspace, id, http, scripts);
    let mut request = prepare(&spec, vars);
    run_before(&spec.scripts, &mut request, vars)?;
    Ok(request)
}

/// What sending needs besides the request itself.
#[derive(Clone, Copy)]
pub struct Sender<'a> {
    pub client: &'a HttpClient,
    /// Where bodies too large to keep in memory are written.
    pub spill_dir: &'a Path,
    pub scripts: Scripts,
}

/// Send `http` (the possibly unsaved editor state of request `id`).
/// `vars` is updated by scripts.
pub fn execute(workspace: &Workspace, id: &str, http: &HttpSpec, vars: &mut Vars, sender: Sender) -> Result<Execution> {
    let spec = resolve(workspace, id, http, sender.scripts);
    let mut request = prepare(&spec, vars);

    let mut logs = run_before(&spec.scripts, &mut request, vars)?.logs;
    let response = sender.client.send(&request, sender.spill_dir)?;
    logs.extend(run_after(&spec.scripts, &request, &response, vars)?.logs);

    Ok(Execution { request, response, logs })
}
