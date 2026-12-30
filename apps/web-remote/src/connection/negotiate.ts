import { Direct } from "./rtc";
import { handshakeFrames, type NoiseConnection } from "./noise";
import { decode, encode } from "./protocol";
import { watchPageLifecycle } from "./lifecycle";

type Context = { id: string; policy: number; attempt: string };
export async function negotiate(
  control: NoiseConnection,
  context: Context,
  privateKey: Uint8Array,
  peer: Uint8Array,
  prologue: Uint8Array,
  signal: AbortSignal,
) {
  let rx = 0,
    tx = 0;
  const started = performance.now();
  const left = () =>
    Math.max(1, Math.floor(4000 + started - performance.now()));
  function send(kind: string, value: string) {
    signal.throwIfAborted();
    control.send(encode({ ...context, v: 1, kind, value, seq: ++tx }));
  }
  async function read(wait = left()) {
    const frame = decode(await control.receive(wait)) as Context & {
      v: number;
      seq: number;
      kind: string;
      value: string;
    };
    if (
      !frame ||
      frame.id !== context.id ||
      frame.policy !== context.policy ||
      frame.attempt !== context.attempt ||
      frame.seq !== ++rx ||
      frame.v !== 1 ||
      typeof frame.value !== "string" ||
      frame.value.length > 32768
    )
      throw new Error("invalid");
    return frame;
  }
  let direct: Direct | undefined;
  let data: NoiseConnection | undefined;
  const stop = () => {
    direct?.close();
    control.close();
    data?.close();
  };
  const unwatch = watchPageLifecycle(stop);
  signal.addEventListener("abort", stop, { once: true });
  try {
    signal.throwIfAborted();
    const hello = await read();
    if (hello.kind !== "ready" || hello.value !== "49168")
      throw new Error("invalid");
    let offer: string | undefined;
    try {
      direct = new Direct();
      offer = await direct.offer();
    } catch (e) {
      if (e instanceof Error && e.message === "invalid") throw e;
    }
    if (offer && direct) {
      send("offer", offer);
      const answer = await read();
      if (answer.kind === "answer") {
        let open = false;
        try {
          await direct.open(answer.value, Math.max(1, left() - 750));
          open = left() > 450;
        } catch (e) {
          if (e instanceof Error && e.message === "invalid") throw e;
        }
        if (open) {
          data = await handshakeFrames(
            direct,
            privateKey,
            peer,
            prologue,
            signal,
            left(),
          );
          if (new TextDecoder().decode(await data.receive(left())) !== "ready")
            throw new Error("invalid");
        }
      } else if (answer.kind !== "abort" || answer.value !== "unavailable")
        throw new Error("invalid");
    }
    const route = data ? "direct" : "relay";
    if (!data) direct?.close();
    send("select", route);
    const ack = await read();
    if (ack.kind !== "selected" || ack.value !== route)
      throw new Error("invalid");
    if (!data || !direct) return control;
    const transport = direct;
    transport.renew();
    let sent = 0;
    const timer = setInterval(() => {
      if (sent) {
        stop();
        return;
      }
      try {
        sent = performance.now();
        send("alive", "");
      } catch {
        stop();
      }
    }, 4500);
    data.keepControl(control, () => clearInterval(timer));
    // Keep a read pending even between probes: a closed control socket revokes
    // the data channel immediately, without waiting for the next heartbeat.
    void (async () => {
      while (true) {
        const pong = await read(9900);
        if (!sent || pong.kind !== "alive" || pong.value !== "")
          throw new Error("invalid");
        transport.renew();
        sent = 0;
      }
    })().catch(stop);
    return data;
  } catch (e) {
    stop();
    throw e;
  } finally {
    unwatch();
    signal.removeEventListener("abort", stop);
  }
}
