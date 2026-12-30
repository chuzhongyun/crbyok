import {authority} from "./authority";
import { expect, test } from "@playwright/test";
import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer as createTlsServer } from "node:tls";
import { connect as connectTcp } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { once } from "node:events";

const root = resolve(process.cwd(), "../..");
const smoke = process.env.WEB_RELAY_SMOKE === "1";
const relayBin = join(root, smoke ? "target/release/web-relay" : "target/debug/web-relay");
const peerBin = join(root, "target/debug/examples/noise_peer");


function frames(stream: Buffer): Buffer[] {
  let cursor = stream.indexOf("\r\n\r\n");
  if (cursor < 0) return [];
  cursor += 4;
  const result: Buffer[] = [];
  while (cursor + 2 <= stream.length) {
    const opcode = stream[cursor] & 15;
    const masked = (stream[cursor + 1] & 128) !== 0;
    let length = stream[cursor + 1] & 127;
    cursor += 2;
    if (length === 126) { if (cursor + 2 > stream.length) break; length = stream.readUInt16BE(cursor); cursor += 2; }
    else if (length === 127) { if (cursor + 8 > stream.length) break; length = Number(stream.readBigUInt64BE(cursor)); cursor += 8; }
    if (cursor + (masked ? 4 : 0) + length > stream.length) break;
    const mask = masked ? stream.subarray(cursor, cursor + 4) : undefined;
    if (masked) cursor += 4;
    const payload = Buffer.from(stream.subarray(cursor, cursor + length));
    cursor += length;
    if (mask) for (let i = 0; i < payload.length; i++) payload[i] ^= mask[i % 4];
    if (opcode === 2) result.push(payload);
  }
  return result;
}

test("browser and Rust exchange Noise-encrypted data through an isolated WSS relay", async ({ browser }) => {
  const temporary = mkdtempSync(join(tmpdir(), "crbyok-wss-"));
  const auth=await authority();
  let tickets=auth.issue();
  let relay: ChildProcess | undefined;
  let peer: ChildProcess | undefined;
  const observed: Array<{ fromClient: Buffer[]; fromServer: Buffer[] }> = [];
  let proxy: ReturnType<typeof createTlsServer> | undefined;
  try {
    const cert = join(temporary, "cert.pem");
    const key = join(temporary, "key.pem");
    execFileSync("openssl", ["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-subj", "/CN=127.0.0.1", "-addext", "subjectAltName=IP:127.0.0.1", "-addext", "basicConstraints=critical,CA:FALSE", "-keyout", key, "-out", cert], { stdio: "ignore" });
    let logs = "";
    async function startRelay() {
      const child = spawn(relayBin, [], { env: { ...process.env,...auth.env, WEB_RELAY_LOCAL_PROXY: "0", WEB_RELAY_PORT: "0", WEB_RELAY_ORIGIN: "http://127.0.0.1:4173" }, stdio: ["ignore", "pipe", "pipe"] });
      relay = child;
      const [line] = await once(child.stdout, "data") as [Buffer];
      logs += line.toString();
      child.stdout.on("data", chunk => { logs += chunk.toString(); });
      child.stderr.on("data", chunk => { logs += chunk.toString(); });
      const port = Number(line.toString().trim().split(":").pop());
      expect(port).toBeGreaterThan(0);
      if (smoke) execFileSync("bash", [join(root, "deploy/web-remote/scripts/healthcheck.sh")],
        { env: { ...process.env, WEB_RELAY_PORT: String(port) }, timeout: 5000 });
      return port;
    }
    async function stopRelay() {
      if (!relay || relay.exitCode !== null) return;
      const exit = once(relay, "exit");
      relay.kill("SIGTERM");
      expect((await exit)[0]).toBe(0);
    }
    let backendPort = await startRelay();
    proxy = createTlsServer({ cert: readFileSync(cert), key: readFileSync(key) }, (client) => {
      const upstream = connectTcp(backendPort, "127.0.0.1");
      const connection = { fromClient: [] as Buffer[], fromServer: [] as Buffer[] };
      observed.push(connection);
      client.on("data", (data: Buffer) => connection.fromClient.push(Buffer.from(data)));
      upstream.on("data", (data: Buffer) => connection.fromServer.push(Buffer.from(data)));
      client.on("error", () => upstream.destroy());
      upstream.on("error", () => client.destroy());
      client.pipe(upstream).pipe(client);
    });
    proxy.listen(0, "127.0.0.1");
    await once(proxy, "listening");
    const address = proxy.address();
    if (!address || typeof address === "string") throw new Error("missing TLS address");
    const context = await browser.newContext({ ignoreHTTPSErrors: true });
    const page = await context.newPage();
    await page.goto("/");
    const identity = await page.evaluate(async () => {
      const path = "/src/connection/generated/remote_crypto.js";
      const wasm = await import(/* @vite-ignore */ path);
      await wasm.default();
      return Array.from(wasm.generate_identity() as Uint8Array);
    });
    const [serverPrivate, serverPublic] = execFileSync(peerBin, ["identity"], { encoding: "utf8" }).trim().split(" ");
    const hex = (data: number[]) => Buffer.from(data).toString("hex");
    const url = `wss://127.0.0.1:${address.port}/v1/browser`;
    peer = spawn(peerBin, [url.replace("/browser", "/desktop"), cert, serverPrivate, hex(identity.slice(32))], { env:{...process.env,TEST_TICKET:tickets.desktop},stdio: ["ignore", "pipe", "pipe"] });
    const rejectedPeer = once(peer, "exit");
    const [firstRoute] = await once(peer.stdout!, "data") as [Buffer];
    const rejected = await page.evaluate(async ({ url, identity, route,ticket }) => {
      const connectionPath = "/src/connection/noise.ts";
      const { connectNoise } = await import(/* @vite-ignore */ connectionPath);
      try {
        await connectNoise(url, new Uint8Array(identity.slice(0, 32)), new Uint8Array(32), new TextEncoder().encode(route),{route,ticket});
        return false;
      } catch (error) { return error instanceof Error && error.message === "Peer identity mismatch"; }
    }, { url, ticket:tickets.browser,identity, route: firstRoute.toString().trim() });
    expect(rejected).toBe(true);
    expect((await rejectedPeer)[0]).not.toBe(0);
    const browserConnection = observed.find(connection => Buffer.concat(connection.fromClient).toString("latin1").includes("Mozilla"));
    expect(browserConnection).toBeDefined();
    expect(frames(Buffer.concat(browserConnection!.fromClient)).length).toBe(1);
    for (let attempt = 0; attempt < 2; attempt++) {
    tickets=auth.issue();
    peer = spawn(peerBin, [url.replace("/browser", "/desktop"), cert, serverPrivate, hex(identity.slice(32))], { env:{...process.env,TEST_TICKET:tickets.desktop},stdio: ["ignore", "pipe", "pipe"] });
    let peerError = "";
    peer.stderr!.on("data", chunk => { peerError += chunk.toString(); });
    const peerExit = once(peer, "exit");
    const [registered] = await once(peer.stdout!, "data") as [Buffer];
    const browserResult = page.evaluate(async ({ url, identity, serverPublic, route,ticket }) => {
      const path = "/src/connection/generated/remote_crypto.js";
      const wasm = await import(/* @vite-ignore */ path);
      await wasm.default();
      const fromHex = (s: string) => new Uint8Array(s.match(/../g)!.map(x => parseInt(x, 16)));
      const connectionPath = "/src/connection/noise.ts";
      const { connectNoise } = await import(/* @vite-ignore */ connectionPath);
      const connection = await connectNoise(url, new Uint8Array(identity.slice(0, 32)), fromHex(serverPublic), new TextEncoder().encode(route),{route,ticket});
      connection.send(new TextEncoder().encode("browser synthetic request 8f79"));
      const response = new TextDecoder().decode(await connection.receive());
      const chunksPath = "/src/connection/chunks.ts";
      const { splitPayload } = await import(/* @vite-ignore */ chunksPath);
      const large = Uint8Array.from({ length: 100_007 }, (_, i) => i % 251);
      for (const chunk of splitPayload(large)) connection.send(chunk);
      const chunkResponse = new TextDecoder().decode(await connection.receive());
      connection.close();
      return { response, chunkResponse };
    }, { url, ticket:tickets.browser,identity, serverPublic, route: registered.toString().trim() });
    const result = await Promise.race([browserResult, peerExit.then(([code]) => { if (code !== 0) throw new Error(`test peer exited ${code}: ${peerError}`); return new Promise<never>(() => {}); })]);
    expect(result.response).toBe("rust synthetic response 1d26");
    expect(result.chunkResponse).toBe("chunk-ack");
    expect((await peerExit)[0]).toBe(0);
    if (smoke) {
      await expect.poll(async () => {
        const res = await fetch(`http://127.0.0.1:${backendPort}/metrics`, { headers: { Connection: "close" } });
        return res.text();
      }).toContain("web_relay_routes 0\nweb_relay_connections 0\n");
      await stopRelay();
      if (attempt === 0) backendPort = await startRelay();
    }
    }
    const decoded = observed.flatMap(connection => [frames(Buffer.concat(connection.fromClient)), frames(Buffer.concat(connection.fromServer))]).flat();
    expect(decoded.length).toBeGreaterThanOrEqual(10);
    for (const frame of decoded) {
      expect(frame.includes(Buffer.from("browser synthetic request 8f79"))).toBe(false);
      expect(frame.includes(Buffer.from("rust synthetic response 1d26"))).toBe(false);
    }
    expect(logs).not.toContain("browser synthetic request 8f79");
    expect(logs).not.toContain("rust synthetic response 1d26");
    expect(logs).not.toContain(firstRoute.toString().trim());
    await context.close();
  } finally {
    peer?.kill();
    relay?.kill();
    auth.close();
    proxy?.close();
    rmSync(temporary, { recursive: true, force: true });
  }
});
