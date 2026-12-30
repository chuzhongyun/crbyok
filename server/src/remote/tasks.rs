//! Cursor work IDs belong to one session. A phone can follow one shell at a time.
use crate::{
    cursor::{protocol::proto::agent::v1 as pb, remote_host::RemoteHostRpc},
    Error, Result,
};
use futures_util::StreamExt;
use remote_protocol::{LinkTask, RpcMessage};
use serde_json::{json, Value};
use tokio::sync::mpsc::Sender;
use tokio_util::sync::CancellationToken;

pub fn summarize(
    work: Vec<pb::AgentHostBackgroundWork>,
    previous: &[LinkTask],
    now: i64,
) -> Vec<LinkTask> {
    work.into_iter()
        .filter(|v| !v.id.is_empty())
        .map(|w| {
            let shell = w.kind == pb::AgentHostBackgroundWorkKind::Shell as i32;
            let label = ["command", "title", "description", "name"]
                .iter()
                .find_map(|k| w.metadata.get(*k).filter(|v| !v.trim().is_empty()))
                .unwrap_or(&w.id)
                .chars()
                .take(300)
                .collect();
            let since_ms = previous
                .iter()
                .find(|t| t.id == w.id && t.shell == shell)
                .map_or(now, |t| t.since_ms);
            LinkTask {
                id: w.id,
                shell,
                queued: w.state == pb::AgentHostBackgroundWorkState::Queued as i32,
                can_stop: w.has_abort,
                label,
                since_ms,
            }
        })
        .collect()
}

pub fn target<'a>(tasks: &'a [LinkTask], params: &Value, abort: bool) -> Result<&'a LinkTask> {
    tasks
        .iter()
        .find(|t| {
            Some(t.id.as_str()) == params["task"].as_str()
                && Some(t.since_ms) == params["since"].as_i64()
                && if abort {
                    t.can_stop
                } else {
                    t.shell && !t.queued
                }
        })
        .ok_or_else(|| Error::Config("task is no longer available".into()))
}

pub async fn abort(rpc: &RemoteHostRpc, sid: &str, id: &str) -> Result<()> {
    let result: pb::AbortAgentHostBackgroundWorkResponse = rpc
        .unary(
            "AbortBackgroundWork",
            &pb::AbortAgentHostBackgroundWorkRequest {
                session_id: sid.into(),
                work_id: id.into(),
            },
        )
        .await?;
    if !result.aborted {
        return Err(Error::Config("Cursor did not stop this task".into()));
    }
    Ok(())
}

const TAIL: usize = 8192;
#[derive(Default)]
struct Output {
    bytes: Vec<u8>,
    offset: Option<u64>,
    command: String,
    exit: Option<i32>,
    reason: Option<String>,
    gap: bool,
    finished: bool,
}
impl Output {
    fn lifecycle(&mut self, state: i32) {
        use pb::AgentHostShellLifecycleState::{Aborted, Exited};
        self.finished = matches!(
            pb::AgentHostShellLifecycleState::try_from(state),
            Ok(Exited | Aborted)
        );
    }
    fn push(&mut self, id: &str, event: pb::WatchAgentHostSessionShellOutputEvent) -> bool {
        use pb::{
            agent_host_shell_output_chunk::Stream,
            watch_agent_host_session_shell_output_event::Event,
        };
        match event.event {
            Some(Event::Snapshot(s)) if s.shell_id == id => {
                self.lifecycle(s.state);
                self.bytes = s.buffered_output;
                self.offset = Some(s.next_output_offset);
                self.command = s.command.chars().take(500).collect();
                self.gap = false;
            }
            Some(Event::Output(o)) if o.shell_id == id => {
                let data = match o.stream {
                    Some(Stream::Stdout(b) | Stream::Stderr(b)) => b,
                    None => return false,
                };
                let next = self.offset.unwrap_or(o.output_offset);
                if o.output_offset > next {
                    self.bytes.clear();
                    self.gap = true;
                }
                let overlap = next.saturating_sub(o.output_offset) as usize;
                if overlap >= data.len() {
                    return false;
                }
                self.bytes.extend_from_slice(&data[overlap..]);
                self.offset = Some(o.output_offset.saturating_add(data.len() as u64));
            }
            Some(Event::Lifecycle(l)) if l.shell_id == id => {
                self.lifecycle(l.state);
                self.exit = l.exit_code;
                self.reason = l.abort_reason;
            }
            _ => return false,
        }
        if self.bytes.len() > TAIL {
            self.bytes.drain(..self.bytes.len() - TAIL);
        }
        true
    }
}

pub fn watch(
    rpc: &RemoteHostRpc,
    tx: Sender<RpcMessage>,
    stop: CancellationToken,
    mut payload: Value,
) -> Result<()> {
    let task = payload["task"].as_str().unwrap_or_default().to_owned();
    let mut events = rpc.server_stream::<_, pb::WatchAgentHostSessionShellOutputEvent>(
        "WatchAgentHostSessionShellOutput",
        &pb::WatchAgentHostSessionShellOutputRequest {
            session_id: payload["session"].as_str().unwrap_or_default().into(),
            shell_id: task.clone(),
            include_snapshot: Some(true),
            from_output_offset: None,
        },
    )?;
    tokio::spawn(async move {
        let mut out = Output::default();
        let mut dirty = false;
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(200));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let closed = tokio::select! {
                biased;
                _=stop.cancelled()=>break,
                _=tick.tick(),if dirty=>false,
                next=events.next()=> match next{
                    Some(Ok(ev))=>{
                        dirty|=out.push(&task,ev);
                        if !out.finished {continue;}
                        true
                    }
                    end=>{payload["failed"]=json!(end.is_some());true}
                }
            };
            payload["tail"] = json!(String::from_utf8_lossy(&out.bytes));
            payload["command"] = json!(out.command);
            payload["gap"] = json!(out.gap);
            payload["exit"] = json!(out.exit);
            payload["reason"] = json!(out.reason);
            payload["updated"] = json!(crate::storage::now_ms());
            payload["closed"] = json!(closed);
            payload["finished"] = json!(out.finished);
            if tx
                .try_send(RpcMessage::Event {
                    ev: "output".into(),
                    d: payload.clone(),
                })
                .is_err()
                || closed
            {
                break;
            }
            dirty = false;
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pb::{
        agent_host_shell_output_chunk::Stream, watch_agent_host_session_shell_output_event::Event,
    };
    #[test]
    fn terminal_shell_event_finishes_before_transport_close() {
        use pb::AgentHostShellLifecycleState::{Aborted, Exited, Running};
        let mut out = Output::default();
        for state in [Running, Exited, Aborted] {
            let event = Event::Snapshot(pb::AgentHostShellOutputSnapshot {
                shell_id: "s".into(),
                state: state as i32,
                ..Default::default()
            });
            assert!(out.push(
                "s",
                pb::WatchAgentHostSessionShellOutputEvent { event: Some(event) }
            ));
            assert_eq!(out.finished, state != Running);
        }
        let event = Event::Lifecycle(pb::AgentHostShellLifecycle {
            shell_id: "s".into(),
            state: Exited as i32,
            exit_code: Some(2),
            ..Default::default()
        });
        assert!(out.push(
            "s",
            pb::WatchAgentHostSessionShellOutputEvent { event: Some(event) }
        ));
        assert!(out.finished);
        assert_eq!(out.exit, Some(2));
    }
    #[test]
    fn only_the_current_abortable_task_can_be_stopped() {
        let task = pb::AgentHostBackgroundWork {
            id: "a".into(),
            kind: 1,
            state: 1,
            has_abort: true,
            ..Default::default()
        };
        let prev = summarize(vec![task.clone()], &[], 10);
        let live = summarize(vec![task], &prev, 20);
        let p = json!({"task":"a","since":10});
        assert!(target(&live, &p, true).is_ok());
        assert!(target(&live, &json!({"task":"a","since":9}), true).is_err());
        assert!(target(&[], &p, true).is_err());
        let mut done = live;
        done[0].can_stop = false;
        assert!(target(&done, &p, true).is_err());
    }

    #[test]
    fn shell_tail_filters_id_bounds_memory_and_detects_missing_bytes() {
        let mut out = Output::default();
        let chunk = |id: &str, offset, data: Vec<u8>| pb::WatchAgentHostSessionShellOutputEvent {
            event: Some(Event::Output(pb::AgentHostShellOutputChunk {
                shell_id: id.into(),
                output_offset: offset,
                stream: Some(Stream::Stderr(data)),
                ..Default::default()
            })),
        };
        assert!(!out.push("a", chunk("b", 0, vec![0])));
        out.push("a", chunk("a", 0, vec![0; 10000]));
        assert_eq!(out.bytes.len(), TAIL);
        out.push("a", chunk("a", 9999, b"abc".to_vec()));
        assert!(out.bytes.ends_with(b"bc"));
        out.push("a", chunk("a", 10005, b"error".to_vec()));
        assert!(out.gap);
        assert_eq!(out.bytes, b"error");
    }
}
