//! Paths as you'd type them, from Windows or from WSL.
//!
//! On Windows, Linux paths go through the WSL share, so `:open /home/me/api`
//! or a form field `file=@/home/me/id-card.pdf` work from either side:
//!
//! - `/mnt/c/Users/me` → `C:\Users\me`
//! - `/home/me/x`      → `\\wsl.localhost\<distro>\home\me\x`
//! - `wsl:~/x`         → the WSL home (`~` alone is the Windows home)
//! - `%APPDATA%\x`, `$HOME/x`, `~/x` → expanded
//!
//! Inside WSL (a Linux build) paths are used as typed, after expansion.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct PathStyle {
    pub windows: bool,
    /// WSL distribution name, e.g. `Ubuntu`.
    pub distro: String,
    pub home: Option<PathBuf>,
    /// The Linux home inside WSL, e.g. `/home/me`, for `wsl:~`.
    pub wsl_home: Option<String>,
}

impl PathStyle {
    pub fn native(distro: &str, wsl_home: Option<&str>) -> Self {
        Self { windows: cfg!(windows), distro: distro.to_string(), home: dirs::home_dir(), wsl_home: wsl_home.map(str::to_string) }
    }
}

/// Turn what the user typed into a path this process can open.
pub fn resolve(input: &str, style: &PathStyle) -> PathBuf {
    let input = expand_env(input.trim().trim_matches('"'));

    if let Some(rest) = input.strip_prefix("wsl:") {
        let rest = match (rest.strip_prefix('~'), &style.wsl_home) {
            (Some(tail), Some(home)) => format!("{}{tail}", home.trim_end_matches('/')),
            _ => rest.to_string(),
        };
        return linux_path(&rest, style);
    }
    if let Some(tail) = input.strip_prefix('~').filter(|t| t.is_empty() || t.starts_with(['/', '\\'])) {
        if let Some(home) = &style.home {
            let tail = tail.trim_start_matches(['/', '\\']);
            return if tail.is_empty() { home.clone() } else { home.join(native_separators(tail, style)) };
        }
    }
    if input.starts_with('/') {
        return linux_path(&input, style);
    }
    PathBuf::from(native_separators(&input, style))
}

/// Most entries one Tab lists, so a huge folder can't stall the window.
const MAX_LISTED: usize = 2000;

/// Tab completion for a path as typed: the entries of the folder it names
/// that start with its last part, written the way it was typed (`/home/me/`
/// stays a Linux path even on Windows). Folders end in a separator so the
/// next Tab goes inside. Hidden entries only when the part starts with `.`.
pub fn complete(typed: &str, style: &PathStyle) -> Vec<String> {
    let split = typed.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let (folder, part) = typed.split_at(split);
    if folder.is_empty() {
        // Nothing to list yet: offer the usual starting points.
        let mut starts = vec!["~/", "/home/", "/mnt/c/"];
        if style.windows {
            starts.extend(["wsl:~/", "%APPDATA%\\", "C:\\"]);
        }
        return starts.into_iter().filter(|s| s.starts_with(part)).map(str::to_string).collect();
    }
    let separator = if folder.ends_with('\\') { '\\' } else { '/' };
    let Ok(entries) = std::fs::read_dir(resolve(folder, style)) else { return Vec::new() };
    let part_lower = part.to_lowercase();
    let mut found: Vec<(bool, String)> = entries
        .take(MAX_LISTED)
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let visible = !name.starts_with('.') || part.starts_with('.');
            (visible && name.to_lowercase().starts_with(&part_lower)).then(|| (entry.path().is_dir(), name))
        })
        .collect();
    // Folders first, then by name.
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase())));
    found.into_iter().map(|(dir, name)| if dir { format!("{folder}{name}{separator}") } else { format!("{folder}{name}") }).collect()
}

/// Infer `/home/<user>` from a Windows WSL UNC path (`\\wsl.localhost\Ubuntu\home\me\...`).
pub fn infer_wsl_home(path: &Path, distro: &str) -> Option<String> {
    let raw = path.to_string_lossy();
    let linux = strip_wsl_prefix(&raw, distro)?;
    let rest = linux.strip_prefix("/home/")?;
    let user = rest.split('/').next().filter(|u| !u.is_empty())?;
    Some(format!("/home/{user}"))
}

/// Short, readable display of a path (turns `\\wsl.localhost\Ubuntu\home\me\x`
/// into `wsl:~/x`, and the OS home directory into `~/x`).
pub fn display_short(path: &Path, style: &PathStyle) -> String {
    let raw = path.to_string_lossy();
    if let Some(linux) = strip_wsl_prefix(&raw, &style.distro) {
        if let Some(home) = style.wsl_home.as_deref().map(|h| h.trim_end_matches('/')) {
            if let Some(tail) = linux.strip_prefix(home).filter(|t| t.is_empty() || t.starts_with('/')) {
                return format!("wsl:~{tail}");
            }
        }
        return format!("wsl:{linux}");
    }
    if let Some(home) = &style.home {
        if let Ok(rel) = path.strip_prefix(home) {
            let rel = rel.to_string_lossy().replace('\\', "/");
            return if rel.is_empty() { "~".into() } else { format!("~/{rel}") };
        }
    }
    raw.into_owned()
}

fn strip_wsl_prefix(raw: &str, distro: &str) -> Option<String> {
    for host in ["\\\\wsl.localhost\\", "\\\\wsl$\\"] {
        if let Some(rest) = raw.strip_prefix(host) {
            let (d, tail) = rest.split_once('\\').unwrap_or((rest, ""));
            if d.eq_ignore_ascii_case(distro) {
                return Some(format!("/{}", tail.replace('\\', "/")));
            }
        }
    }
    None
}

fn linux_path(path: &str, style: &PathStyle) -> PathBuf {
    if !style.windows {
        return PathBuf::from(path);
    }
    if let Some(rest) = path.strip_prefix("/mnt/") {
        let (drive, tail) = rest.split_once('/').unwrap_or((rest, ""));
        if drive.len() == 1 && drive.chars().all(|c| c.is_ascii_alphabetic()) {
            return PathBuf::from(format!("{}:\\{}", drive.to_ascii_uppercase(), tail.replace('/', "\\")));
        }
    }
    let tail = path.trim_start_matches('/').replace('/', "\\");
    PathBuf::from(format!("\\\\wsl.localhost\\{}\\{tail}", style.distro))
}

fn native_separators(path: &str, style: &PathStyle) -> String {
    if style.windows {
        path.replace('/', "\\")
    } else {
        path.to_string()
    }
}

/// Expand `%NAME%`, `${NAME}` and `$NAME`. Unknown names stay as typed.
fn expand_env(input: &str) -> String {
    expand_with(input, |name| std::env::var(name).ok())
}

fn expand_with(input: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = input;
    while let Some(start) = rest.find(['%', '$']) {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        // (name, bytes the whole reference takes)
        let reference = if rest[start..].starts_with('%') {
            after.find('%').map(|end| (&after[..end], end + 2))
        } else if let Some(braced) = after.strip_prefix('{') {
            braced.find('}').map(|end| (&braced[..end], end + 3))
        } else {
            let end = after.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(after.len());
            (end > 0).then(|| (&after[..end], end + 1))
        };
        match reference.and_then(|(name, len)| Some((lookup(name)?, len))) {
            Some((value, len)) => {
                out.push_str(&value);
                rest = &rest[start + len..];
            }
            None => {
                out.push_str(&rest[start..start + 1]);
                rest = &rest[start + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn windows() -> PathStyle {
        PathStyle { windows: true, distro: "Ubuntu".into(), home: Some(PathBuf::from("C:\\Users\\me")), wsl_home: Some("/home/me".into()) }
    }

    #[test]
    fn completes_paths_as_typed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("collections")).unwrap();
        std::fs::write(dir.path().join("collection.json"), "{}").unwrap();
        std::fs::write(dir.path().join(".hidden"), "").unwrap();
        let style = PathStyle::native("Ubuntu", None);
        let root = format!("{}/", dir.path().display().to_string().replace('\\', "/"));

        let found = complete(&format!("{root}col"), &style);
        assert_eq!(found, vec![format!("{root}collections/"), format!("{root}collection.json")], "folders first, with a separator");
        assert!(complete(&root, &style).iter().all(|p| !p.ends_with(".hidden")));
        assert_eq!(complete(&format!("{root}.h"), &style), vec![format!("{root}.hidden")]);
        assert!(complete("~", &style).contains(&"~/".to_string()));
        assert!(complete(&format!("{root}nope/"), &style).is_empty());
    }

    #[test]
    fn linux_paths_on_windows() {
        let s = windows();
        assert_eq!(resolve("/mnt/c/Users/me/a.pdf", &s), PathBuf::from("C:\\Users\\me\\a.pdf"));
        assert_eq!(resolve("/home/me/api", &s), PathBuf::from("\\\\wsl.localhost\\Ubuntu\\home\\me\\api"));
        assert_eq!(resolve("wsl:~/work", &s), PathBuf::from("\\\\wsl.localhost\\Ubuntu\\home\\me\\work"));
        assert_eq!(resolve("~/Downloads", &s), PathBuf::from("C:\\Users\\me").join("Downloads"));
        assert_eq!(resolve("\"D:\\data\\x.json\"", &s), PathBuf::from("D:\\data\\x.json"));
        assert_eq!(resolve("\\\\wsl$\\Ubuntu\\x", &s), PathBuf::from("\\\\wsl$\\Ubuntu\\x"));
        assert_eq!(infer_wsl_home(Path::new("\\\\wsl.localhost\\Ubuntu\\home\\me\\work\\api"), "Ubuntu").as_deref(), Some("/home/me"));
        assert_eq!(display_short(Path::new("\\\\wsl.localhost\\Ubuntu\\home\\me\\work\\api"), &s), "wsl:~/work/api");
        assert_eq!(display_short(Path::new("\\\\wsl.localhost\\Ubuntu\\opt\\api"), &s), "wsl:/opt/api");
    }

    #[test]
    fn linux_paths_inside_wsl_are_unchanged() {
        let s = PathStyle { windows: false, ..windows() };
        assert_eq!(resolve("/home/me/api", &s), PathBuf::from("/home/me/api"));
    }

    #[test]
    fn environment_variables() {
        let lookup = |name: &str| (name == "APPDATA").then(|| "C:\\AppData".to_string());
        assert_eq!(expand_with("%APPDATA%\\Vector", lookup), "C:\\AppData\\Vector");
        assert_eq!(expand_with("${APPDATA}/x and $APPDATA", lookup), "C:\\AppData/x and C:\\AppData");
        assert_eq!(expand_with("100% $5 %NOPE%", lookup), "100% $5 %NOPE%");
    }
}
