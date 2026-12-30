// Native protocol v2 keeps u64. Reject unsupported integers before use in JS.
export function decodeWire(text: string): unknown {
  return JSON.parse(text, (_key, value: unknown) => {
    if (
      typeof value === "number" &&
      (!Number.isFinite(value) ||
        (Number.isInteger(value) && !Number.isSafeInteger(value)))
    ) {
      throw new Error("Unsafe wire number");
    }
    return value;
  });
}

// Only for the Web envelope. A gap retires the entire subscription, including
// late frames, until a new serial is opened from a complete snapshot.
export class ViewOrder {
  private next = 1;
  constructor(private readonly serial: number) {
    if (!Number.isSafeInteger(serial) || serial < 1)
      throw new Error("Invalid serial");
  }
  accept(serial: number, seq: number): boolean {
    if (serial !== this.serial) return false;
    if (
      !this.next ||
      !Number.isSafeInteger(seq) ||
      seq < 1 ||
      seq > this.next
    ) {
      this.next = 0;
      throw new Error("Session requires resynchronization");
    }
    if (seq < this.next) return false;
    this.next++;
    return true;
  }
}
