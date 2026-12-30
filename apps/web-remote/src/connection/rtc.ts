import { BufferedFrames, MAX_FRAME, MAX_QUEUED_FRAMES } from "./frames";

// The answerer is ICE-lite, so it never has to contact user-supplied candidates.
// A complete encrypted frame must fit in a single negotiated SCTP message.
export class Direct extends BufferedFrames {
  private readonly pc = new RTCPeerConnection({
    iceServers: [],
    iceCandidatePoolSize: 0,
  });
  private readonly channel = this.pc.createDataChannel("crbyok", {
    ordered: true,
    protocol: "noise-v1",
  });
  private expires = Infinity;
  private expiresWall = Infinity;
  constructor() {
    super();
    const c = this.channel;
    c.binaryType = "arraybuffer";
    c.bufferedAmountLowThreshold = 2 * MAX_FRAME;
    c.onmessage = (e) => this.push(e.data);
    c.onclose = c.onerror = () => this.close();
    this.pc.ondatachannel = () => this.close();
    this.pc.ontrack = () => this.close();
    this.pc.onconnectionstatechange = () => {
      if (
        ["disconnected", "closed", "failed"].includes(this.pc.connectionState)
      )
        this.close();
    };
  }
  renew() {
    this.check();
    this.expires = performance.now() + 10000;
    this.expiresWall = Date.now() + 10000;
  }
  private check() {
    if (
      this.failure ||
      performance.now() >= this.expires ||
      Date.now() >= this.expiresWall
    ) {
      this.close();
      throw new Error("Inactive RTC path");
    }
  }
  protected terminate() {
    this.channel.close();
    this.pc.close();
  }
  async offer() {
    const offer = await this.pc.createOffer();
    await this.pc.setLocalDescription(offer);
    const sdp = offer.sdp;
    if (!sdp || sdp.length > 32768 || /^a=candidate:/m.test(sdp))
      throw new Error("invalid");
    return sdp;
  }
  async open(sdp: string, wait: number) {
    if (
      sdp.length > 32768 ||
      !/^a=ice-lite\r?$/m.test(sdp) ||
      sdp.match(/^m=/gm)?.length !== 1 ||
      !/^m=application /m.test(sdp) ||
      !/^a=fingerprint:/m.test(sdp)
    )
      throw new Error("invalid");
    const candidates = sdp
      .split(/\r?\n/)
      .filter((line) => line.startsWith("a=candidate:"));
    if (
      candidates.length !== 1 ||
      candidates[0].length > 2048 ||
      !/^a=candidate:\S+ 1 udp \d+ [\d.]+ \d+ typ host(?: |$)/i.test(
        candidates[0],
      )
    )
      throw new Error("invalid");
    await this.pc.setRemoteDescription({ type: "answer", sdp });
    if (this.channel.readyState !== "open") {
      await new Promise<void>((resolve, reject) => {
        const finish = (open: boolean) => {
          clearTimeout(timer);
          this.channel.removeEventListener("open", opened);
          this.channel.removeEventListener("close", failed);
          if (open) resolve();
          else reject(new Error("ICE unavailable"));
        };
        const opened = () => finish(true),
          failed = () => finish(false);
        const timer = setTimeout(failed, wait);
        this.channel.addEventListener("open", opened, { once: true });
        this.channel.addEventListener("close", failed, { once: true });
      });
    }
    if (!(this.pc.sctp && this.pc.sctp.maxMessageSize >= MAX_FRAME))
      throw new Error("SCTP message size");
  }
  get buffered() {
    return this.channel.bufferedAmount;
  }
  async writable() {
    this.check();
    if (this.buffered <= 4 * MAX_FRAME) return;
    await new Promise<void>((resolve, reject) => {
      const finish = (ok: boolean) => {
        clearTimeout(timer);
        this.channel.removeEventListener("bufferedamountlow", ready);
        this.channel.removeEventListener("close", closed);
        if (ok) resolve();
        else reject(new Error("Data channel stalled"));
      };
      const ready = () => finish(true),
        closed = () => finish(false);
      const timer = setTimeout(closed, 5000);
      this.channel.addEventListener("bufferedamountlow", ready, { once: true });
      this.channel.addEventListener("close", closed, { once: true });
    });
    this.check();
  }
  send(data: Uint8Array) {
    this.check();
    if (
      this.channel.readyState !== "open" ||
      !data.length ||
      data.length > MAX_FRAME ||
      this.buffered > MAX_QUEUED_FRAMES * MAX_FRAME
    )
      throw new Error("Invalid RTC frame");
    this.channel.send(new Uint8Array(data));
  }
  async receive(wait?: number) {
    const bytes = await super.receive(wait);
    this.check();
    return bytes;
  }
}
