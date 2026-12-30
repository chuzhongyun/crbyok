//! One logical call has a single immutable request and a bounded retry window before the first visible output.
mod affinity;
mod catalog;
mod classifier;
mod health;
mod plan;
mod privacy;
pub(crate) use privacy::screen;
mod strategy;
use super::{ModelEvent, ProviderRouter, ProviderStream};
use crate::{
    model::{ModelInvocation, ProjectedContent},
    storage::{now_ms, Store},
    Error, Result,
};
use affinity::{Affinity, Binding};
use async_stream::try_stream;
pub(crate) use catalog::{cursor_groups, destination, group_window, Capabilities, Catalog};
use control_api::{RouteEntry, RoutePreviewInput, RouteStep, RouteTrace};
use futures_util::StreamExt;
pub(crate) use health::{portable, Health};
pub(crate) use strategy::Positions;
use tokio_util::sync::CancellationToken;

pub(crate) const PREFIX: &str = "route:";

#[derive(Clone)]
pub(crate) struct Grant {
    pub resource_id: Option<String>,
    pub request_id: String,
    pub group_id: String,
    pub destination: String,
    pub entry: RouteEntry,
    pub locked: bool,
    pub require_mask: bool,
    pub always_mask: bool,
    pub review_sensitive: bool,
    pub private_route: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
impl Grant {
    pub async fn check(
        &self,
        store: &Store,
        plugins: &crate::plugin::PluginRegistry,
        id: &str,
    ) -> Result<()> {
        let mut group = store.routing_group(&self.group_id).await?;
        group.members.retain(|m| {
            m.model_id == id
                && (m.options.accounts.is_empty()
                    || self
                        .resource_id
                        .as_ref()
                        .is_some_and(|v| m.options.accounts.contains(v)))
        });
        if !Catalog::load(store, Some(plugins), std::slice::from_ref(&group))
            .await?
            .eligible(&group, &self.entry)
            .iter()
            .any(|m| m.id == id && m.destination == self.destination)
        {
            return Err(Error::Config("Routing destination revoked".into()));
        }
        Ok(())
    }
}

fn contains_images(history: &[crate::model::ProjectedMessage]) -> bool {
    history.iter().any(|message| {
        let parts = match &message.content {
            ProjectedContent::Parts(parts) => parts,
            ProjectedContent::ToolResult(t) => &t.provider_parts,
            _ => return false,
        };
        parts
            .iter()
            .any(|part| matches!(part, crate::model::ContentPart::Image { .. }))
    })
}

struct Journal {
    trace: RouteTrace,
    store: Store,
}
impl Journal {
    async fn save(&mut self, status: &str) -> Result<()> {
        self.trace.status = status.into();
        self.trace.duration_ms = now_ms() - self.trace.started_at_ms;
        self.store.record_route(&self.trace).await
    }
}
impl Drop for Journal {
    fn drop(&mut self) {
        if self.trace.status == "running" {
            let mut t = self.trace.clone();
            t.status = "cancelled".into();
            t.duration_ms = now_ms() - t.started_at_ms;
            let store = self.store.clone();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    let _ = store.record_route(&t).await;
                });
            }
        }
    }
}

async fn bindings(
    aff: &Affinity<'_>,
    inv: &ModelInvocation,
) -> Result<(Option<Binding>, Option<Binding>)> {
    let cursor = *aff.entry == RouteEntry::Cursor;
    let mut hard = if cursor {
        aff.get("turn", &inv.run_id).await?
    } else {
        None
    };
    let soft = if cursor {
        aff.get("preference", &inv.conversation_id).await?
    } else {
        None
    };
    // Only a live continuation pins the next call. An older assistant message can
    // predate the group, or belong to a member that did not win this turn.
    for m in inv.request.history.iter().rev() {
        let ProjectedContent::ToolResult(t) = &m.content else {
            break;
        };
        let k = tool_key(inv, &t.call_id, cursor);
        let b = aff
            .get("tool", &k)
            .await?
            .ok_or_else(|| Error::Provider("Unbound tool result; use the original model".into()))?;
        if hard.as_ref().is_some_and(|h| *h != b) {
            return Err(Error::Provider("Conflicting tool bindings".into()));
        }
        hard = Some(b);
    }
    Ok((hard, soft))
}
fn tool_key(inv: &ModelInvocation, id: &str, cursor: bool) -> String {
    if cursor {
        format!("{}\0{id}", inv.conversation_id)
    } else {
        id.to_owned()
    }
}

pub(super) fn stream(
    router: ProviderRouter,
    inv: ModelInvocation,
    cancel: CancellationToken,
    entry: RouteEntry,
    streaming: bool,
) -> ProviderStream {
    Box::pin(try_stream! {
        let deadline = tokio::time::Instant::now() + router.request_timeout;
        let store = &router.store;
        let mut group = store.routing_group(&inv.request.model.model_id).await?;
        if !group.enabled || !group.entries.contains(&entry) {
            Err(Error::Config("Group unavailable for this client".into()))?;
        }
        let test = inv.call_id.starts_with("group-test:");
        if test {
            if let Some((revision,idx))=inv.call_id.split(':').nth(2).zip(inv.call_id.split(':').nth(3)) {
                let m=idx.parse::<usize>().ok().and_then(|i|group.members.get(i)).filter(|m|m.enabled && revision==group.revision).ok_or_else(||Error::Config("Test member unavailable".into()))?;
                group.manual_target=Some(m.model_id.clone());
                group.strategy=control_api::RouteStrategy::Manual;
            }
        }
        let trace = RouteTrace {
            features:None,
            request_id: if test {
                inv.call_id.clone()
            } else {
                uuid::Uuid::new_v4().to_string()
            },
            group_id: group.id.clone(),
            group_name: group.name.clone(),
            slug: group.slug.clone(),
            revision: group.revision.clone(),
            entry: entry.clone(),
            test,
            started_at_ms: now_ms(),
            duration_ms: 0,
            status: "running".into(),
            steps: vec![],
        };
        let mut j = Journal {
            trace,
            store: store.clone(),
        };
        let aff = Affinity {
            store,
            group: &group.id,
            entry: &entry,
        };
        let (mut hard, soft) = if test {
            (None, None)
        } else {
            match bindings(&aff, &inv).await {
                Ok(v) => v,
                Err(e) => {
                    j.save("unbound").await?;
                    Err(e)?;
                    unreachable!()
                }
            }
        };
        let req = &inv.request;
        let mut preview = RoutePreviewInput {
            test_member:None,
            images: contains_images(&req.history),
            group: group.clone(),
            entry: entry.clone(),
            input_tokens: run_core::estimate_context_tokens(&req.prompt, &req.history),
            output_tokens:req.model.max_output_tokens.unwrap_or(0),
            tools: !req.prompt.tools.is_empty(),
            effort: req.model.reasoning.effort.clone().unwrap_or_default(),
        };
        let health=if test{ Health::default() }else{router.clients.health.clone()};
        let positions=if test{Positions::default()}else{router.clients.positions.clone()};
        let wait_until=deadline.min(tokio::time::Instant::now()+std::time::Duration::from_millis(group.policy.wait_ms));
        let _slot=loop{
            if let Some(lease)=positions.acquire(&group.id,group.policy.concurrency){break lease;}
            if tokio::time::Instant::now()>=wait_until{j.save("busy").await?;Err(Error::Provider("Routing group is busy".into()))?;}
            tokio::select!{
                _=cancel.cancelled()=>Err(Error::Cancelled),
                _=tokio::time::sleep(std::time::Duration::from_millis(75))=>Ok(()),
            }?;
        };
        if !test && !group.policy.classifier.is_empty() && !preview.effort.is_empty() && preview.effort!="none" {
            preview.effort=classifier::rate(&router,&preview,&inv,&aff,&cancel,deadline,&j.trace.request_id).await?;
        }
        j.trace.features=Some(control_api::RouteFeatures{
            input_tokens:preview.input_tokens,output_tokens:preview.output_tokens,images:preview.images,tools:preview.tools,effort:preview.effort.clone(),
        });
        use control_api::RouteAffinity;
        let reuse=match group.policy.affinity{
            RouteAffinity::Auto=>soft.is_some() && aff.fresh(&inv.conversation_id).await?,
            RouteAffinity::Session|RouteAffinity::Strict=>true,
            RouteAffinity::Off|RouteAffinity::Turn=>false,
        };
        let requested_rule=strategy::matching(&preview);
        let can_keep=reuse && hard.is_none() && requested_rule.is_none() && group.strategy!=control_api::RouteStrategy::Manual;
        if can_keep && group.policy.affinity==RouteAffinity::Strict {hard=soft.clone();}
        let mut attempts = 0usize;
        let mut last = None;
        let mut retry = None::<u64>;
        let mut require_mask = group.policy.always_mask || group.policy.review_sensitive;
        let mut pause=std::time::Duration::from_millis(500);
        let mut first_round=true;
        let mut retry_last=false;
        let mut stalled_target=None::<Binding>;
        'rounds: loop{
        let mut catalog=Catalog::load(store,Some(&router.plugins),std::slice::from_ref(&group)).await?;
        let mut rows=catalog.plan(&preview,&health,false,hard.is_some());
        let preferred=soft.clone().filter(|(id,dest,_)|can_keep && hard.is_none() && rows.iter().any(|r|r.model_id==*id&&r.destination==*dest&&r.reason=="ready"));
        if hard.is_none(){
        positions.order(
            &preview, &mut rows, &catalog, first_round && !test && preferred.is_none(),
        );
        }
        if let Some((id, dest, _)) = &preferred {
            rows.sort_by_key(|r| r.model_id != *id || r.destination != *dest);
        }
        if hard.is_none() {
            health.apply_queue(&group,&mut rows);
        }
        let limit=attempts+if retry_last{1}else{3};
        let mut temporary=false;
        let mut slow_last=false;
        let mut excluded = std::collections::HashSet::new();
        let before=j.trace.steps.len();
        'members: for (index, row) in rows.iter().enumerate() {
            let reserve = usize::from(rows[index + 1..].iter().any(|r| r.reason == "ready"));
            let mut account_attempt = 0;
            'accounts: loop {
                if cancel.is_cancelled() {
                    j.save("cancelled").await?;
                    Err(Error::Cancelled)?;
                }
                let locked = hard.as_ref().or(stalled_target.as_ref().filter(|_|retry_last))
                    .is_some_and(|b| b.0 != row.model_id || b.1 != row.destination);
                let mut step = RouteStep {
                    model_id: row.model_id.clone(),
                    label: row.label.clone(),
                    account_attempt: None,
                    call_id: None,
                    reason: if locked {
                        "locked".into()
                    } else {
                        row.reason.clone()
                    },
                    duration_ms: 0,
                };
                if step.reason == "cooldown" {
                    retry = Some(retry.map_or(row.cooldown_seconds, |r| r.min(row.cooldown_seconds)));
                }
                if step.reason != "ready" {
                    temporary |= matches!(step.reason.as_str(),"cooldown"|"busy") && !locked;
                    j.trace.steps.push(step);
                    continue 'members;
                }
                if attempts >= limit {
                    step.reason = "budget".into();
                    j.trace.steps.push(step);
                    continue 'members;
                }
                let model = &catalog.models[&row.model_id];
                // Keep the lease alive for this attempt, including stream teardown.
                let slot = if let Some(pool) = &model.pool {
                    let pinned = hard.as_ref().or(stalled_target.as_ref().filter(|_|retry_last)).and_then(|b| b.2.as_deref());
                    let Some(lease) = pool.acquire(
                        &router.plugins,
                        pinned,
                        &excluded,
                        preferred.as_ref().filter(|b|b.0==row.model_id).and_then(|b|b.2.as_deref()),
                        |id|if group.policy.rate_limited_last{health.rank(&group.id,&plan::account_key(&row.destination,id))}else{0},
                    ) else {
                        temporary |= pinned.is_none() && account_attempt==0;
                        if account_attempt == 0 {
                            step.reason = if pinned.is_some() {
                                "bound_account"
                            } else {
                                "busy"
                            }
                            .into();
                            j.trace.steps.push(step);
                        }
                        continue 'members;
                    };
                    account_attempt += 1;
                    step.account_attempt = Some(account_attempt);
                    Some(lease)
                } else {
                    None
                };
                let binding = (
                    row.model_id.clone(),
                    row.destination.clone(),
                    slot.as_ref().map(|(id, _)| id.clone()),
                );
                let policy = store.redaction_settings().await?;
                let masked = group.policy.always_mask || group.policy.review_sensitive || policy.is_active() && !policy.is_provider_unmasked(&model.provider_id);
                if require_mask && !masked {
                    step.reason = "privacy".into();
                    j.trace.steps.push(step);
                    continue 'members;
                }
                require_mask |= masked;
                let private_route = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let grant = Grant {
                    resource_id: binding.2.clone(),
                    locked: hard.is_some(),
                    require_mask,always_mask:group.policy.always_mask, review_sensitive:group.policy.review_sensitive,
                    private_route: private_route.clone(),
                    request_id: j.trace.request_id.clone(),
                    group_id: group.id.clone(),
                    destination: row.destination.clone(),
                    entry: entry.clone(),
                };
                if grant
                    .check(store, &router.plugins, &model.id)
                    .await
                    .is_err()
                {
                    step.reason = "revoked".into();
                    j.trace.steps.push(step);
                    continue 'members;
                }
                let target=binding.2.as_deref().map_or_else(||row.destination.clone(),|id|plan::account_key(&row.destination,id));
                let Some(permit) = health.acquire(&target) else {
                    temporary=true;
                    step.reason = "cooldown".into();
                    j.trace.steps.push(step);
                    continue 'members;
                };
                attempts += 1;
                let mut spec = req.model.clone();
                spec.model_id = row.model_id.clone();
                let member=group.members.iter().find(|m|m.model_id==row.model_id).unwrap();
                let effort=plan::effort_for(member,&preview.effort,&model.levels,&group.policy).unwrap_or_default();
                if !effort.is_empty() || !preview.effort.is_empty(){
                    spec.reasoning.effort=(!effort.is_empty()).then(||effort.to_owned());
                    spec.reasoning.enabled=!effort.is_empty() && effort!="none";
                }
                if group.policy.output>0{
                    spec.max_output_tokens=Some(spec.max_output_tokens.unwrap_or(group.policy.output).min(group.policy.output).min(model.limit.unwrap_or(u64::MAX)));
                }
                let mut actual = inv.with_model(spec);
                aff.project_replay(&mut actual, &binding).await?;
                if attempts > 1 {
                    actual.call_id = format!("{}:route:{attempts}", inv.call_id);
                }
                step.call_id = Some(actual.call_id.clone());
                step.reason = "running".into();
                j.trace.steps.push(step);
                j.save("running").await?;
                let started = now_ms();
                let attempt_cancel = cancel.child_token();
                let _cancel_worker = attempt_cancel.clone().drop_guard();
                let mut pending = Vec::<ModelEvent>::new();
                let mut stalled=false;
                let mut events = router.once(actual, attempt_cancel, Some(grant),entry.clone());
                let mut permit = Some(permit);
                let mut committed = false;
                let first_due=tokio::time::Instant::now()+std::time::Duration::from_millis(group.policy.first_token_ms);
                loop {
                    let event = tokio::select! {
                        biased;
                        _=cancel.cancelled()=>Err(Error::Cancelled),
                        _=tokio::time::sleep_until(deadline)=>Err(Error::Provider("Routing request deadline exceeded".into())),
                        _=tokio::time::sleep_until(first_due),if streaming && !retry_last && !committed && group.policy.first_token_ms>0 && !private_route.load(std::sync::atomic::Ordering::Acquire)=>{
                            stalled=true; Err(Error::Upstream{status:504,message:"First event deadline reached".into(),delay:None})
                        },
                        v=events.next()=>v.unwrap_or_else(||Err(Error::Provider("Missing upstream completion".into()))),
                    };
                    let private = private_route.load(std::sync::atomic::Ordering::Acquire);
                    let step = j.trace.steps.last_mut().unwrap();
                    step.duration_ms = now_ms() - started;
                    match event {
                        Err(e) => {
                            let failure = if private {
                                None
                            } else {
                                health::Failure::from_error(&e)
                            };
                            step.reason = failure.as_ref().map(|f| f.reason.clone()).unwrap_or_else(
                                || match &e {
                                    Error::Cancelled => "cancelled".into(),
                                    Error::Upstream { status, .. } => status.to_string(),
                                    _ => "error".into(),
                                },
                            );
                            if matches!(e, Error::PluginResource) && !private {
                                step.reason = "resource".into();
                                if !committed && hard.is_none() && !cancel.is_cancelled() {
                                    slow_last=false;
                                    if let Some(id) = &binding.2 {
                                        excluded.insert(id.clone());
                                    }
                                    last = Some(e);
                                    if attempts + reserve < limit {
                                        continue 'accounts;
                                    }
                                    continue 'members;
                                }
                            }
                            if let Some(f) = failure.as_ref() {
                                if stalled {
                                    health.stalled(&target);
                                    slow_last=true;
                                    stalled_target=Some(binding.clone());
                                    step.reason="slow".into();
                                }else if let Some(p) = permit.take() {
                                    p.complete(Some(f));
                                }
                                if f.reason=="429" && group.policy.rate_limited_last{
                                    health.demote(&group.id,&target);
                                }
                                if !committed && hard.is_none() && !cancel.is_cancelled() {
                                    if !stalled {slow_last=false;}
                                    temporary=true;
                                    last = Some(e);
                                    if let Some(id)=&binding.2{
                                        excluded.insert(id.clone());
                                        if attempts+reserve<limit {continue 'accounts;}
                                    }
                                    continue 'members;
                                }
                            }
                            j.save(if matches!(e, Error::Cancelled) {
                                "cancelled"
                            } else {
                                "error"
                            })
                            .await?;
                            Err(e)?;
                        }
                        Ok(ev) => {
                            // Start, usage and replay metadata from a failed attempt must not leak.
                            if !committed && !starts_answer(&ev){
                                if pending.len()>=256 {Err(Error::Protocol("Too many events before first output".into()))?;}
                                pending.push(ev);
                                continue;
                            }
                            if !committed {
                                committed = true;
                                if !test && !private {positions.answered(&row.destination,step.duration_ms);}
                                if !private {
                                    if let Some(p) = permit.take() {
                                        p.complete(None);
                                    }
                                } else {
                                    step.label = "Privacy route".into();
                                }
                                if !test && entry == RouteEntry::Cursor {
                                    let bound = if private {
                                        ("private".into(), String::new(), None)
                                    } else {
                                        binding.clone()
                                    };
                                    aff.set("turn", &inv.run_id, &bound).await?;
                                }
                            }
                            if !test && !private {
                                if let ModelEvent::ToolCallStart { call_id, .. } = &ev {
                                    aff.set(
                                        "tool",
                                        &tool_key(&inv, call_id, entry == RouteEntry::Cursor),
                                        &binding,
                                    )
                                    .await?;
                                }
                                if let ModelEvent::ProviderReplayState(state) = &ev {
                                    aff.remember_replay(&inv.conversation_id, state, &binding).await?;
                                }
                            }
                            for marker in pending.drain(..){
                                if !test && !private {
                                    if let ModelEvent::ProviderReplayState(state)=&marker{
                                        aff.remember_replay(&inv.conversation_id,state,&binding).await?;
                                    }
                                }
                                yield marker;
                            }
                            if matches!(ev, ModelEvent::Done(_)) {
                                while let Some(item) = events.next().await {
                                    item?;
                                }
                                step.reason = "completed".into();
                                if !test && !private && entry == RouteEntry::Cursor && !matches!(group.policy.affinity,RouteAffinity::Off|RouteAffinity::Turn) {
                                    aff.set("preference", &inv.conversation_id, &binding)
                                        .await?;
                                }
                                j.save("completed").await?;
                                yield ev;
                                return;
                            }
                            yield ev;
                        }
                    }
                }
            }
        }
        if retry_last {break 'rounds;}
        if slow_last && hard.is_none() && !test && tokio::time::Instant::now()<deadline {
            retry_last=true;
            first_round=false;
            continue 'rounds;
        }
        if !temporary || test || hard.is_some() || tokio::time::Instant::now()>=wait_until {break 'rounds;}
        // Keep real attempts and only the latest set of skipped rows.
        let wake=(tokio::time::Instant::now()+pause).min(wait_until);
        tokio::select!{
            _=cancel.cancelled()=>Err(Error::Cancelled),
            _=tokio::time::sleep_until(wake)=>Ok(()),
        }?;
        if tokio::time::Instant::now()>=wait_until{break 'rounds;}
        if j.trace.steps[before..].iter().all(|s|s.call_id.is_none()){j.trace.steps.truncate(before);}
        pause=(pause*2).min(std::time::Duration::from_secs(15));
        first_round=false;
        }
        j.save("unavailable").await?;
        Err(last.unwrap_or_else(|| {
            Error::Provider(retry.map_or_else(
                || "No eligible routing member".into(),
                |s| format!("All routing members unavailable; retry in {s}s"),
            ))
        }))?;
    })
}

pub fn routing_destination(model: &crate::model::ModelConfig) -> String {
    destination(model)
}

fn starts_answer(event: &ModelEvent) -> bool {
    match event {
        ModelEvent::TextDelta(s) | ModelEvent::ThinkingDelta(s) => !s.is_empty(),
        ModelEvent::ToolCallStart { .. }
        | ModelEvent::ToolCallArgumentsDelta { .. }
        | ModelEvent::ToolCallEnd { .. }
        | ModelEvent::Done(_) => true,
        _ => false,
    }
}
