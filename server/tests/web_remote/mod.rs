//! Isolated gateway, ephemeral TLS and a synthetic Cursor WatchSessions stream.
pub mod cloud;
mod scenario;
use axum::body::Bytes;
use cloud::{Cloud, Credentials};
use crbyok_server::{
    cursor::{
        protocol::{
            connect,
            proto::{
                agent::v1 as pb,
                aiserver::v1::remote_presence::{TunnelFrame, FRAME_KIND_RESPONSE},
            },
        },
        remote_host::RemoteHostRpc,
    },
    local_app::CursorHarness,
    model::{ModelConfigInput, ModelType, OPENAI_CHAT_ENDPOINT},
    network::NetworkClients,
    plugin::{PluginRegistry, PluginRuntime},
    remote::RemoteService,
    secrets::MemoryVault,
    storage::Store,
};
use futures_util::{SinkExt, StreamExt};
use prost::Message as ProstMessage;
use remote_web_crypto::{Handshake, Transport};
use serde_json::{json, Value};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    net::{TcpListener, TcpStream},
    time::{sleep, timeout},
};
use tokio_stream::wrappers::UnboundedReceiverStream;
use tokio_tungstenite::{
    connect_async_tls_with_config,
    tungstenite::{client::IntoClientRequest, Message},
    Connector, MaybeTlsStream, WebSocketStream,
};
use uuid::Uuid;

pub struct Harness {
    pub cloud: Cloud,
    pub service: RemoteService,
    pub actions: Actions,
    pub resume_send: Arc<tokio::sync::Notify>,
    pub root: String,
    pub origin: String,
    client: Connector,
    _dir: tempfile::TempDir,
    proxy: tokio::sync::watch::Sender<SocketAddr>,
    gateway: tokio_util::sync::CancellationToken,
    assets: Option<std::path::PathBuf>,
}

fn model_input(model_id: &str) -> ModelConfigInput {
    ModelConfigInput {
        sort_order: 1,
        display_name: "Fixture Chat".into(),
        group_name: None,
        visible_clients: None,
        model_type: ModelType::OpenAi,
        base_url: "http://127.0.0.1:1/v1".into(),
        use_full_url: false,
        api_key: Some("test-key".into()),
        clear_credential: false,
        tooltip_data: "模型介绍".into(),
        model_id: model_id.into(),
        reasoning_effort: None,
        supported_reasoning_levels: None,
        openai_endpoint: OPENAI_CHAT_ENDPOINT.into(),
        openai_extra_params_enabled: false,
        openai_extra_params: serde_json::json!({}),
        custom_headers_enabled: false,
        custom_headers: serde_json::json!({}),
        anthropic_extra_params_enabled: false,
        anthropic_extra_params: serde_json::json!({}),
        context_window_tokens: None,
        max_completion_tokens: None,
        anthropic_max_tokens: None,
        anthropic_thinking_effort: None,
        thinking_budget_tokens: None,
        preset_context: None,
        preset_effort: None,
        preset_fast: None,
    }
}

pub type Actions = Arc<std::sync::Mutex<Vec<Value>>>;
fn synthetic_cursor(
    actions: Actions,
    root: String,
    mode: String,
    resume_send: Arc<tokio::sync::Notify>,
) -> RemoteHostRpc {
    let rpc = RemoteHostRpc::default();
    let peer = rpc.clone();
    tokio::spawn(async move {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let mut wire = Box::pin(peer.accept(UnboundedReceiverStream::new(rx)));
        let mut streams = std::collections::HashMap::<String, TunnelFrame>::new();
        let mut catalogue = None;
        let mut edited: Option<pb::AgentHostSession> = None;
        while let Some(Ok(raw)) = wire.next().await {
            let frame: TunnelFrame = connect::decode_unary(&raw).unwrap();
            let write = |to: &TunnelFrame, data: Vec<u8>| {
                let response = TunnelFrame {
                    kind: FRAME_KIND_RESPONSE,
                    data,
                    ..to.clone()
                };
                tx.send(Ok(connect::encode_message(&response).unwrap()))
                    .unwrap();
            };
            if mode == "organize" {
                if let (Some(to), Some(session)) = (&catalogue, &mut edited) {
                    if scenario::organize(&frame, session, &actions) {
                        write(&frame, vec![]);
                        write(
                            to,
                            pb::WatchAgentHostSessionsEvent {
                                event: Some(pb::watch_agent_host_sessions_event::Event::Updated(
                                    pb::AgentHostSessionUpdated {
                                        session: Some(session.clone()),
                                    },
                                )),
                            }
                            .encode_to_vec(),
                        );
                        continue;
                    }
                }
            }
            if let Some(response) = scenario::respond(&mode, &frame, &root, &actions) {
                write(&frame, response);
                continue;
            }
            use pb::{agent_host_session_event::Event, interaction_update::Message};
            let event = |to: &TunnelFrame, event: Event| {
                write(
                    to,
                    pb::AgentHostSessionEvent {
                        event_id: 0,
                        event: Some(event),
                    }
                    .encode_to_vec(),
                );
            };
            let text = |text: &str| {
                Event::InteractionUpdate(pb::InteractionUpdate {
                    message: Some(Message::TextDelta(pb::TextDeltaUpdate {
                        text: text.into(),
                        ..Default::default()
                    })),
                })
            };
            if frame.method.ends_with("/AttachSession") {
                let req = pb::AttachAgentHostSessionRequest::decode(&frame.data[..]).unwrap();
                event(
                    &frame,
                    Event::ConversationState(
                        if matches!(mode.as_ref(), "files" | "native" | "queue") {
                            scenario::files()
                        } else {
                            Default::default()
                        },
                    ),
                );
                event(&frame, text("**连接成功**\n\n```js\nconst ok = true;\n```"));
                streams.insert(req.session_id, frame);
                continue;
            }
            if frame.method.ends_with("/CreateSession") {
                let req = pb::CreateAgentHostSessionRequest::decode(&frame.data[..]).unwrap();
                actions
                    .lock()
                    .unwrap()
                    .push(json!({"created":req.session_id}));
                write(
                    &frame,
                    pb::CreateAgentHostSessionResponse {}.encode_to_vec(),
                );
                continue;
            }
            if frame.method.ends_with("/SendAction") {
                let req = pb::SendAgentHostActionRequest::decode(&frame.data[..]).unwrap();
                let pb::conversation_action::Action::UserMessageAction(action) =
                    req.action.unwrap().action.unwrap()
                else {
                    panic!("unexpected action")
                };
                let user = action.user_message.unwrap();
                let turn_id = user.message_id.clone();
                let params = req.requested_model.as_ref().map(|m| {
                    m.parameters
                        .iter()
                        .map(|p| (p.id.clone(), p.value.clone()))
                        .collect::<std::collections::BTreeMap<_, _>>()
                });
                actions.lock().unwrap().push(json!({"images":crbyok_server::cursor::remote_host::remote_user_images(&turn_id).map_or(0,|x|x.len()),"operation":turn_id,"mode":user.mode,"model":req.model_id,"params":params,"session":req.session_id}));
                if mode == "native" {
                    resume_send.notified().await;
                }
                write(
                    &frame,
                    pb::SendAgentHostActionResponse {
                        turn_id: turn_id.clone(),
                        ..Default::default()
                    }
                    .encode_to_vec(),
                );
                if mode == "queue" {
                    // Hold both turns until the controller explicitly cancels.
                    continue;
                }
                if let Some(to) = streams.get(&req.session_id) {
                    event(
                        to,
                        Event::TurnStarted(pb::AgentHostTurnStarted {
                            turn_id: turn_id.clone(),
                        }),
                    );
                    event(
                        to,
                        Event::InteractionUpdate(pb::InteractionUpdate {
                            message: Some(Message::UserMessageAppended(
                                pb::UserMessageAppendedUpdate {
                                    user_message: Some(user),
                                },
                            )),
                        }),
                    );
                    event(to, text("已收到"));
                    event(to, text("本次请求"));
                    event(
                        to,
                        Event::TurnSettled(pb::AgentHostTurnSettled {
                            turn_id,
                            outcome: 1,
                            ..Default::default()
                        }),
                    );
                }
                continue;
            }
            if !frame.method.ends_with("/WatchSessions") {
                continue;
            }
            let sessions: Vec<_> = [root.as_str(), "/synthetic/other"]
                .into_iter()
                .enumerate()
                .map(|(i, path)| pb::AgentHostSession {
                    session_id: format!("chat-{i}"),
                    title: Some(format!("示例对话 {i}")),
                    workspace: Some(pb::AgentHostWorkspace {
                        workspace_paths: vec![path.into()],
                        ..Default::default()
                    }),
                    ..Default::default()
                })
                .collect();
            if mode == "organize" {
                catalogue = Some(frame.clone());
                edited = sessions.first().cloned();
            }
            let event = pb::WatchAgentHostSessionsEvent {
                event: Some(pb::watch_agent_host_sessions_event::Event::Snapshot(
                    pb::AgentHostSessionsSnapshot {
                        sessions,
                        ..Default::default()
                    },
                )),
            };
            let response = TunnelFrame {
                kind: FRAME_KIND_RESPONSE,
                data: event.encode_to_vec(),
                ..frame
            };
            let data: Bytes = connect::encode_message(&response).unwrap();
            if tx.send(Ok(data)).is_err() {
                break;
            }
        }
    });
    rpc
}

pub type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
pub struct Browser {
    pub socket: Socket,
    pub transport: Transport,
}
impl Browser {
    pub async fn send(&mut self, data: &[u8]) {
        self.socket
            .send(Message::binary(self.transport.write(data).unwrap()))
            .await
            .unwrap();
    }
    pub async fn recv(&mut self) -> Value {
        let bytes = self.socket.next().await.unwrap().unwrap().into_data();
        serde_json::from_slice(&self.transport.read(&bytes).unwrap()).unwrap()
    }
}

async fn gateway(
    cloud: &Cloud,
    origin: &str,
    assets: Option<std::path::PathBuf>,
) -> (SocketAddr, tokio_util::sync::CancellationToken) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay = listener.local_addr().unwrap();
    let stop = tokio_util::sync::CancellationToken::new();
    let mut cfg = web_relay::config::Config::new(origin).unwrap();
    cfg.authority =
        Some(web_relay::authority::Authority::new(cloud.addr, cloud.key.clone()).unwrap());
    let mut app = web_relay::router(cfg, stop.clone())
        .merge(web_account::api::directory(
            origin.to_owned(),
            cloud.user.issuer.clone(),
            cloud.db.clone(),
        ))
        .merge(web_account::presence::router(cloud.db.clone()));
    if let Some(dir) = assets {
        // Serve the deployment policy on the real TLS response. Intercepting
        // navigation in Playwright changes Chromium's network address space.
        let policy: axum::http::HeaderValue = include_str!("../../../deploy/web-remote/nginx.conf")
            .split_once("add_header Content-Security-Policy \"")
            .unwrap()
            .1
            .split_once('\"')
            .unwrap()
            .0
            .replace("${WEB_HOST}", origin.strip_prefix("https://").unwrap())
            .parse()
            .unwrap();
        app = app
            .route_service(
                "/account/",
                tower_http::services::ServeFile::new(dir.join("index.html")),
            )
            .route_service(
                "/account/{section}",
                tower_http::services::ServeFile::new(dir.join("index.html")),
            )
            .fallback_service(tower_http::services::ServeDir::new(dir))
            .layer(axum::middleware::map_response(
                move |mut res: axum::response::Response| {
                    res.headers_mut()
                        .insert(axum::http::header::CONTENT_SECURITY_POLICY, policy.clone());
                    std::future::ready(res)
                },
            ));
    }
    let shutdown = stop.clone();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown.cancelled_owned())
        .await
        .unwrap();
    });
    (relay, stop)
}

impl Harness {
    pub async fn restart_gateway(&mut self) {
        let (addr, next) = gateway(&self.cloud, &self.origin, self.assets.clone()).await;
        self.proxy.send_replace(addr);
        self.gateway.cancel();
        self.gateway = next;
    }

    pub async fn start() -> Self {
        Self::serve(None).await
    }
    pub async fn serve(assets: Option<std::path::PathBuf>) -> Self {
        Self::scenario(assets, "default").await
    }
    pub async fn scenario(assets: Option<std::path::PathBuf>, mode: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = if matches!(mode, "files" | "native" | "queue") {
            scenario::workspace(dir.path())
        } else {
            "/synthetic/work".to_string()
        };
        let tls = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("https://{}", tls.local_addr().unwrap());
        let cloud = Cloud::new(&origin).await;
        let (relay, gateway) = gateway(&cloud, &origin, assets.clone()).await;
        let (proxy, upstream) = tokio::sync::watch::channel(relay);
        let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
        let path = dir.path().join("fixture.der");
        std::fs::write(&path, cert.cert.der()).unwrap();
        let mut roots = rustls::RootCertStore::empty();
        roots.add(cert.cert.der().clone()).unwrap();
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let client = rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let cfg = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.cert.der().clone()],
                rustls::pki_types::PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der())
                    .into(),
            )
            .unwrap();
        let accept = tokio_rustls::TlsAcceptor::from(Arc::new(cfg));
        tokio::spawn(async move {
            while let Ok((incoming, _)) = tls.accept().await {
                let accept = accept.clone();
                let relay = *upstream.borrow();
                tokio::spawn(async move {
                    // Speculative browser connections may abandon TLS or
                    // reject the ephemeral certificate before a trusted retry.
                    let Ok(mut s) = accept.accept(incoming).await else {
                        return;
                    };
                    let Ok(mut upstream) = TcpStream::connect(relay).await else {
                        return;
                    };
                    let _ = tokio::io::copy_bidirectional(&mut s, &mut upstream).await;
                });
            }
        });
        std::env::set_var("CRBYOK_WEB_REMOTE_TEST_CERT_DER", &path);
        std::env::set_var("CRBYOK_WEB_REMOTE_ORIGIN", &origin);
        let (service, actions, resume_send) = Self::computer(
            &cloud,
            "Main",
            dir.path(),
            root.clone(),
            mode,
            assets.is_some(),
        )
        .await;
        Self {
            cloud,
            service,
            actions,
            resume_send,
            root,
            origin,
            client: Connector::Rustls(Arc::new(client)),
            _dir: dir,
            proxy,
            gateway,
            assets,
        }
    }
    pub async fn second_computer(&self) -> RemoteService {
        let dir = self._dir.path().join("second");
        std::fs::create_dir(&dir).unwrap();
        Self::computer(
            &self.cloud,
            "Second",
            &dir,
            self.root.clone(),
            "default",
            true,
        )
        .await
        .0
    }
    async fn computer(
        cloud: &Cloud,
        label: &str,
        dir: &std::path::Path,
        root: String,
        mode: &str,
        models: bool,
    ) -> (RemoteService, Actions, Arc<tokio::sync::Notify>) {
        let vault = Arc::new(MemoryVault::default());
        let store = Store::connect_with_vault(
            &format!("sqlite://{}", dir.join("fixture.db").display()),
            vault.clone(),
        )
        .await
        .unwrap();
        cloud.bind(&store, &vault, &root, label).await;
        if models {
            store
                .create_model(&model_input("fixture-chat"))
                .await
                .unwrap();
        }
        let plugins = PluginRegistry::managed(
            store.clone(),
            PluginRuntime::managed().unwrap(),
            "2.0.6".into(),
        )
        .unwrap();
        let clients = NetworkClients::new(store.clone());
        let local =
            CursorHarness::new(store.clone(), Some(plugins.clone()), clients.clone()).unwrap();
        let actions = Actions::default();
        let resume_send = Arc::new(tokio::sync::Notify::new());
        let service = RemoteService::new(
            store,
            plugins,
            clients,
            local,
            synthetic_cursor(
                actions.clone(),
                root.clone(),
                mode.to_string(),
                resume_send.clone(),
            ),
        );
        service.reconcile_on_startup().await;
        timeout(Duration::from_secs(8), async {
            loop {
                let status = service.web_status().await.unwrap();
                if status.gateway_online && status.workspaces.len() == 2 {
                    break;
                }
                sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("presence and synthetic Cursor snapshot");
        (service, actions, resume_send)
    }
    pub async fn policy(&self, service: &RemoteService, write: bool) {
        let status = service.web_status().await.unwrap();
        let b = status.binding.unwrap();
        let grant = crbyok_server::remote::access::WebGrant {
            roots: [self.root.clone()].into(),
            direct: self.assets.is_some(),
            messages: write,
            approvals: write,
            review: if self.assets.is_some() {
                write
            } else {
                self.root != "/synthetic/work"
            },
        };
        if grant != b.grant {
            assert!(service
                .set_web_policy(control_api::WebPolicyInput {
                    binding_id: b.id,
                    expected_version: b.policy_version,
                    grant
                })
                .await
                .unwrap())
        }
        self.ready(service).await;
    }
    pub async fn ready(&self, service: &RemoteService) {
        timeout(Duration::from_secs(8), async {
            while !service.web_status().await.unwrap().gateway_online {
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
    }
    pub async fn grant(&self, private: &[u8], write: bool) -> Credentials {
        self.policy(&self.service, write).await;
        self.cloud.register(private).await
    }
    pub async fn resume(&self, private: &[u8], credentials: &Credentials) -> Browser {
        use remote_web_crypto::device::{Device, Role};
        self.ready(&self.service).await;
        let binding =
            Uuid::parse_str(&self.service.web_status().await.unwrap().binding.unwrap().id).unwrap();
        let t = self.cloud.ticket(credentials, binding).await;
        let id = Uuid::parse_str(t["id"].as_str().unwrap()).unwrap();
        let key = |k: &str| hex::decode(t[k].as_str().unwrap()).unwrap();
        let desktop = Device {
            role: Role::Desktop,
            id: *binding.as_bytes(),
            trust: credentials.device.trust,
            signing: key("signing").try_into().unwrap(),
            noise: key("noise").try_into().unwrap(),
        };
        assert!(desktop.verify(&key("proof")));
        let prologue = credentials
            .device
            .prologue(&desktop, id.as_bytes(), t["policy"].as_u64().unwrap())
            .unwrap();
        let mut req = format!("wss://{}/v1/browser", &self.origin[8..])
            .into_client_request()
            .unwrap();
        req.headers_mut()
            .insert("origin", self.origin.parse().unwrap());
        let (mut socket, _) =
            connect_async_tls_with_config(req, None, false, Some(self.client.clone()))
                .await
                .unwrap();
        socket
            .send(Message::text(
                t["route"].as_str().unwrap().to_owned() + t["ticket"].as_str().unwrap(),
            ))
            .await
            .unwrap();
        let mut hs = Handshake::new(true, private, &prologue).unwrap();
        socket
            .send(Message::binary(hs.write(&[]).unwrap()))
            .await
            .unwrap();
        hs.read(&socket.next().await.unwrap().unwrap().into_data())
            .unwrap();
        assert_eq!(hs.peer().unwrap(), desktop.noise);
        socket
            .send(Message::binary(hs.write(&[]).unwrap()))
            .await
            .unwrap();
        let mut browser = Browser {
            socket,
            transport: hs.finish(&desktop.noise).unwrap(),
        };
        let auth = browser.recv().await;
        assert_eq!(auth["kind"], "connected");
        assert_eq!(auth["policy"], t["policy"]);
        browser
    }
    pub fn stop_gateway(&self) {
        self.gateway.cancel();
    }
}
impl Browser {
    pub async fn request(&mut self, id: u32, method: &str, params: Value) {
        let mut bytes = id.to_be_bytes().to_vec();
        bytes.extend(1_u64.to_be_bytes());
        bytes.extend(serde_json::to_vec(&json!({"id":id,"m":method,"p":params})).unwrap());
        self.send(&bytes).await;
    }
    pub async fn expect_revoked(&mut self) {
        timeout(Duration::from_secs(2), async {
            // The presence watcher may beat the relay to revocation. In that
            // case only the authenticated terminal notification may precede EOF.
            let mut notified = false;
            loop {
                match self.socket.next().await {
                    None | Some(Err(_) | Ok(Message::Close(_))) => break,
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    Some(Ok(Message::Binary(data))) if !notified => {
                        let payload = self.transport.read(&data).unwrap();
                        assert_eq!(
                            serde_json::from_slice::<Value>(&payload).unwrap(),
                            json!({"kind":"disconnected","protocol":2})
                        );
                        notified = true;
                    }
                    _ => panic!("unexpected frame after revocation"),
                }
            }
        })
        .await
        .expect("revocation did not close the socket");
    }
    pub async fn read_msg(&mut self) -> Value {
        let bytes = self.socket.next().await.unwrap().unwrap().into_data();
        let msg = self.transport.read(&bytes).unwrap();
        assert_eq!(&msg[4..12], &1_u64.to_be_bytes());
        serde_json::from_slice(&msg[12..]).unwrap()
    }
    pub async fn reply(&mut self, id: u32) -> Value {
        loop {
            let msg = self.read_msg().await;
            if msg["id"] == id {
                return msg;
            }
            assert!(msg["ev"].is_string());
        }
    }
    pub async fn call(&mut self, id: u32, method: &str, params: Value) -> Value {
        self.request(id, method, params).await;
        self.reply(id).await
    }
    pub async fn view(&mut self) -> (Value, Value) {
        let state = self.call(1, "state", json!({})).await;
        let epoch = state["r"]["clients"][0]["epoch"].clone();
        assert!(epoch.is_u64());
        let p = json!({"session":"chat-0","serial":1,"epoch":epoch});
        let reply = self.call(2, "open", p.clone()).await;
        assert!(reply["e"].is_null(), "{reply}");
        let mut view = reply["r"].clone();
        while view["hydrated"] != true {
            let msg = self.read_msg().await;
            if msg["ev"] == "session" {
                view = msg["d"].clone();
            }
        }
        (p, view)
    }
}
