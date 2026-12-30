/*__CRBYOK_MOLTEN_RELAY_RUNTIME_START_v1__*/
;(function () {
  if (globalThis.__crbyokWrapTransport) return;
  const fs = require("node:fs");
  const http = require("node:http");
  const https = require("node:https");
  const zlib = require("node:zlib");
  const util = require("node:util");
  const crypto = require("node:crypto");

  const gunzipAsync = util.promisify(zlib.gunzip);
  const brotliDecompressAsync = util.promisify(zlib.brotliDecompress);
  const inflateAsync = util.promisify(zlib.inflate);

  const CONFIG_PATH = __CRBYOK_RELAY_CONFIG_PATH__;
  const UPSTREAM_ORIGIN = "https://api2.cursor.sh";
  const UPSTREAM_URL_HEADER = "x-server-upstream-url";
  const BACKOFF_MS = [1000, 2000, 5000, 15000, 30000];
  const REQUEST_HEAD_TIMEOUT_MS = 30000;
  const CALL_END_WAIT_MS = 30000;
  const MAX_ACTIVE_CALLS = 256;

  const ALLOWED_METHODS = new Map([
    ["agent.v1.AgentService", new Set(["Run", "UploadConversationBlobs"])],
    [
      "aiserver.v1.InferenceService",
      new Set([
        "RunInference",
        "Stream",
        "RecordAgentFollowupClassification",
        "RecordAgentPostTurnLabeling",
      ]),
    ],
    [
      "aiserver.v1.AiService",
      new Set([
        "RunWebSearch",
        "RunFalconWebSearch",
        "RunWebFetch",
        "RunGenerateImage",
        "RunGenerateVideo",
        "RunXSearch",
        "ClassifyAgentAutoReview",
      ]),
    ],
    ["aiserver.v1.RepositoryService", new Set(["SearchRepositoryV2"])],
  ]);

  const DROPPED_REQUEST_HEADERS = new Set([
    "authorization",
    "proxy-authorization",
    "cookie",
    "connection",
    "content-length",
    "content-type",
    "content-encoding",
    "accept-encoding",
    "connect-accept-encoding",
    "connect-content-encoding",
    "forwarded",
    "host",
    "keep-alive",
    "te",
    "trailer",
    "transfer-encoding",
    "true-client-ip",
    "upgrade",
    "via",
    "x-client-ip",
    "x-cursor-cf-origin-secret",
    "x-cursor-team-id",
    "x-real-ip",
  ]);
  const DROPPED_REQUEST_PREFIXES = ["cf-", "proxy-", "sec-websocket-", "x-forwarded-"];
  const DROPPED_RESPONSE_HEADERS = new Set([
    "set-cookie",
    "x-cursor-relay-error-name",
    "connection",
    "keep-alive",
    "transfer-encoding",
    "content-length",
    "content-encoding",
  ]);

  const CONNECT_CODE_BY_NAME = {
    canceled: 1,
    unknown: 2,
    invalid_argument: 3,
    deadline_exceeded: 4,
    not_found: 5,
    already_exists: 6,
    permission_denied: 7,
    resource_exhausted: 8,
    failed_precondition: 9,
    aborted: 10,
    out_of_range: 11,
    unimplemented: 12,
    internal: 13,
    unavailable: 14,
    data_loss: 15,
    unauthenticated: 16,
  };

  const state = {
    authByClient: new Map(),
    latestAuth: { accessToken: "", selectedTeamId: "" },
    clientHeaders: Object.create(null),
  };

  function readBackendUrl() {
    try {
      const raw = fs.readFileSync(CONFIG_PATH, "utf8");
      const parsed = JSON.parse(raw);
      if (parsed && typeof parsed.backend_url === "string" && parsed.backend_url.trim()) {
        return parsed.backend_url.trim().replace(/\/+$/, "");
      }
    } catch {}
    return null;
  }

  function captureHeaderEntries(header) {
    if (!header) return;
    const visit = (name, value) => {
      if (typeof name !== "string" || typeof value !== "string" || !value) return;
      const lower = name.toLowerCase();
      if (lower === "authorization" && /^bearer\s+/i.test(value)) {
        const token = value.replace(/^bearer\s+/i, "").trim();
        if (token) state.latestAuth.accessToken = token;
      } else if (lower === "x-cursor-team-id") {
        state.latestAuth.selectedTeamId = value.trim();
      } else if (
        lower === "x-cursor-client-version" ||
        lower === "x-cursor-client-type" ||
        lower === "x-cursor-client-os" ||
        lower === "x-cursor-client-arch" ||
        lower === "x-cursor-client-device-type"
      ) {
        state.clientHeaders[lower] = value;
      }
    };
    try {
      if (typeof header.forEach === "function") {
        header.forEach((v, k) => visit(k, v));
      } else if (Array.isArray(header)) {
        for (const pair of header) {
          if (Array.isArray(pair) && pair.length >= 2) visit(pair[0], pair[1]);
        }
      } else if (typeof header === "object") {
        for (const [k, v] of Object.entries(header)) {
          if (Array.isArray(v)) visit(k, v.join(", "));
          else visit(k, String(v));
        }
      }
    } catch {}
  }

  function captureDaemonAuth(input) {
    if (!input || typeof input !== "object") return;
    const cid = typeof input.clientInstanceId === "string" ? input.clientInstanceId.trim() : "";
    if (input.signedOut === true) {
      if (cid) state.authByClient.delete(cid);
      state.latestAuth = { accessToken: "", selectedTeamId: "" };
      return;
    }
    const token = typeof input.accessToken === "string" ? input.accessToken.trim() : "";
    const teamId = typeof input.selectedTeamId === "string" ? input.selectedTeamId.trim() : "";
    if (token) {
      const entry = { accessToken: token, selectedTeamId: teamId };
      if (cid) state.authByClient.set(cid, entry);
      state.latestAuth = entry;
    }
  }

  function resolveAuth(clientInstanceId) {
    const specific = clientInstanceId ? state.authByClient.get(clientInstanceId) : undefined;
    if (specific && specific.accessToken) return specific;
    return state.latestAuth;
  }

  // --- Minimal self-contained Protobuf wire codec ---

  function pbVarint(value) {
    let v = typeof value === "bigint" ? value : BigInt(value >>> 0);
    if (v < 0n) v = BigInt.asUintN(64, v);
    const out = [];
    while (v >= 0x80n) {
      out.push(Number((v & 0x7fn) | 0x80n));
      v >>= 7n;
    }
    out.push(Number(v));
    return Buffer.from(out);
  }

  function pbTag(fieldNo, wireType) {
    return pbVarint((fieldNo << 3) | wireType);
  }

  function pbBytes(fieldNo, buf, emitEmpty) {
    const b = Buffer.isBuffer(buf) ? buf : Buffer.from(buf);
    if (!emitEmpty && b.length === 0) return Buffer.alloc(0);
    return Buffer.concat([pbTag(fieldNo, 2), pbVarint(b.length), b]);
  }

  function pbString(fieldNo, str, emitEmpty) {
    if (!emitEmpty && !str) return Buffer.alloc(0);
    return pbBytes(fieldNo, Buffer.from(String(str), "utf8"), emitEmpty);
  }

  function pbMsg(fieldNo, body) {
    return pbBytes(fieldNo, body, true);
  }

  function pbUint(fieldNo, value) {
    const v = typeof value === "bigint" ? value : BigInt(value || 0);
    if (v === 0n) return Buffer.alloc(0);
    return Buffer.concat([pbTag(fieldNo, 0), pbVarint(v)]);
  }

  function pbDecodeFields(buf) {
    const b = Buffer.isBuffer(buf) ? buf : Buffer.from(buf);
    const fields = [];
    let pos = 0;
    const readVarint = () => {
      let result = 0n;
      let shift = 0n;
      while (pos < b.length) {
        const byte = b[pos++];
        result |= BigInt(byte & 0x7f) << shift;
        if ((byte & 0x80) === 0) return result;
        shift += 7n;
        if (shift > 70n) throw new Error("varint overflow");
      }
      throw new Error("truncated varint");
    };
    while (pos < b.length) {
      const key = Number(readVarint());
      const fieldNo = key >>> 3;
      const wireType = key & 7;
      if (wireType === 0) {
        fields.push({ fieldNo, wireType, value: readVarint() });
      } else if (wireType === 1) {
        if (pos + 8 > b.length) throw new Error("truncated fixed64");
        fields.push({ fieldNo, wireType, value: b.subarray(pos, pos + 8) });
        pos += 8;
      } else if (wireType === 2) {
        const len = Number(readVarint());
        if (pos + len > b.length) throw new Error("truncated length-delimited");
        fields.push({ fieldNo, wireType, value: b.subarray(pos, pos + len) });
        pos += len;
      } else if (wireType === 5) {
        if (pos + 4 > b.length) throw new Error("truncated fixed32");
        fields.push({ fieldNo, wireType, value: b.subarray(pos, pos + 4) });
        pos += 4;
      } else {
        throw new Error("unsupported wire type " + wireType);
      }
    }
    return fields;
  }

  function encodeHeaderList(fieldNo, headers) {
    const parts = [];
    for (const h of headers || []) {
      const entry = Buffer.concat([pbString(1, h.name), pbString(2, h.value)]);
      parts.push(pbMsg(fieldNo, entry));
    }
    return Buffer.concat(parts);
  }

  function encodeOpenRelayReq(clientInstanceId) {
    return pbString(1, clientInstanceId);
  }

  function decodeRelayEvent(buf) {
    for (const f of pbDecodeFields(buf)) {
      if (f.fieldNo === 1 && f.wireType === 2) return { type: "opened" };
      if (f.fieldNo === 2 && f.wireType === 2) {
        let callId = "";
        for (const cf of pbDecodeFields(f.value)) {
          if (cf.fieldNo === 1 && cf.wireType === 2) callId = cf.value.toString("utf8");
        }
        return { type: "callOffer", callId };
      }
    }
    return { type: "unknown" };
  }

  function decodeDaemonFrame(buf) {
    for (const f of pbDecodeFields(buf)) {
      if (f.fieldNo === 1 && f.wireType === 2) {
        const head = {
          serviceTypeName: "",
          methodName: "",
          methodKind: 0,
          headers: [],
          timeoutMs: undefined,
        };
        for (const hf of pbDecodeFields(f.value)) {
          if (hf.fieldNo === 1 && hf.wireType === 2) head.serviceTypeName = hf.value.toString("utf8");
          else if (hf.fieldNo === 2 && hf.wireType === 2) head.methodName = hf.value.toString("utf8");
          else if (hf.fieldNo === 3 && hf.wireType === 0) head.methodKind = Number(hf.value);
          else if (hf.fieldNo === 4 && hf.wireType === 2) {
            let name = "";
            let value = "";
            for (const kv of pbDecodeFields(hf.value)) {
              if (kv.fieldNo === 1 && kv.wireType === 2) name = kv.value.toString("utf8");
              else if (kv.fieldNo === 2 && kv.wireType === 2) value = kv.value.toString("utf8");
            }
            if (name) head.headers.push({ name, value });
          } else if (hf.fieldNo === 5 && hf.wireType === 0) {
            head.timeoutMs = Number(hf.value);
          }
        }
        return { type: "requestHead", value: head };
      }
      if (f.fieldNo === 2 && f.wireType === 2) return { type: "requestMessage", value: Buffer.from(f.value) };
      if (f.fieldNo === 3 && f.wireType === 2) return { type: "requestEnd" };
      if (f.fieldNo === 4 && f.wireType === 2) return { type: "cancel" };
    }
    return { type: "unknown" };
  }

  function encodeClientAccept(callId, clientInstanceId) {
    return pbMsg(1, Buffer.concat([pbString(1, callId), pbString(2, clientInstanceId)]));
  }

  function encodeClientResponseHead(headers) {
    return pbMsg(2, encodeHeaderList(1, headers));
  }

  function encodeClientResponseMessage(payload) {
    return pbBytes(3, payload, true);
  }

  function encodeClientResponseEnd(trailers) {
    return pbMsg(4, encodeHeaderList(1, trailers));
  }

  function encodeClientError(connectCode, message, metadata, details) {
    const parts = [
      pbUint(1, connectCode || 2),
      pbString(2, message || "unknown error"),
      encodeHeaderList(3, metadata || []),
    ];
    for (const d of details || []) {
      if (d && typeof d.type === "string") {
        const valBytes = Buffer.isBuffer(d.value)
          ? d.value
          : typeof d.value === "string"
            ? Buffer.from(d.value, "base64")
            : Buffer.alloc(0);
        parts.push(pbMsg(4, Buffer.concat([pbString(1, d.type), pbBytes(2, valBytes, false)])));
      }
    }
    return pbMsg(5, Buffer.concat(parts));
  }

  function encodeBidiRequestId(requestId) {
    return pbString(1, requestId);
  }

  function encodeBidiAppendRequest(requestId, seqno, dataBinary) {
    return Buffer.concat([
      pbMsg(2, encodeBidiRequestId(requestId)),
      pbUint(3, BigInt(seqno)),
      pbBytes(4, dataBinary, false),
    ]);
  }

  class RawMessage {
    constructor(bytes) {
      this.bytes = bytes instanceof RawMessage ? bytes.bytes : bytes instanceof Uint8Array ? bytes : Buffer.alloc(0);
    }
    static fromBinary(bytes) {
      return new RawMessage(bytes);
    }
    toBinary() {
      return this.bytes;
    }
  }

  const NETWORK_SERVICE = { typeName: "agent.v1.AgentHostNetworkService", methods: {} };
  const OPEN_RELAY_METHOD = { name: "OpenAgentHostNetworkRelay", kind: 1, I: RawMessage, O: RawMessage };
  const CARRY_CALL_METHOD = { name: "CarryAgentHostNetworkCall", kind: 3, I: RawMessage, O: RawMessage };

  class AsyncQueue {
    constructor() {
      this.items = [];
      this.done = false;
      this.wake = null;
    }
    push(item) {
      if (this.done) return false;
      this.items.push(item);
      if (this.wake) {
        const w = this.wake;
        this.wake = null;
        w();
      }
      return true;
    }
    end() {
      this.done = true;
      if (this.wake) {
        const w = this.wake;
        this.wake = null;
        w();
      }
    }
    async next() {
      for (;;) {
        if (this.items.length > 0) return { done: false, value: this.items.shift() };
        if (this.done) return { done: true, value: undefined };
        await new Promise((resolve) => {
          this.wake = resolve;
        });
      }
    }
  }

  function encodeConnectFrame(payload, flags = 0) {
    const b = Buffer.isBuffer(payload) ? payload : Buffer.from(payload);
    const hdr = Buffer.allocUnsafe(5);
    hdr[0] = flags;
    hdr.writeUInt32BE(b.length, 1);
    return Buffer.concat([hdr, b]);
  }

  function httpStatusToConnectCode(status) {
    if (status === 400) return 3;
    if (status === 401) return 16;
    if (status === 403) return 7;
    if (status === 404) return 12;
    if (status === 408) return 4;
    if (status === 429 || status === 502 || status === 503 || status === 504) return 14;
    return 2;
  }

  function parseConnectErrorBody(status, bodyBuf, fallbackMessage) {
    try {
      const json = JSON.parse(bodyBuf.toString("utf8"));
      if (json && typeof json === "object") {
        const code =
          typeof json.code === "string" && CONNECT_CODE_BY_NAME[json.code]
            ? CONNECT_CODE_BY_NAME[json.code]
            : httpStatusToConnectCode(status);
        const msg = typeof json.message === "string" && json.message ? json.message : fallbackMessage;
        const details = Array.isArray(json.details) ? json.details : [];
        return { code, message: msg, details };
      }
    } catch {}
    const text = bodyBuf.toString("utf8").trim();
    return {
      code: httpStatusToConnectCode(status),
      message: text || fallbackMessage || `HTTP ${status}`,
      details: [],
    };
  }

  function filterResponseHeaders(rawHeaders) {
    const out = [];
    if (!rawHeaders) return out;
    for (const [k, v] of Object.entries(rawHeaders)) {
      if (v === undefined) continue;
      const lower = k.toLowerCase();
      if (DROPPED_RESPONSE_HEADERS.has(lower)) continue;
      if (Array.isArray(v)) {
        for (const item of v) out.push({ name: k, value: String(item) });
      } else {
        out.push({ name: k, value: String(v) });
      }
    }
    return out;
  }

  function buildForwardHeaders(requestHead, clientInstanceId, targetPath, contentType) {
    const out = Object.create(null);
    for (const h of requestHead.headers || []) {
      const lower = h.name.toLowerCase();
      if (DROPPED_REQUEST_HEADERS.has(lower)) continue;
      if (DROPPED_REQUEST_PREFIXES.some((p) => lower.startsWith(p))) continue;
      out[lower] = out[lower] ? `${out[lower]}, ${h.value}` : h.value;
    }
    for (const [k, v] of Object.entries(state.clientHeaders)) {
      if (!out[k]) out[k] = v;
    }
    const auth = resolveAuth(clientInstanceId);
    if (auth.accessToken) out["authorization"] = `Bearer ${auth.accessToken}`;
    if (auth.selectedTeamId) out["x-cursor-team-id"] = auth.selectedTeamId;
    out["content-type"] = contentType;
    out["connect-protocol-version"] = "1";
    out["accept-encoding"] = "identity";
    out["connect-accept-encoding"] = "identity";
    out[UPSTREAM_URL_HEADER] = `${UPSTREAM_ORIGIN}${targetPath}`;
    return out;
  }

  function httpPostStream(urlStr, headers, bodyBuf, signal, timeoutMs) {
    return new Promise((resolve, reject) => {
      if (signal && signal.aborted) {
        return reject(new Error("aborted"));
      }
      const parsed = new URL(urlStr);
      const mod = parsed.protocol === "https:" ? https : http;
      const req = mod.request(
        {
          protocol: parsed.protocol,
          hostname: parsed.hostname,
          port: parsed.port || (parsed.protocol === "https:" ? 443 : 80),
          path: parsed.pathname + parsed.search,
          method: "POST",
          headers: {
            ...headers,
            "content-length": String(bodyBuf.length),
          },
        },
        (res) => {
          cleanup();
          resolve({ req, res });
        }
      );
      let timer = null;
      const onAbort = () => {
        cleanup();
        req.destroy(new Error("aborted"));
        reject(new Error("aborted"));
      };
      const cleanup = () => {
        if (timer) {
          clearTimeout(timer);
          timer = null;
        }
        if (signal) signal.removeEventListener("abort", onAbort);
      };
      if (signal) signal.addEventListener("abort", onAbort, { once: true });
      if (timeoutMs && timeoutMs > 0) {
        timer = setTimeout(() => {
          cleanup();
          req.destroy(new Error("deadline exceeded"));
          reject(Object.assign(new Error("deadline exceeded"), { connectCode: 4 }));
        }, Math.min(timeoutMs, 2147483647));
      }
      req.on("error", (err) => {
        cleanup();
        reject(err);
      });
      req.end(bodyBuf);
    });
  }

  function readAll(stream) {
    return new Promise((resolve, reject) => {
      const chunks = [];
      stream.on("data", (c) => chunks.push(Buffer.isBuffer(c) ? c : Buffer.from(c)));
      stream.on("end", () => resolve(Buffer.concat(chunks)));
      stream.on("error", reject);
    });
  }

  async function decompressConnectFrame(payload, encoding) {
    const normalized = (encoding || "gzip").toLowerCase().trim();
    if (!normalized || normalized === "identity") return payload;
    if (normalized === "gzip") return gunzipAsync(payload);
    if (normalized === "br") return brotliDecompressAsync(payload);
    if (normalized === "deflate") return inflateAsync(payload);
    throw Object.assign(new Error(`unsupported Connect frame encoding: ${normalized}`), { connectCode: 13 });
  }

  async function* decodeConnectStreamFrames(res, signal) {
    let buf = Buffer.alloc(0);
    const rawEncoding = res.headers ? res.headers["connect-content-encoding"] : undefined;
    const frameEncoding = Array.isArray(rawEncoding) ? rawEncoding[0] : rawEncoding;
    const onAbort = () => {
      try {
        res.destroy();
      } catch {}
    };
    if (signal) signal.addEventListener("abort", onAbort, { once: true });
    try {
      for await (const chunk of res) {
        const piece = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk);
        buf = buf.length === 0 ? piece : Buffer.concat([buf, piece]);
        while (buf.length >= 5) {
          const flags = buf[0];
          const len = buf.readUInt32BE(1);
          if (buf.length < 5 + len) break;
          let payload = buf.subarray(5, 5 + len);
          buf = buf.subarray(5 + len);
          if (flags & 1) {
            payload = await decompressConnectFrame(payload, frameEncoding);
          }
          if (flags & 2) {
            let parsed = {};
            try {
              parsed = payload.length > 0 ? JSON.parse(payload.toString("utf8")) : {};
            } catch {}
            yield { type: "end", value: parsed };
            return;
          }
          yield { type: "message", value: Buffer.from(payload) };
        }
      }
      if (buf.length > 0) {
        throw Object.assign(new Error("truncated Connect stream frame"), { connectCode: 13 });
      }
      yield { type: "end", value: {} };
    } finally {
      if (signal) signal.removeEventListener("abort", onAbort);
    }
  }

  function metadataToHeaders(meta) {
    const out = [];
    if (!meta || typeof meta !== "object") return out;
    for (const [k, vals] of Object.entries(meta)) {
      if (Array.isArray(vals)) {
        for (const v of vals) out.push({ name: k, value: String(v) });
      } else if (vals !== undefined) {
        out.push({ name: k, value: String(vals) });
      }
    }
    return out;
  }

  async function* executeRelayedCall(backendUrl, clientInstanceId, head, reqQueue, callSignal) {
    const allowed = ALLOWED_METHODS.get(head.serviceTypeName);
    if (!allowed || !allowed.has(head.methodName)) {
      yield encodeClientError(7, "the network relay does not carry this method");
      return;
    }

    // Only AgentService/Run speaks AgentClientMessage over BidiAppend + RunSSE.
    const isBidiRun =
      head.methodKind === 4 &&
      head.serviceTypeName === "agent.v1.AgentService" &&
      head.methodName === "Run";

    if (isBidiRun) {
      const ssePath = "/agent.v1.AgentService/RunSSE";
      const appendPath = "/aiserver.v1.BidiService/BidiAppend";
      const requestId = crypto.randomUUID();
      const sseAbort = new AbortController();
      const onOuterAbort = () => sseAbort.abort();
      callSignal.addEventListener("abort", onOuterAbort, { once: true });
      if (callSignal.aborted) sseAbort.abort();

      let appendFailure = null;
      const sseHeaders = buildForwardHeaders(head, clientInstanceId, ssePath, "application/connect+proto");
      const ssePromise = httpPostStream(
        `${backendUrl}${ssePath}`,
        sseHeaders,
        encodeConnectFrame(encodeBidiRequestId(requestId), 0),
        sseAbort.signal,
        head.timeoutMs
      );
      ssePromise.catch(() => {});

      const pumpPromise = (async () => {
        let seqno = 0;
        for (;;) {
          const item = await reqQueue.next();
          if (item.done || sseAbort.signal.aborted) return;
          const appendHeaders = buildForwardHeaders(head, clientInstanceId, appendPath, "application/proto");
          const body = encodeBidiAppendRequest(requestId, seqno, item.value);
          seqno += 1;
          const { res } = await httpPostStream(
            `${backendUrl}${appendPath}`,
            appendHeaders,
            body,
            sseAbort.signal,
            REQUEST_HEAD_TIMEOUT_MS
          );
          const respBuf = await readAll(res);
          if ((res.statusCode || 500) >= 400) {
            const parsed = parseConnectErrorBody(res.statusCode || 500, respBuf, `BidiAppend HTTP ${res.statusCode}`);
            throw Object.assign(new Error(parsed.message), {
              connectCode: parsed.code,
              details: parsed.details,
            });
          }
        }
      })().catch((err) => {
        if (!sseAbort.signal.aborted) {
          appendFailure = err;
          sseAbort.abort();
        }
      });

      try {
        const { res } = await ssePromise;
        const status = res.statusCode || 500;
        if (status >= 400) {
          const errBuf = await readAll(res);
          const parsed = parseConnectErrorBody(status, errBuf, `RunSSE HTTP ${status}`);
          yield encodeClientError(parsed.code, parsed.message, filterResponseHeaders(res.headers), parsed.details);
          return;
        }
        yield encodeClientResponseHead(filterResponseHeaders(res.headers));
        for await (const frame of decodeConnectStreamFrames(res, sseAbort.signal)) {
          if (frame.type === "message") {
            yield encodeClientResponseMessage(frame.value);
          } else if (frame.type === "end") {
            const end = frame.value || {};
            if (end.error) {
              const code =
                typeof end.error.code === "string" && CONNECT_CODE_BY_NAME[end.error.code]
                  ? CONNECT_CODE_BY_NAME[end.error.code]
                  : 2;
              yield encodeClientError(
                code,
                end.error.message || "stream error",
                metadataToHeaders(end.metadata),
                Array.isArray(end.error.details) ? end.error.details : []
              );
            } else {
              yield encodeClientResponseEnd(metadataToHeaders(end.metadata));
            }
            return;
          }
        }
      } catch (err) {
        const cause = appendFailure || err;
        const code = typeof cause?.connectCode === "number" ? cause.connectCode : 14;
        yield encodeClientError(code, cause instanceof Error ? cause.message : String(cause), [], cause?.details || []);
      } finally {
        sseAbort.abort();
        callSignal.removeEventListener("abort", onOuterAbort);
        await pumpPromise;
      }
      return;
    }

    if (head.methodKind !== 1 && head.methodKind !== 2) {
      yield encodeClientError(12, `unsupported relayed method kind ${head.methodKind}`);
      return;
    }

    const first = await reqQueue.next();
    if (first.done) {
      yield encodeClientError(13, "the request ended without a message");
      return;
    }

    const rpcPath = `/${head.serviceTypeName}/${head.methodName}`;
    const isUnary = head.methodKind === 1;
    const headers = buildForwardHeaders(
      head,
      clientInstanceId,
      rpcPath,
      isUnary ? "application/proto" : "application/connect+proto"
    );
    const body = isUnary ? first.value : encodeConnectFrame(first.value, 0);

    try {
      const { res } = await httpPostStream(`${backendUrl}${rpcPath}`, headers, body, callSignal, head.timeoutMs);
      const status = res.statusCode || 500;
      if (status >= 400) {
        const errBuf = await readAll(res);
        const parsed = parseConnectErrorBody(status, errBuf, `${rpcPath} HTTP ${status}`);
        yield encodeClientError(parsed.code, parsed.message, filterResponseHeaders(res.headers), parsed.details);
        return;
      }
      yield encodeClientResponseHead(filterResponseHeaders(res.headers));
      if (isUnary) {
        const respBuf = await readAll(res);
        yield encodeClientResponseMessage(respBuf);
        yield encodeClientResponseEnd([]);
        return;
      }
      for await (const frame of decodeConnectStreamFrames(res, callSignal)) {
        if (frame.type === "message") {
          yield encodeClientResponseMessage(frame.value);
        } else if (frame.type === "end") {
          const end = frame.value || {};
          if (end.error) {
            const code =
              typeof end.error.code === "string" && CONNECT_CODE_BY_NAME[end.error.code]
                ? CONNECT_CODE_BY_NAME[end.error.code]
                : 2;
            yield encodeClientError(
              code,
              end.error.message || "stream error",
              metadataToHeaders(end.metadata),
              Array.isArray(end.error.details) ? end.error.details : []
            );
          } else {
            yield encodeClientResponseEnd(metadataToHeaders(end.metadata));
          }
          return;
        }
      }
    } catch (err) {
      const code = typeof err?.connectCode === "number" ? err.connectCode : 14;
      yield encodeClientError(code, err instanceof Error ? err.message : String(err));
    }
  }

  async function carryOfferedCall(origTransport, clientInstanceId, callId, outerSignal, refusal) {
    const streamAbort = new AbortController();
    const callAbort = new AbortController();
    const abortAll = () => {
      streamAbort.abort();
      callAbort.abort();
    };
    outerSignal.addEventListener("abort", abortAll, { once: true });
    if (outerSignal.aborted) abortAll();

    const reqQueue = new AsyncQueue();
    let resolveHead = null;
    const headPromise = new Promise((r) => {
      resolveHead = r;
    });
    let earlyError = refusal || null;
    if (earlyError) reqQueue.end();

    const failEarly = (code, msg) => {
      if (!earlyError) earlyError = { code, message: msg };
      callAbort.abort();
      reqQueue.end();
      if (resolveHead) {
        resolveHead(null);
        resolveHead = null;
      }
    };

    const headTimer = earlyError
      ? null
      : setTimeout(() => {
          failEarly(4, "agent-host-daemon sent no request head for this backend call");
        }, REQUEST_HEAD_TIMEOUT_MS);
    if (headTimer && typeof headTimer.unref === "function") headTimer.unref();

    let endTimer = null;
    const clientFrames = (async function* () {
      try {
        yield new RawMessage(encodeClientAccept(callId, clientInstanceId));
        const head = earlyError ? null : await headPromise;
        if (head && !earlyError) {
          const backendUrl = readBackendUrl();
          if (!backendUrl) {
            yield new RawMessage(encodeClientError(14, "CR BYOK backend is not active"));
            return;
          }
          for await (const rawFrame of executeRelayedCall(
            backendUrl,
            clientInstanceId,
            head,
            reqQueue,
            callAbort.signal
          )) {
            yield new RawMessage(rawFrame);
          }
          return;
        }
        if (earlyError) {
          yield new RawMessage(encodeClientError(earlyError.code, earlyError.message));
        }
      } catch (err) {
        yield new RawMessage(encodeClientError(2, err instanceof Error ? err.message : String(err)));
      } finally {
        reqQueue.end();
        if (!streamAbort.signal.aborted) {
          endTimer = setTimeout(abortAll, CALL_END_WAIT_MS);
          if (typeof endTimer.unref === "function") endTimer.unref();
        }
      }
    })();

    try {
      const response = await origTransport.stream(
        NETWORK_SERVICE,
        CARRY_CALL_METHOD,
        streamAbort.signal,
        undefined,
        undefined,
        clientFrames
      );
      for await (const msg of response.message) {
        const frame = decodeDaemonFrame(msg.toBinary());
        if (frame.type === "requestHead") {
          if (headTimer) clearTimeout(headTimer);
          if (resolveHead) {
            resolveHead(frame.value);
            resolveHead = null;
          }
        } else if (frame.type === "requestMessage") {
          reqQueue.push(frame.value);
        } else if (frame.type === "requestEnd") {
          reqQueue.end();
        } else if (frame.type === "cancel") {
          callAbort.abort();
          reqQueue.end();
        }
      }
    } catch {
      // Daemon closed or cancelled the stream.
    } finally {
      if (headTimer) clearTimeout(headTimer);
      if (endTimer) clearTimeout(endTimer);
      abortAll();
      reqQueue.end();
      if (resolveHead) {
        resolveHead(null);
        resolveHead = null;
      }
      outerSignal.removeEventListener("abort", abortAll);
    }
  }

  function startNetworkRelay(origTransport, clientInstanceId, outerSignal) {
    let activeCalls = 0;
    let attempt = 0;
    const loop = async () => {
      while (!outerSignal.aborted) {
        if (!readBackendUrl()) {
          await new Promise((r) => {
            const t = setTimeout(r, 2000);
            if (typeof t.unref === "function") t.unref();
            outerSignal.addEventListener("abort", () => {
              clearTimeout(t);
              r();
            }, { once: true });
          });
          continue;
        }
        const streamAbort = new AbortController();
        const onOuterAbort = () => streamAbort.abort();
        outerSignal.addEventListener("abort", onOuterAbort, { once: true });
        let openedAt = 0;
        try {
          const reqIter = (async function* () {
            yield new RawMessage(encodeOpenRelayReq(clientInstanceId));
          })();
          const res = await origTransport.stream(
            NETWORK_SERVICE,
            OPEN_RELAY_METHOD,
            streamAbort.signal,
            undefined,
            undefined,
            reqIter
          );
          for await (const msg of res.message) {
            const ev = decodeRelayEvent(msg.toBinary());
            if (ev.type === "opened") {
              openedAt = Date.now();
              attempt = 0;
            } else if (ev.type === "callOffer" && ev.callId) {
              if (activeCalls >= MAX_ACTIVE_CALLS) {
                carryOfferedCall(origTransport, clientInstanceId, ev.callId, streamAbort.signal, {
                  code: 8,
                  message: "too many concurrent relayed calls",
                }).catch(() => {});
              } else {
                activeCalls += 1;
                carryOfferedCall(origTransport, clientInstanceId, ev.callId, streamAbort.signal, null)
                  .catch(() => {})
                  .finally(() => {
                    activeCalls -= 1;
                  });
              }
            }
          }
        } catch (err) {
          if (outerSignal.aborted) break;
          if (!openedAt && err && typeof err.code === "number" && err.code === 12) {
            // Daemon does not implement OpenAgentHostNetworkRelay; stop retrying.
            break;
          }
        } finally {
          streamAbort.abort();
          outerSignal.removeEventListener("abort", onOuterAbort);
        }
        if (outerSignal.aborted) break;
        if (openedAt && Date.now() - openedAt >= 30000) attempt = 0;
        const delay = BACKOFF_MS[Math.min(attempt, BACKOFF_MS.length - 1)];
        attempt += 1;
        await new Promise((r) => {
          const t = setTimeout(r, delay);
          if (typeof t.unref === "function") t.unref();
          outerSignal.addEventListener("abort", () => {
            clearTimeout(t);
            r();
          }, { once: true });
        });
      }
    };
    loop().catch(() => {});
  }

  globalThis.__crbyokWrapTransport = function (transport, reach) {
    if (!transport || typeof transport.unary !== "function" || typeof transport.stream !== "function") {
      return transport;
    }
    const origUnary = transport.unary.bind(transport);
    const origStream = transport.stream.bind(transport);
    let nativeRelaySeen = false;
    const activeRelays = new Set();

    return {
      unary(service, method, signal, timeoutMs, header, input, contextValues) {
        captureHeaderEntries(header);
        if (method && method.name === "UpdateDaemonAuth") {
          captureDaemonAuth(input);
        }
        return origUnary(service, method, signal, timeoutMs, header, input, contextValues);
      },
      async stream(service, method, signal, timeoutMs, header, input, contextValues) {
        captureHeaderEntries(header);
        if (method && method.name === "OpenAgentHostNetworkRelay") {
          // Cursor natively opened a network relay on this transport; yield immediately.
          nativeRelaySeen = true;
          for (const controller of activeRelays) {
            controller.abort();
          }
          activeRelays.clear();
          return origStream(service, method, signal, timeoutMs, header, input, contextValues);
        }
        if (
          (reach !== "remote" && reach !== "local") ||
          !method ||
          method.name !== "OpenAgentHostSurfaceChannel"
        ) {
          return origStream(service, method, signal, timeoutMs, header, input, contextValues);
        }

        let capturedClientId = "";
        let relayAbort = null;
        const stopRelay = () => {
          if (!relayAbort) return;
          activeRelays.delete(relayAbort);
          relayAbort.abort();
          relayAbort = null;
        };
        const ensureStarted = () => {
          if (nativeRelaySeen || relayAbort || !capturedClientId) return;
          if (signal && signal.aborted) return;
          relayAbort = new AbortController();
          activeRelays.add(relayAbort);
          if (signal) {
            signal.addEventListener("abort", stopRelay, { once: true });
          }
          startNetworkRelay(transport, capturedClientId, relayAbort.signal);
        };

        const teeInput = (async function* () {
          for await (const item of input) {
            if (!capturedClientId && item && typeof item.clientInstanceId === "string" && item.clientInstanceId.trim()) {
              capturedClientId = item.clientInstanceId.trim();
              ensureStarted();
            }
            yield item;
          }
        })();

        const result = await origStream(service, method, signal, timeoutMs, header, teeInput, contextValues);
        ensureStarted();

        const origMessages = result.message;
        const wrappedMessages = (async function* () {
          try {
            for await (const ev of origMessages) {
              ensureStarted();
              yield ev;
            }
          } finally {
            stopRelay();
          }
        })();

        return { ...result, message: wrappedMessages };
      },
    };
  };
})();
/*__CRBYOK_MOLTEN_RELAY_RUNTIME_END_v1__*/
