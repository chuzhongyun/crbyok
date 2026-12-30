//! A chat-only question owns its own Cursor card. The original GenerateImage
//! remains the only tool call in model history and the only one that can write.
use super::*;
use crate::cursor::events::server_interaction;
use pb::{ask_question_args as ask, interaction_update::Message as Update};

impl ImageContext {
    fn offered(&self, ask_for_model: bool) -> Result<&[Candidate]> {
        if self.settings.mode == Mode::Fixed && !ask_for_model {
            let model = self
                .candidates
                .iter()
                .find(|m| Some(&m.id) == self.settings.model_hash.as_ref())
                .ok_or_else(|| Error::Protocol("Image model unavailable.".into()))?;
            return Ok(std::slice::from_ref(model));
        }
        Ok(&self.candidates)
    }
}

pub(super) struct Confirmation {
    id: String,
    args: pb::AskQuestionArgs,
}

impl Confirmation {
    pub(super) fn new(images: &ImageContext, args: &Args) -> Result<Self> {
        let mut options = images
            .offered(args.ask_for_model)?
            .iter()
            .enumerate()
            .map(|(i, m)| ask::Option {
                id: i.to_string(),
                label: format!("确认生成 / Generate · {}", m.label),
            })
            .collect::<Vec<_>>();
        options.push(ask::Option {
            id: "cancel".into(),
            label: "取消本次生成 / Cancel".into(),
        });
        let prompt = format!(
            concat!(
                "选择模型即确认生成一张图片，可能产生费用。 / ",
                "Select a model to generate one image. Charges may apply.\n\n",
                "{} · PNG\n{}"
            ),
            args.size()?,
            args.description
        );
        Ok(Self {
            id: format!("image-confirm-{}", uuid::Uuid::new_v4().simple()),
            args: pb::AskQuestionArgs {
                title: "确认生图 / Confirm image generation".into(),
                questions: vec![ask::Question {
                    id: "image_model".into(),
                    prompt,
                    options,
                    allow_multiple: false,
                }],
                ..Default::default()
            },
        })
    }

    fn card(&self, started: u64, result: Option<pb::AskQuestionResult>) -> pb::ToolCall {
        pb::ToolCall {
            tool_call_id: Some(self.id.clone()),
            started_at_ms: Some(started),
            completed_at_ms: result.as_ref().map(|_| now_ms()),
            tool: Some(pb::tool_call::Tool::AskQuestionToolCall(
                pb::AskQuestionToolCall {
                    args: Some(self.args.clone()),
                    result,
                },
            )),
            ..Default::default()
        }
    }

    pub(super) fn messages(&self, job: &Job, id: u32) -> Vec<pb::AgentServerMessage> {
        let start = server_interaction(Update::ToolCallStarted(pb::ToolCallStartedUpdate {
            call_id: self.id.clone(),
            model_call_id: job.call.model_call_id.clone(),
            tool_call: Some(self.card(job.started, None)),
        }));
        let query = pb::AskQuestionInteractionQuery {
            args: Some(self.args.clone()),
            tool_call_id: self.id.clone(),
        };
        vec![
            start,
            pb::AgentServerMessage {
                message: Some(pb::agent_server_message::Message::InteractionQuery(
                    pb::InteractionQuery {
                        id,
                        query: Some(pb::interaction_query::Query::AskQuestionInteractionQuery(
                            query,
                        )),
                    },
                )),
                ..Default::default()
            },
        ]
    }
}

impl Job {
    pub(super) async fn confirm(
        &self,
        question: Confirmation,
        id: u32,
        rx: oneshot::Receiver<pb::InteractionResponse>,
    ) -> Result<&Candidate> {
        use pb::ask_question_result::Result as Answer;
        let reply = timeout(Duration::from_secs(300), rx).await;
        self.runtime.discard_interaction(id).await;
        let result = match reply {
            Ok(Ok(pb::InteractionResponse {
                result:
                    Some(pb::interaction_response::Result::AskQuestionInteractionResponse(answer)),
                ..
            })) => answer.result.and_then(|value| value.result),
            _ => None,
        }
        .unwrap_or_else(|| {
            Answer::Error(pb::AskQuestionError {
                error_message: "Image confirmation missing or timed out. No request sent.".into(),
            })
        });
        let selected = match &result {
            Answer::Success(success) => {
                choice(success, self.images.offered(self.args.ask_for_model)?)
            }
            _ => None,
        };
        let error = match &result {
            Answer::Error(_) => "Image confirmation unavailable or timed out. No request sent.",
            _ => "Image selection cancelled or invalid. No request sent.",
        };
        (self.emit)(&server_interaction(Update::ToolCallCompleted(
            pb::ToolCallCompletedUpdate {
                call_id: question.id.clone(),
                model_call_id: self.call.model_call_id.clone(),
                tool_call: Some(question.card(
                    self.started,
                    Some(pb::AskQuestionResult {
                        result: Some(result),
                    }),
                )),
            },
        )))?;
        selected.ok_or_else(|| Error::Protocol(error.into()))
    }
}

fn choice<'a>(
    success: &pb::AskQuestionSuccess,
    candidates: &'a [Candidate],
) -> Option<&'a Candidate> {
    let [answer] = success.answers.as_slice() else {
        return None;
    };
    let [option] = answer.selected_option_ids.as_slice() else {
        return None;
    };
    if answer.question_id != "image_model" || !answer.freeform_text.is_empty() {
        return None;
    }
    candidates
        .iter()
        .enumerate()
        .find(|(i, _)| &i.to_string() == option)
        .map(|(_, m)| m)
}
