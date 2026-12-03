use std::hint::black_box;

use crbyok_server::{
    api::cursor::bidi,
    cursor::protocol::{
        connect,
        proto::{agent::v1 as agent, aiserver::v1 as ai},
    },
};
use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion, Throughput};
use prost::Message;

const MULTI_FRAME_COUNT: usize = 16;

fn agent_message() -> agent::AgentClientMessage {
    agent::AgentClientMessage {
        message: Some(agent::agent_client_message::Message::RunRequest(
            agent::AgentRunRequest {
                action: Some(agent::ConversationAction {
                    action: Some(agent::conversation_action::Action::UserMessageAction(
                        agent::UserMessageAction {
                            user_message: Some(agent::UserMessage {
                                text: "deterministic protocol benchmark payload ".repeat(16),
                                message_id: "benchmark-message".into(),
                                mode: agent::AgentMode::Agent as i32,
                                ..Default::default()
                            }),
                            ..Default::default()
                        },
                    )),
                    ..Default::default()
                }),
                conversation_id: Some("benchmark-conversation".into()),
                run_id: Some("benchmark-run".into()),
                requested_model: Some(agent::RequestedModel {
                    model_id: "benchmark-model".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )),
    }
}

fn append_request(payload: Vec<u8>) -> ai::BidiAppendRequest {
    ai::BidiAppendRequest {
        data: String::new(),
        request_id: Some(ai::BidiRequestId {
            request_id: "benchmark-request".into(),
        }),
        append_seqno: 42,
        data_binary: payload,
    }
}

fn benchmark_connect(c: &mut Criterion) {
    let request = append_request(agent_message().encode_to_vec());
    let single_frame = connect::encode_message(&request).expect("fixture must encode");
    let mut multiple_frames = Vec::with_capacity(single_frame.len() * MULTI_FRAME_COUNT);
    for _ in 0..MULTI_FRAME_COUNT {
        multiple_frames.extend_from_slice(&single_frame);
    }

    let mut group = c.benchmark_group("connect");

    group.throughput(Throughput::Bytes(single_frame.len() as u64));
    group.bench_function("encode_message", |b| {
        b.iter(|| {
            black_box(connect::encode_message(black_box(&request)).expect("request must encode"))
        });
    });

    group.throughput(Throughput::Bytes(single_frame.len() as u64));
    group.bench_function("decode_unary", |b| {
        b.iter(|| {
            let decoded: ai::BidiAppendRequest =
                connect::decode_unary(black_box(single_frame.as_ref())).expect("frame must decode");
            black_box(decoded)
        });
    });

    group.throughput(Throughput::Bytes(single_frame.len() as u64));
    group.bench_with_input(
        BenchmarkId::new("decode_frames", "single"),
        single_frame.as_ref(),
        |b, frame| {
            b.iter(|| {
                black_box(connect::decode_frames(black_box(frame)).expect("frame must decode"))
            });
        },
    );

    group.throughput(Throughput::Bytes(multiple_frames.len() as u64));
    group.bench_with_input(
        BenchmarkId::new("decode_frames", "multiple_16"),
        multiple_frames.as_slice(),
        |b, frames| {
            b.iter(|| {
                black_box(connect::decode_frames(black_box(frames)).expect("frames must decode"))
            });
        },
    );

    group.finish();
}

fn benchmark_bidi_envelope_decode(c: &mut Criterion) {
    let payload = agent_message().encode_to_vec();
    let binary_request = append_request(payload.clone());
    let hex_request = ai::BidiAppendRequest {
        data: hex::encode(&payload),
        request_id: binary_request.request_id.clone(),
        append_seqno: binary_request.append_seqno,
        data_binary: Vec::new(),
    };

    let mut group = c.benchmark_group("bidi_envelope_decode");

    group.throughput(Throughput::Bytes(payload.len() as u64));
    group.bench_function("binary", |b| {
        b.iter(|| {
            black_box(bidi::decode(black_box(&binary_request)).expect("request must decode"))
        });
    });

    group.throughput(Throughput::Bytes(hex_request.data.len() as u64));
    group.bench_function("hex", |b| {
        b.iter(|| black_box(bidi::decode(black_box(&hex_request)).expect("request must decode")));
    });

    group.finish();
}

criterion_group!(benches, benchmark_connect, benchmark_bidi_envelope_decode);
criterion_main!(benches);
