//! A workspace: one folder on disk, in the OpenCollection layout Vector uses,
//! so the same folder opens in Vector, Bruno and here.
//!
//! ```text
//! opencollection.yml       defaults for everything (auth, headers, scripts)
//! vector.yml               base URL, e.g. {{baseUrl}}
//! folders/auth.yml         URL prefix for the `auth` folder
//! requests/auth/login.yml  a request; its id is `auth/login`
//! requests/auth/folder.yml folder defaults
//! environments/dev.yml
//! chains/login.yml         chains (Vector's `flows/` is read too)
//! ```
//! A Bruno-style collection without `requests/` is read from the root.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::de::DeserializeOwned;
use serde::Serialize;
use walkdir::WalkDir;

use crate::model::*;

#[derive(Debug, Clone)]
pub struct RequestEntry {
    /// Path under the requests root without `.yml`, e.g. `auth/login`.
    pub id: String,
    pub path: PathBuf,
    pub file: ItemFile,
}

impl RequestEntry {
    pub fn name(&self) -> &str {
        if self.file.info.name.is_empty() {
            self.id.rsplit('/').next().unwrap_or(&self.id)
        } else {
            &self.file.info.name
        }
    }

    pub fn folder(&self) -> &str {
        match self.id.rsplit_once('/') {
            Some((folder, _)) => folder,
            None => "",
        }
    }

    pub fn http(&self) -> HttpSpec {
        self.file.http.clone().unwrap_or_default()
    }
}

#[derive(Debug, Clone)]
pub struct EnvironmentEntry {
    pub path: PathBuf,
    pub file: EnvironmentFile,
}

#[derive(Debug, Clone)]
pub struct ChainEntry {
    pub id: String,
    pub path: PathBuf,
    pub file: ChainFile,
}

#[derive(Debug, Clone)]
pub struct Workspace {
    pub root: PathBuf,
    pub requests_root: PathBuf,
    pub collection: CollectionFile,
    pub base_url: Option<String>,
    /// Folder id -> URL prefix.
    pub folder_prefixes: BTreeMap<String, String>,
    /// Folder id -> `folder.yml`.
    pub folders: BTreeMap<String, ItemFile>,
    pub requests: Vec<RequestEntry>,
    pub environments: Vec<EnvironmentEntry>,
    pub chains: Vec<ChainEntry>,
}

/// A request after inheritance, before `{{variables}}` are filled in.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedSpec {
    pub method: String,
    pub url: String,
    pub params: Vec<KeyValue>,
    pub headers: Vec<KeyValue>,
    pub body: Option<Body>,
    pub auth: AuthConfig,
    pub scripts: Vec<Script>,
}

impl Workspace {
    /// Whether `dir` already looks like an OpenCollection / Qurir workspace.
    pub fn is_workspace(dir: &Path) -> bool {
        dir.join("opencollection.yml").is_file() || dir.join("requests").is_dir()
    }

    /// Immediate subdirectories of `dir` that are workspaces, sorted by path.
    pub fn discover_children(dir: &Path) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
        let mut found: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir() && Self::is_workspace(p)).collect();
        found.sort();
        found
    }

    /// Whether `dir` has no entries yet (safe to initialize without asking).
    pub fn is_empty_dir(dir: &Path) -> bool {
        fs::read_dir(dir).map(|mut it| it.next().is_none()).unwrap_or(true)
    }

    pub fn create(root: &Path, name: &str) -> Result<Workspace> {
        fs::create_dir_all(root.join("requests"))?;
        fs::create_dir_all(root.join("environments"))?;
        let collection = CollectionFile {
            opencollection: Some("1.0.0".into()),
            info: Info { name: name.into(), ..Default::default() },
            ..Default::default()
        };
        write_yaml(&root.join("opencollection.yml"), &collection)?;
        Workspace::load(root)
    }

    pub fn load(root: &Path) -> Result<Workspace> {
        let requests_root = if root.join("requests").is_dir() { root.join("requests") } else { root.to_path_buf() };

        let collection = read_yaml_or_default(&root.join("opencollection.yml"))?;
        let base_url = read_yaml_or_default::<PrefixFile>(&root.join("vector.yml"))?.base_url;
        let (folders, requests) = load_items(&requests_root)?;

        Ok(Workspace {
            root: root.to_path_buf(),
            collection,
            base_url,
            folder_prefixes: load_prefixes(&root.join("folders"))?,
            folders,
            requests,
            environments: load_environments(&root.join("environments"))?,
            chains: load_chains(root)?,
            requests_root,
        })
    }

    pub fn name(&self) -> String {
        if !self.collection.info.name.is_empty() {
            return self.collection.info.name.clone();
        }
        match self.root.file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => String::new(),
        }
    }

    pub fn request(&self, id: &str) -> Option<&RequestEntry> {
        self.requests.iter().find(|r| r.id == id)
    }

    pub fn environment(&self, name: &str) -> Option<&EnvironmentEntry> {
        self.environments.iter().find(|e| e.file.name.eq_ignore_ascii_case(name))
    }

    /// Apply everything a request inherits: URL prefixes, headers, auth, scripts.
    pub fn resolve(&self, id: &str, http: &HttpSpec) -> ResolvedSpec {
        let folders = folder_chain(id);

        ResolvedSpec {
            method: http.method.to_uppercase(),
            url: self.resolve_url(&folders, &http.url),
            params: http.params.iter().filter(|p| !p.disabled).cloned().collect(),
            headers: self.resolve_headers(&folders, &http.headers),
            body: http.body.clone(),
            auth: self.resolve_auth(&folders, http.auth.as_ref()),
            scripts: self.resolve_scripts(&folders, id),
        }
    }

    fn folder_defaults(&self, folder: &str) -> Option<&Defaults> {
        self.folders.get(folder)?.request.as_ref()
    }

    fn resolve_url(&self, folders: &[String], url: &str) -> String {
        if is_absolute(url) {
            return url.to_string();
        }
        let mut full = self.base_url.clone().unwrap_or_default();
        for folder in folders {
            if let Some(prefix) = self.folder_prefixes.get(folder) {
                full = join_url(&full, prefix);
            }
        }
        join_url(&full, url)
    }

    /// Collection, then folders, then the request. A later header replaces
    /// an earlier one with the same name.
    fn resolve_headers(&self, folders: &[String], own: &[KeyValue]) -> Vec<KeyValue> {
        let mut levels: Vec<&[KeyValue]> = Vec::new();
        if let Some(d) = &self.collection.request {
            levels.push(&d.headers);
        }
        for folder in folders {
            if let Some(d) = self.folder_defaults(folder) {
                levels.push(&d.headers);
            }
        }
        levels.push(own);

        let mut headers: Vec<KeyValue> = Vec::new();
        for header in levels.into_iter().flatten() {
            if header.disabled {
                continue;
            }
            headers.retain(|h| !h.name.eq_ignore_ascii_case(&header.name));
            headers.push(header.clone());
        }
        headers
    }

    /// The closest level that sets auth (anything but `inherit`) wins.
    fn resolve_auth(&self, folders: &[String], own: Option<&AuthSpec>) -> AuthConfig {
        let mut levels: Vec<Option<&AuthSpec>> = Vec::new();
        levels.push(self.collection.request.as_ref().and_then(|d| d.auth.as_ref()));
        for folder in folders {
            levels.push(self.folder_defaults(folder).and_then(|d| d.auth.as_ref()));
        }
        levels.push(own);

        let mut auth = AuthConfig::None;
        for spec in levels.into_iter().flatten() {
            match spec {
                AuthSpec::Config(AuthConfig::Inherit) => {}
                AuthSpec::Config(config) => auth = config.clone(),
                AuthSpec::Mode(mode) if mode == "none" => auth = AuthConfig::None,
                AuthSpec::Mode(_) => {}
            }
        }
        auth
    }

    fn resolve_scripts(&self, folders: &[String], id: &str) -> Vec<Script> {
        let mut scripts = Vec::new();
        if let Some(runtime) = &self.collection.runtime {
            scripts.extend(runtime.scripts.iter().cloned());
        }
        for folder in folders {
            if let Some(item) = self.folders.get(folder) {
                scripts.extend(item.scripts().iter().cloned());
            }
        }
        if let Some(entry) = self.request(id) {
            scripts.extend(entry.file.scripts().iter().cloned());
        }
        scripts
    }

    pub fn save_request(&mut self, id: &str, file: ItemFile) -> Result<()> {
        if let Some(entry) = self.requests.iter_mut().find(|r| r.id == id) {
            write_yaml(&entry.path, &file)?;
            entry.file = file;
            return Ok(());
        }
        anyhow::ensure!(is_safe_id(id), "request names are folder/name paths inside the workspace: {id}");
        let path = self.requests_root.join(format!("{id}.yml"));
        write_yaml(&path, &file)?;
        self.requests.push(RequestEntry { id: id.to_string(), path, file });
        sort_requests(&mut self.requests);
        Ok(())
    }

    /// Move a request to a new name (and folder). Its file moves with it.
    pub fn rename_request(&mut self, id: &str, new_id: &str) -> Result<()> {
        anyhow::ensure!(is_safe_id(new_id), "request names are folder/name paths inside the workspace: {new_id}");
        anyhow::ensure!(self.request(new_id).is_none(), "{new_id} already exists");
        let entry = self.requests.iter_mut().find(|r| r.id == id).with_context(|| format!("no request {id}"))?;
        let path = self.requests_root.join(format!("{new_id}.yml"));
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::rename(&entry.path, &path).with_context(|| format!("moving {}", entry.path.display()))?;
        entry.id = new_id.to_string();
        entry.path = path;
        sort_requests(&mut self.requests);
        Ok(())
    }

    /// Drag and drop: move a request into `folder` (`""` is the top level),
    /// just before `before` (or last). Renumbers `seq` in that folder,
    /// writing only the files whose position changed. Returns the new id.
    pub fn move_request(&mut self, id: &str, folder: &str, before: Option<&str>) -> Result<String> {
        let name = id.rsplit('/').next().unwrap_or(id);
        let new_id = if folder.is_empty() { name.to_string() } else { format!("{folder}/{name}") };
        if new_id != id {
            self.rename_request(id, &new_id)?;
        }
        let mut order: Vec<String> =
            self.requests.iter().filter(|r| r.folder() == folder && r.id != new_id).map(|r| r.id.clone()).collect();
        let at = before.and_then(|b| order.iter().position(|r| r == b)).unwrap_or(order.len());
        order.insert(at, new_id.clone());
        for (n, rid) in order.iter().enumerate() {
            let seq = Some(n as f64 + 1.0);
            let Some(entry) = self.requests.iter_mut().find(|r| &r.id == rid) else { continue };
            if entry.file.info.seq != seq {
                entry.file.info.seq = seq;
                write_yaml(&entry.path, &entry.file)?;
            }
        }
        sort_requests(&mut self.requests);
        Ok(new_id)
    }

    /// Delete a request's file. Folders it leaves empty stay on disk.
    pub fn delete_request(&mut self, id: &str) -> Result<()> {
        let index = self.requests.iter().position(|r| r.id == id).with_context(|| format!("no request {id}"))?;
        fs::remove_file(&self.requests[index].path).with_context(|| format!("deleting {}", self.requests[index].path.display()))?;
        self.requests.remove(index);
        Ok(())
    }

    /// The request's URL with the base URL and folder prefixes in front, as
    /// it is sent (variables not filled in yet).
    pub fn full_url(&self, id: &str, url: &str) -> String {
        self.resolve_url(&folder_chain(id), url)
    }

    pub fn save_environment(&mut self, file: EnvironmentFile) -> Result<()> {
        if let Some(entry) = self.environments.iter_mut().find(|e| e.file.name == file.name) {
            write_yaml(&entry.path, &file)?;
            entry.file = file;
            return Ok(());
        }
        let path = self.root.join("environments").join(format!("{}.yml", slug(&file.name)));
        write_yaml(&path, &file)?;
        self.environments.push(EnvironmentEntry { path, file });
        Ok(())
    }

    /// Delete an environment file from the workspace.
    pub fn delete_environment(&mut self, name: &str) -> Result<()> {
        let index = self
            .environments
            .iter()
            .position(|e| e.file.name.eq_ignore_ascii_case(name))
            .with_context(|| format!("no environment named {name}"))?;
        fs::remove_file(&self.environments[index].path).with_context(|| format!("deleting {}", self.environments[index].path.display()))?;
        self.environments.remove(index);
        Ok(())
    }

    /// Untracked local state: history, cookies.
    pub fn local_dir(&self) -> PathBuf {
        self.root.join(".apiclient")
    }
}

// ---------------------------------------------------------------- loading

fn load_prefixes(dir: &Path) -> Result<BTreeMap<String, String>> {
    let mut prefixes = BTreeMap::new();
    for path in yaml_files(dir) {
        let file: PrefixFile = read_yaml(&path)?;
        if let Some(prefix) = file.base_url {
            prefixes.insert(item_id(dir, &path), prefix);
        }
    }
    Ok(prefixes)
}

fn load_items(dir: &Path) -> Result<(BTreeMap<String, ItemFile>, Vec<RequestEntry>)> {
    const SKIP_DIRS: [&str; 7] = ["environments", "chains", "flows", "folders", ".apiclient", ".git", "node_modules"];
    const SKIP_FILES: [&str; 3] = ["opencollection.yml", "vector.yml", "local.yml"];

    let mut folders = BTreeMap::new();
    let mut requests = Vec::new();

    for path in yaml_files(dir) {
        let rel = path.strip_prefix(dir).unwrap_or(&path);
        let top = rel.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned());
        if rel.components().count() > 1 && top.as_deref().is_some_and(|t| SKIP_DIRS.contains(&t)) {
            continue;
        }
        let file_name = path.file_name().unwrap_or_default().to_string_lossy();
        if SKIP_FILES.contains(&file_name.as_ref()) {
            continue;
        }
        // Files that are not requests (other YAML) are skipped.
        let Ok(file) = read_yaml::<ItemFile>(&path) else { continue };

        if file_name.starts_with("folder.") || file.info.kind == "folder" {
            let folder_id = item_id(dir, &path);
            let folder_id = folder_id.rsplit_once('/').map(|(f, _)| f).unwrap_or("");
            folders.insert(folder_id.to_string(), file);
        } else if file.http.is_some() {
            requests.push(RequestEntry { id: item_id(dir, &path), path, file });
        }
    }

    sort_requests(&mut requests);
    Ok((folders, requests))
}

/// Folder first, then `seq`, then id.
fn sort_requests(requests: &mut [RequestEntry]) {
    requests.sort_by(|a, b| {
        let seq_a = a.file.info.seq.unwrap_or(f64::MAX);
        let seq_b = b.file.info.seq.unwrap_or(f64::MAX);
        a.folder().cmp(b.folder()).then(seq_a.total_cmp(&seq_b)).then(a.id.cmp(&b.id))
    });
}

fn load_environments(dir: &Path) -> Result<Vec<EnvironmentEntry>> {
    let mut envs = Vec::new();
    for path in yaml_files(dir) {
        let file = read_yaml(&path)?;
        envs.push(EnvironmentEntry { path, file });
    }
    Ok(envs)
}

/// Chains live in `chains/`; Vector keeps the same files in `flows/`.
fn load_chains(root: &Path) -> Result<Vec<ChainEntry>> {
    let mut chains = Vec::new();
    for dir in [root.join("chains"), root.join("flows")] {
        for path in yaml_files(&dir) {
            let file = read_yaml(&path)?;
            chains.push(ChainEntry { id: item_id(&dir, &path), path, file });
        }
    }
    Ok(chains)
}

// ---------------------------------------------------------------- helpers

/// All `.yml`/`.yaml` files under `dir`, sorted. Empty if `dir` is missing.
fn yaml_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> =
        WalkDir::new(dir).into_iter().filter_map(|e| e.ok()).map(|e| e.into_path()).filter(|p| p.is_file() && is_yaml(p)).collect();
    files.sort();
    files
}

fn is_yaml(path: &Path) -> bool {
    matches!(path.extension().and_then(|e| e.to_str()), Some("yml" | "yaml"))
}

/// `root/auth/login.yml` -> `auth/login`.
fn item_id(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path).with_extension("");
    rel.to_string_lossy().replace('\\', "/")
}

/// `a/b/c` -> `["a", "a/b"]`: the folders containing a request.
fn folder_chain(id: &str) -> Vec<String> {
    let parts: Vec<&str> = id.split('/').collect();
    (1..parts.len()).map(|n| parts[..n].join("/")).collect()
}

fn read_yaml<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let text = if text.trim().is_empty() { "{}" } else { &text };
    serde_yaml_ng::from_str(text).with_context(|| format!("parsing {}", path.display()))
}

fn read_yaml_or_default<T: DeserializeOwned + Default>(path: &Path) -> Result<T> {
    if path.exists() {
        read_yaml(path)
    } else {
        Ok(T::default())
    }
}

/// Write through a temp file so a crash never leaves half a request on disk.
pub fn write_yaml<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("yml.tmp");
    fs::write(&tmp, serde_yaml_ng::to_string(value)?)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn is_absolute(url: &str) -> bool {
    let url = url.trim_start().to_ascii_lowercase();
    url.starts_with("http://") || url.starts_with("https://") || url.starts_with("{{")
}

pub fn join_url(base: &str, tail: &str) -> String {
    if base.is_empty() || tail.starts_with('?') {
        return format!("{base}{tail}");
    }
    if tail.is_empty() {
        return base.to_string();
    }
    format!("{}/{}", base.trim_end_matches('/'), tail.trim_start_matches('/'))
}

/// `folder/name` with no way out of the workspace: no `..`, no absolute
/// paths, no drive letters or backslashes.
pub fn is_safe_id(id: &str) -> bool {
    !id.is_empty() && id.split('/').all(|part| !part.is_empty() && part != "." && part != ".." && !part.contains(['\\', ':', '\0']))
}

pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_ids_cannot_leave_the_workspace() {
        assert!(is_safe_id("auth/login"));
        for bad in ["", "../x", "a/../../x", "/etc/x", "C:/x", "a\\..\\x", "a//b", "./x"] {
            assert!(!is_safe_id(bad), "{bad}");
        }
        let dir = tempfile::tempdir().unwrap();
        let mut ws = Workspace::create(dir.path(), "t").unwrap();
        assert!(ws.save_request("../escape", ItemFile::default()).is_err());
        assert!(ws.save_request("auth/login", ItemFile::default()).is_ok());
    }

    #[test]
    fn drag_and_drop_moves_and_orders() {
        let dir = tempfile::tempdir().unwrap();
        let mut ws = Workspace::create(dir.path(), "t").unwrap();
        let http = || ItemFile {
            info: crate::model::Info { kind: "http".into(), ..Default::default() },
            http: Some(Default::default()),
            ..Default::default()
        };
        for id in ["auth/login", "auth/logout", "users/list", "health"] {
            ws.save_request(id, http()).unwrap();
        }
        let ids = |ws: &Workspace| ws.requests.iter().map(|r| r.id.clone()).collect::<Vec<_>>();

        // Into another folder, before a request there.
        assert_eq!(ws.move_request("users/list", "auth", Some("auth/logout")).unwrap(), "auth/list");
        assert_eq!(ids(&ws), ["health", "auth/login", "auth/list", "auth/logout"]);
        // Within a folder, to the top; then out to the top level, last.
        ws.move_request("auth/logout", "auth", Some("auth/login")).unwrap();
        assert_eq!(ids(&ws), ["health", "auth/logout", "auth/login", "auth/list"]);
        assert_eq!(ws.move_request("auth/list", "", None).unwrap(), "list");
        assert_eq!(ids(&ws), ["health", "list", "auth/logout", "auth/login"]);

        // The order is on disk: it survives a reload.
        let again = Workspace::load(dir.path()).unwrap();
        assert_eq!(ids(&again), ids(&ws));
        // A name already taken in the target folder is refused, nothing moved.
        ws.save_request("auth/health", ItemFile::default()).unwrap();
        assert!(ws.move_request("health", "auth", None).is_err());
        assert!(ws.request("health").is_some());
    }

    #[test]
    fn detects_workspaces_and_child_workspaces_without_writing() {
        let parent = tempfile::tempdir().unwrap();
        assert!(!Workspace::is_workspace(parent.path()));
        assert!(Workspace::is_empty_dir(parent.path()));

        let a = parent.path().join("alpha");
        let b = parent.path().join("beta");
        let plain = parent.path().join("notes");
        Workspace::create(&a, "Alpha").unwrap();
        Workspace::create(&b, "Beta").unwrap();
        fs::create_dir_all(&plain).unwrap();

        assert!(!Workspace::is_workspace(parent.path()));
        assert!(!Workspace::is_empty_dir(parent.path()));
        assert_eq!(Workspace::discover_children(parent.path()), vec![a.clone(), b]);

        let mut ws = Workspace::load(&a).unwrap();
        ws.save_environment(EnvironmentFile { name: "dev".into(), ..Default::default() }).unwrap();
        assert!(ws.environment("dev").is_some());
        ws.delete_environment("dev").unwrap();
        assert!(ws.environment("dev").is_none());
    }
}
