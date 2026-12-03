/// Web Worker that formats JSON values off the main thread so large call
/// request/trace payloads never cause >50ms UI long tasks.
self.onmessage = (event: MessageEvent<{ id: number; value: unknown }>) => {
  const { id, value } = event.data;
  try {
    const formatted = typeof value === "string"
      ? value
      : JSON.stringify(value, null, 2);
    self.postMessage({ id, formatted });
  } catch (error) {
    self.postMessage({
      id,
      formatted: String(error instanceof Error ? error.message : error),
    });
  }
};
