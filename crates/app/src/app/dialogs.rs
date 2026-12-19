//! Windows' own file and folder dialogs, for the actions that need a path.
//! The `:` commands still take a typed path; these are the mouse way in.

use super::*;
use gpui::PathPromptOptions;

/// What a dialog is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Browse {
    /// A folder to open as a workspace (a new one if it isn't one yet).
    Workspace,
    /// Postman collection or environment files to import.
    Import,
    /// The folder to export the Postman files into.
    Export,
    /// Where to save the response body.
    SaveResponse,
}

impl Browse {
    pub(super) fn parse(word: &str) -> Option<Self> {
        Some(match word {
            "open" | "folder" | "workspace" => Self::Workspace,
            "import" => Self::Import,
            "export" => Self::Export,
            "saveas" | "save" => Self::SaveResponse,
            _ => return None,
        })
    }
}

impl Qurir {
    /// Show the dialog; its answer arrives later, on the UI thread.
    pub(super) fn browse(&mut self, what: Browse, cx: &mut Context<Self>) {
        if what == Browse::SaveResponse {
            if self.last.is_none() {
                self.error("no response to save");
                return;
            }
            let dir = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_default();
            let name = self.suggested_file_name();
            let answer = cx.prompt_for_new_path(&dir, Some(&name));
            cx.spawn(async move |this, cx| {
                let path = answer.await.ok().and_then(Result::ok).flatten();
                let _ = this.update(cx, |this, cx| {
                    if let Some(path) = path {
                        let result = this.save_response(&path.to_string_lossy());
                        this.report(result.map(Some));
                        cx.notify();
                    }
                });
            })
            .detach();
            return;
        }

        let (files, prompt) = match what {
            Browse::Workspace => (false, "Open as workspace"),
            Browse::Import => (true, "Import"),
            _ => (false, "Export here"),
        };
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files,
            directories: !files,
            multiple: what == Browse::Import,
            prompt: Some(prompt.into()),
        });
        cx.spawn(async move |this, cx| {
            let paths = answer.await.ok().and_then(Result::ok).flatten().unwrap_or_default();
            if paths.is_empty() {
                return; // cancelled
            }
            let _ = this.update(cx, |this, cx| {
                let result = this.use_browsed(what, &paths);
                this.report(result.map(Some));
                cx.notify();
            });
        })
        .detach();
    }

    /// Act on what the dialog returned.
    pub(super) fn use_browsed(&mut self, what: Browse, paths: &[PathBuf]) -> Result<String> {
        let first = paths.first().ok_or_else(|| anyhow!("nothing chosen"))?;
        match what {
            Browse::Workspace => {
                let is_workspace = first.join("opencollection.yml").is_file() || first.join("requests").is_dir();
                if !is_workspace {
                    let name = first.file_name().map_or("workspace".into(), |n| n.to_string_lossy().into_owned());
                    Workspace::create(first, &name)?;
                }
                self.open_workspace(first)?;
                Ok(if is_workspace {
                    format!("Opened {}", self.workspace.name())
                } else {
                    format!("Started a new workspace in {}", first.display())
                })
            }
            Browse::Import => {
                // Collections first, so environments land next to their requests.
                let mut paths = paths.to_vec();
                paths.sort_by_key(|p| p.to_string_lossy().to_lowercase().contains("environment"));
                let mut messages = Vec::new();
                for path in &paths {
                    messages.push(self.import(&path.to_string_lossy())?);
                }
                Ok(messages.join(" · "))
            }
            Browse::Export => self.export_postman(Some(&first.to_string_lossy())),
            Browse::SaveResponse => self.save_response(&first.to_string_lossy()),
        }
    }

    /// `orders-7.json`, from the request's name and the response's type.
    fn suggested_file_name(&self) -> String {
        let base = self.current.as_deref().and_then(|id| id.rsplit('/').next()).unwrap_or("response");
        let content_type = self
            .last
            .as_ref()
            .and_then(|l| l.response.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type")))
            .map(|(_, v)| v.to_ascii_lowercase())
            .unwrap_or_default();
        let ext = [("json", "json"), ("html", "html"), ("xml", "xml"), ("pdf", "pdf"), ("png", "png"), ("jpeg", "jpg"), ("zip", "zip")]
            .iter()
            .find(|(needle, _)| content_type.contains(needle))
            .map_or("txt", |(_, ext)| ext);
        format!("{base}.{ext}")
    }
}
