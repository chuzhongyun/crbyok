import { openRelay } from "./relay";
import { WAIT_MS, type Frames } from "./frames";
import { watchPageLifecycle } from "./lifecycle";
import initCrypto, { WebHandshake } from "./generated/remote_crypto";

type WasmTransport = {
  write(data: Uint8Array): Uint8Array;
  read(data: Uint8Array): Uint8Array;
  free(): void;
};

export class NoiseConnection {
  private closed = false;
  private detach?: () => void;
  get direct() {
    return !!this.detach;
  }
  keepControl(control: NoiseConnection, cleanup: () => void) {
    this.detach = () => {
      cleanup();
      control.close();
    };
  }
  private readonly unwatch: () => void;
  constructor(
    private readonly frames: Frames,
    private readonly transport: WasmTransport,
    readonly code: string,
  ) {
    this.unwatch = watchPageLifecycle(() => this.close());
  }
  writable() {
    return this.frames.writable();
  }
  send(payload: Uint8Array): void {
    if (this.closed) throw new Error("Noise connection closed");
    if (payload.length > 48 * 1024)
      throw new Error("Payload exceeds chunk limit");
    this.frames.send(this.transport.write(payload));
  }
  async receive(wait = WAIT_MS): Promise<Uint8Array> {
    try {
      const bytes = await this.frames.receive(wait);
      if (this.closed) throw new Error("closed");
      try {
        return this.transport.read(bytes);
      } catch {
        throw new Error("invalid");
      }
    } catch (error) {
      this.close();
      throw error;
    }
  }
  close(): void {
    if (!this.closed) {
      this.closed = true;
      this.detach?.();
      this.unwatch();
      this.frames.close();
      this.transport.free();
    }
  }
}

export async function connectNoise(
  url: string,
  privateKey: Uint8Array,
  expectedPeer: Uint8Array,
  prologue: Uint8Array,
  admission: { route: string; ticket: string },
  signal?: AbortSignal,
  verifying?: () => void,
): Promise<NoiseConnection> {
  if (document.visibilityState !== "visible")
    throw new Error("Page is not active");
  if (privateKey.length !== 32 || expectedPeer.length !== 32)
    throw new Error("Invalid Noise identity");
  const { route, ticket } = admission;
  if (
    !/^[a-f0-9]{64}$/.test(route) ||
    !/^[a-f0-9]{64}$/.test(ticket) ||
    !prologue.length
  )
    throw new Error("Invalid relay route");
  await initCrypto();
  signal?.throwIfAborted();
  const frames = await openRelay(url, route, ticket, signal);
  verifying?.();
  return handshakeFrames(frames, privateKey, expectedPeer, prologue, signal);
}
export async function handshakeFrames(
  frames: Frames,
  privateKey: Uint8Array,
  expectedPeer: Uint8Array,
  prologue: Uint8Array,
  signal?: AbortSignal,
  wait = WAIT_MS,
) {
  const abort = () => frames.close();
  signal?.addEventListener("abort", abort, { once: true });
  let handshake: WebHandshake | undefined;
  try {
    signal?.throwIfAborted();
    handshake = new WebHandshake(true, privateKey, prologue);
    if (!handshake) throw new Error("Noise initialization failed");
    frames.send(handshake.write(new Uint8Array()));
    const reply = await frames.receive(wait);
    try {
      handshake.read(reply);
    } catch {
      throw new Error("invalid");
    }
    const peer = handshake.peer();
    if (
      peer.length !== expectedPeer.length ||
      peer.some((byte, index) => byte !== expectedPeer[index])
    )
      throw new Error("Peer identity mismatch");
    frames.send(handshake.write(new Uint8Array()));
    const code = handshake.verification_code();
    const transport = handshake.finish(expectedPeer);
    if (document.visibilityState !== "visible") {
      transport.free();
      throw new Error("Page is not active");
    }
    handshake.free();
    return new NoiseConnection(frames, transport, code);
  } catch (error) {
    handshake?.free();
    frames.close();
    throw error;
  } finally {
    signal?.removeEventListener("abort", abort);
  }
}
