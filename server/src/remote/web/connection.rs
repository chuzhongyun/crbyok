use super::{denied, frames::Frames, negotiate, session, Context};
use crate::Result;
use remote_web_crypto::device::Device;
use std::sync::Arc;
use tokio::time::{timeout, Duration};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
pub(super) struct Link {
    pub id: Uuid,
    pub peer: Device,
    pub salt: [u8; 32],
    pub name: String,
    pub grant: Option<Uuid>,
    pub attempt: Option<Uuid>,
}
pub(super) async fn run(
    ctx: Arc<Context>,
    link: Link,
    ticket: String,
    stop: CancellationToken,
) -> Result<()> {
    let b = &ctx.binding;
    let init = async {
        let mut socket = Frames::relay(
            ctx.endpoint
                .connect(&ctx.identity, &link.salt, &ticket)
                .await?,
        );
        let prologue = link
            .peer
            .prologue(
                &ctx.identity.device(b)?,
                link.id.as_bytes(),
                b.version as u64,
            )
            .ok_or_else(denied)?;
        let noise = negotiate::handshake(&mut socket, &ctx, &link, &prologue).await?;
        let (mut socket, mut noise, control) = timeout(
            Duration::from_secs(5),
            negotiate::choose(&ctx, &link, socket, noise),
        )
        .await
        .map_err(|_| denied())??;
        let initial = serde_json::to_vec(
            &serde_json::json!({"kind":"connected","protocol":2,"grant":b.grant,"policy":b.version}),
        )?;
        socket
            .send(noise.write(&initial).map_err(|_| denied())?)
            .await?;
        Ok::<_, crate::Error>((socket, noise, control))
    };
    let (mut s, mut noise, control) = tokio::select! {biased;
    _=stop.cancelled()=>return Ok(()),
    result=timeout(Duration::from_secs(20),init)=>result.map_err(|_|denied())??,
    };
    let mut owner = format!(
        "{}/{}/{}/{}",
        b.account,
        b.epoch,
        b.id,
        Uuid::from_bytes(link.peer.id)
    );
    if let Some(grant) = link.grant {
        owner.push_str(&format!("/{grant}"));
    }
    let watch = async move {
        match control {
            Some(c) => c.watch().await,
            None => std::future::pending().await,
        }
    };
    let result = tokio::select! {biased;
    failed=watch=>failed,
    result=session::run(
        &ctx.dispatch,
        session::AccessInfo {
            owner,
            name: link.name,
            binding: b,
        },
        stop.clone(),
        &mut s,
        &mut noise,
    )=>result,
    };
    // Only an intentional local disconnect gets a terminal notification.
    // Network loss leaves the browser free to renew its authorization.
    if stop.is_cancelled() && !ctx.stop.is_cancelled() {
        if let Ok(msg) = noise.write(br#"{"kind":"disconnected","protocol":2}"#) {
            let _ = timeout(Duration::from_secs(1), s.send(msg)).await;
        }
    }
    result
}
