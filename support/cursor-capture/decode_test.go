package main

import (
	"encoding/base64"
	"encoding/json"
	"io"
	"os"
	"path/filepath"
	"runtime"
	"testing"

	aiserverv1 "github.com/chuzhongyun/crbyok/cursor-proto/gen/aiserver/v1"
)

type capturedWireSample struct {
	Encoding     string `json:"encoding"`
	ProtobufType string `json:"protobuf_type,omitempty"`
	Payload      string `json:"payload"`
}

type connectWireFixture struct {
	SchemaVersion int `json:"schema_version"`
	Samples       struct {
		EndStream    capturedWireSample `json:"end_stream"`
		ErrorDetails capturedWireSample `json:"error_details"`
		KVAck        capturedWireSample `json:"kv_ack"`
	} `json:"samples"`
}

func loadConnectWireFixture(t *testing.T) connectWireFixture {
	t.Helper()
	_, filename, _, ok := runtime.Caller(0)
	if !ok {
		t.Fatal("locate decode_test.go")
	}
	path := filepath.Join(filepath.Dir(filename), "..", "..", "protocols", "cursor", "fixtures", "connect_wire.v1.json")
	file, err := os.Open(path)
	if err != nil {
		t.Fatalf("open connect wire fixture: %v", err)
	}
	defer file.Close()

	var fixture connectWireFixture
	decoder := json.NewDecoder(file)
	decoder.DisallowUnknownFields()
	if err := decoder.Decode(&fixture); err != nil {
		t.Fatalf("decode connect wire fixture: %v", err)
	}
	if err := decoder.Decode(&struct{}{}); err != io.EOF {
		t.Fatalf("connect wire fixture has trailing JSON: %v", err)
	}
	if fixture.SchemaVersion != 1 {
		t.Fatalf("unsupported connect wire fixture schema version: %d", fixture.SchemaVersion)
	}
	return fixture
}

func TestCapturedWireFixture(t *testing.T) {
	fixture := loadConnectWireFixture(t)

	t.Run("end stream", func(t *testing.T) {
		sample := fixture.Samples.EndStream
		if sample.Encoding != "hex" {
			t.Fatalf("unexpected end-stream encoding: %q", sample.Encoding)
		}
		frames, err := decodeStoredConnectFrames(sample.Payload, "aiserver.v1.ErrorDetails", "")
		if err != nil {
			t.Fatalf("decode captured end-stream frame: %v", err)
		}
		if len(frames) != 1 {
			t.Fatalf("decoded %d frames, want 1", len(frames))
		}
		frame := frames[0]
		if frame.Error != "" {
			t.Fatalf("decode captured end-stream frame: %s", frame.Error)
		}
		if frame.Flags != 2 || !frame.EndStream || frame.Kind != "end_stream" {
			t.Fatalf("unexpected end-stream frame: %+v", frame)
		}
		if frame.MessageType != "connect.error.v1.EndStreamResponse" || frame.JSON != "{}" {
			t.Fatalf("unexpected end-stream payload: %+v", frame)
		}
	})

	t.Run("ErrorDetails", func(t *testing.T) {
		sample := fixture.Samples.ErrorDetails
		if sample.Encoding != "base64_standard_no_pad" || sample.ProtobufType != "aiserver.v1.ErrorDetails" {
			t.Fatalf("unexpected ErrorDetails metadata: %+v", sample)
		}
		payload, err := base64.RawStdEncoding.DecodeString(sample.Payload)
		if err != nil {
			t.Fatalf("decode captured ErrorDetails base64: %v", err)
		}
		frame := newConnectFrameDecoder(sample.ProtobufType, "", 1, nil).decode(0, payload)
		if frame.Error != "" {
			t.Fatalf("decode captured ErrorDetails protobuf: %s", frame.Error)
		}
		if frame.MessageType != sample.ProtobufType {
			t.Fatalf("unexpected ErrorDetails frame: %+v", frame)
		}

		var decoded struct {
			Error      string `json:"error"`
			IsExpected *bool  `json:"is_expected"`
			Details    struct {
				Title       string `json:"title"`
				IsRetryable *bool  `json:"is_retryable"`
			} `json:"details"`
		}
		if err := json.Unmarshal([]byte(frame.JSON), &decoded); err != nil {
			t.Fatalf("parse decoded ErrorDetails JSON: %v", err)
		}
		if decoded.Error != "ERROR_NOT_LOGGED_IN" || decoded.IsExpected == nil || !*decoded.IsExpected {
			t.Fatalf("unexpected ErrorDetails status: %+v", decoded)
		}
		if decoded.Details.Title != "Authentication error" || decoded.Details.IsRetryable == nil || *decoded.Details.IsRetryable {
			t.Fatalf("unexpected custom ErrorDetails: %+v", decoded.Details)
		}
	})

	t.Run("KV ack", func(t *testing.T) {
		sample := fixture.Samples.KVAck
		if sample.Encoding != "hex" || sample.ProtobufType != "agent.v1.AgentClientMessage" {
			t.Fatalf("unexpected KV ack metadata: %+v", sample)
		}
		message, kind, err := decodeBidiClientMessage(&aiserverv1.BidiAppendRequest{Data: sample.Payload})
		if err != nil {
			t.Fatalf("decode captured KV ack: %v", err)
		}
		if kind != "kv_client_message" || message.GetKvClientMessage() == nil {
			t.Fatalf("unexpected AgentClientMessage kind %q: %v", kind, message)
		}
		kv := message.GetKvClientMessage()
		if kv.GetId() != 1 || kv.GetSetBlobResult() == nil {
			t.Fatalf("unexpected KV ack: %v", kv)
		}
	})
}
