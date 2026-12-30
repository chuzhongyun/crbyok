//! Isolated synthetic peer for browser interoperability testing only.
use futures_util::{SinkExt, StreamExt};
use remote_web_crypto::{generate_keypair, Handshake};
use std::{error::Error, sync::Arc};
use tokio_tungstenite::{connect_async_tls_with_config, tungstenite::Message, Connector};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|v| v == "identity") {
        let (private, public) = generate_keypair()?;
        println!("{} {}", hex::encode(private), hex::encode(public));
        return Ok(());
    }
    if args.len() != 5 {
        return Err("expected URL, certificate, private key, expected peer".into());
    }
    let cert = std::fs::read(&args[2])?;
    let cert = rustls_pemfile::certs(&mut cert.as_slice())
        .next()
        .ok_or("missing certificate")??;
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert)?;
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_root_certificates(roots)
    .with_no_client_auth();
    let (mut socket, _) = connect_async_tls_with_config(
        &args[1],
        None,
        false,
        Some(Connector::Rustls(Arc::new(config))),
    )
    .await?;
    let mut seed = [0; 32];
    let mut salt = [0; 32];
    getrandom::fill(&mut seed).map_err(|_| "seed unavailable")?;
    getrandom::fill(&mut salt).map_err(|_| "salt unavailable")?;
    let nonce = socket.next().await.ok_or("missing challenge")??.into_data();
    let (id, mut proof) =
        remote_web_crypto::route::register(&seed, &salt, nonce.as_ref().try_into()?);
    let ticket: [u8; 32] = hex::decode(std::env::var("TEST_TICKET")?)?
        .try_into()
        .map_err(|_| "invalid test ticket")?;
    proof.extend(ticket);
    socket.send(Message::Binary(proof.into())).await?;
    if socket
        .next()
        .await
        .ok_or("registration failed")??
        .to_text()?
        != id
    {
        return Err("route mismatch".into());
    }
    println!("{id}");
    let mut state = Handshake::new(false, &hex::decode(&args[3])?, id.as_bytes())?;
    let input = socket.next().await.ok_or("closed")??.into_data();
    state.read(&input)?;
    socket
        .send(Message::Binary(state.write(&[])?.into()))
        .await?;
    let input = socket.next().await.ok_or("closed")??.into_data();
    state.read(&input)?;
    let mut transport = state.finish(&hex::decode(&args[4])?)?;
    let input = socket.next().await.ok_or("closed")??.into_data();
    if transport.read(&input)? != b"browser synthetic request 8f79" {
        return Err("unexpected plaintext".into());
    }
    socket
        .send(Message::Binary(
            transport.write(b"rust synthetic response 1d26")?.into(),
        ))
        .await?;
    let mut combined = Vec::new();
    for _ in 0..3 {
        let frame = socket
            .next()
            .await
            .ok_or("closed during chunks")??
            .into_data();
        let plaintext = transport.read(&frame)?;
        if plaintext.len() > 48 * 1024 || combined.len() + plaintext.len() > 100_007 {
            return Err("chunk size exceeded".into());
        }
        combined.extend(plaintext);
    }
    if combined.len() != 100_007
        || combined
            .iter()
            .enumerate()
            .any(|(i, byte)| *byte != (i % 251) as u8)
    {
        return Err("chunk contents mismatch".into());
    }
    socket
        .send(Message::Binary(transport.write(b"chunk-ack")?.into()))
        .await?;
    Ok(())
}
