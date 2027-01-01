//! A revocable permission for one run to start foreground agent sessions.
use super::{run, Backend, Conversation, Session};
use std::time::Duration;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct Delegate {
    backend: Backend,
    store: crate::storage::Store,
    revoked: CancellationToken,
}

impl std::fmt::Debug for Delegate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Delegate").finish_non_exhaustive()
    }
}

impl Session {
    pub(in crate::plugin) fn delegate(
        &self,
        backend: Backend,
        store: crate::storage::Store,
    ) -> Delegate {
        Delegate {
            backend,
            store,
            revoked: self.delegates.lock().unwrap().clone(),
        }
    }

    pub(in crate::plugin) fn cancel_delegates(&self) {
        std::mem::take(&mut *self.delegates.lock().unwrap()).cancel();
    }
}

impl Delegate {
    pub(crate) fn kind(&self) -> super::Kind {
        self.backend.kind()
    }
    pub(crate) async fn execute(&self, prompt: &str, conversation: &str) -> Result<String, String> {
        let output = parking_lot::Mutex::new(String::new());
        let collect = |event: serde_json::Value| {
            if let Some(chunk) = event["text"].as_str() {
                let mut text = output.lock();
                if text.len() + chunk.len() > 256 * 1024 {
                    return false;
                }
                text.push_str(chunk);
            }
            true
        };
        // Dropping run kills this task's CLI without interrupting the desktop chat.
        let trace = super::Trace::new(&self.store, "delegate", conversation, None);
        let task = Conversation::Task(prompt, Some(Box::new(trace)));
        let result = tokio::select! {
            biased;
            _ = self.revoked.cancelled() => return Err("Agent delegation was turned off or signed out.".into()),
            result = timeout(Duration::from_secs(600), run(self.backend.clone(),task, &collect)) => result.unwrap_or(Err("timeout")),
        };
        match result {
            Err("auth") => {
                Err("Connect and sign in to the agent in CR BYOK before delegating.".into())
            }
            Err(code) => Err(format!("Agent did not complete this task ({code}).")),
            Ok(()) => {
                let text = output.into_inner();
                if text.trim().is_empty() {
                    return Err("Agent returned no text.".into());
                }
                Ok(text)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn disconnecting_delegation_revokes_prepared_runs() {
        let session = Session::default();
        let tmp = tempfile::tempdir().unwrap();
        let store = crate::storage::Store::connect(&format!(
            "sqlite://{}",
            tmp.path().join("db").display()
        ))
        .await
        .unwrap();
        let old = session.delegate(Backend::Antigravity(None), store.clone());
        session.cancel_delegates();
        assert!(old
            .execute("a", "chat")
            .await
            .unwrap_err()
            .contains("turned off"));
        let new = session.delegate(Backend::Antigravity(None), store);
        assert!(!new.revoked.is_cancelled());
        session.stop();
        assert!(new.revoked.is_cancelled());
    }
}
