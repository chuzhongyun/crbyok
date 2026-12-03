//! Projects tool results into Cursor tool-completion events.
//!
//! A tool result is persisted once, then either committed to the Run or ignored
//! when the Run stopped accepting results. Read images become blobs before the
//! completion is acknowledged so the emitted Cursor event never references a
//! payload that is not yet durable.

use std::collections::{HashMap, HashSet};

use crate::{cursor::tools::tool_call_result::ToolCompletion, run::CommandResult, Error, Result};

use super::ConversationOutput;

impl ConversationOutput {
    pub(super) async fn forward_completion(
        &self,
        mut completion: ToolCompletion,
        completions: &mut HashMap<String, ToolCompletion>,
        interrupted_tool_calls: &HashSet<String>,
    ) -> Result<Option<ToolCompletion>> {
        if interrupted_tool_calls.contains(&completion.result().call_id) {
            return Ok(None);
        }
        if let Some(image) = completion.take_read_image() {
            let blob_id = self.store.put_image_blob(&image.data).await?;
            completion.persist_read_image(&blob_id, &image)?;
        }
        let result = completion.result();
        if result.call_id.is_empty() {
            return Err(Error::Protocol("tool result call_id is empty".into()));
        }
        if completions.contains_key(&result.call_id) {
            return Err(Error::Protocol(format!(
                "duplicate tool result call_id: {}",
                result.call_id
            )));
        }
        if !accept_tool_completion(
            self.run.tool_result(result.clone()).await,
            &self.context.request_id,
            self.run.run_id().as_str(),
            &result.call_id,
        )? {
            return Ok(None);
        }
        completions.insert(result.call_id.clone(), completion.clone());
        let Some(dispatched) = self.tools.continue_after(&result.call_id).await? else {
            return Ok(None);
        };
        for message in dispatched.messages {
            self.handle.emit(&message)?;
        }
        Ok(dispatched.completion)
    }
}
fn accept_tool_completion(
    delivery: CommandResult,
    request_id: &str,
    run_id: &str,
    call_id: &str,
) -> Result<bool> {
    match delivery {
        CommandResult::Applied | CommandResult::Duplicate => Ok(true),
        CommandResult::RunClosing | CommandResult::RunEnded => {
            tracing::warn!(
                request_id,
                run_id,
                call_id,
                ?delivery,
                "ignoring ToolCompletion delivered after Run stopped accepting results"
            );
            Ok(false)
        }
        CommandResult::StaleTarget => Err(Error::RunNotFound(request_id.into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_and_ended_runs_ignore_known_tool_completions() {
        for delivery in [CommandResult::RunClosing, CommandResult::RunEnded] {
            assert!(!accept_tool_completion(delivery, "request", "run", "call").unwrap());
        }
    }

    #[test]
    fn stale_target_remains_an_error() {
        assert!(matches!(
            accept_tool_completion(CommandResult::StaleTarget, "request", "run", "call"),
            Err(Error::RunNotFound(request_id)) if request_id == "request"
        ));
    }
}
