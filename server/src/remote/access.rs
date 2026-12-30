//! An immutable per-connection grant. Revocation cancels the connection.
pub use control_api::WebGrant;
use remote_protocol::LinkStateSnapshot;

#[derive(Clone, Debug)]
pub enum Access {
    Native,
    Web(WebGrant),
}

pub(super) fn in_root(root: &str, path: &str) -> bool {
    let Ok(relative) = std::path::Path::new(path).strip_prefix(root) else {
        return false;
    };
    relative
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
}

impl Access {
    pub fn permits(&self, method: &str) -> bool {
        let Self::Web(grant) = self else { return true };
        match method {
            "state" | "away" | "open" | "earlier" | "close" | "history" | "watchOutput"
            | "unwatchOutput" | "files" | "read" | "image" | "diff" | "searchFiles" | "skills" => {
                true
            }
            "send" | "sendWithImages" | "receipt" | "stop" | "cancelQueued" | "stopTask"
            | "organize" => grant.messages,
            "answer" => grant.approvals,
            "keep" | "undo" => grant.review,
            _ => false,
        }
    }
    pub fn covers(&self, roots: &[String]) -> bool {
        match self {
            Self::Native => true,
            Self::Web(g) => {
                !roots.is_empty() && roots.iter().all(|r| !r.is_empty() && g.roots.contains(r))
            }
        }
    }
    pub fn filter(&self, snap: &mut LinkStateSnapshot) {
        if let Self::Web(g) = self {
            snap.clients.retain(|c| c.id == "cursor");
            snap.models
                .retain(|m| m.clients.is_empty() || m.clients.iter().any(|id| id == "cursor"));
            snap.workspaces.retain(|w| {
                !w.path.is_empty()
                    && g.roots.contains(&w.path)
                    && (w.clients.is_empty() || w.clients.iter().any(|id| id == "cursor"))
            });
            snap.sessions.retain(|s| {
                s.client == "cursor"
                    && self.covers(&s.workspace_paths)
                    && s.workspace_path
                        .as_ref()
                        .is_none_or(|p| s.workspace_paths.contains(p))
                    && s.workspace_paths
                        .iter()
                        .all(|p| snap.workspaces.iter().any(|w| &w.path == p))
            });
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn skill_folder_must_be_inside_an_open_root() {
        assert!(super::in_root("/project", "/project/.cursor/skills"));
        assert!(!super::in_root("/project", "/project-2/skills"));
        assert!(!super::in_root("/project", "/project/../secret"));
    }
}
