/** A backgrounded or frozen page must establish and authorize a new connection. */
export function watchPageLifecycle(invalidate: () => void): () => void {
  let invalidated = false;
  const stop = () => {
    if (!invalidated) {
      invalidated = true;
      invalidate();
    }
  };
  const visibility = () => {
    if (document.visibilityState !== "visible") stop();
  };
  window.addEventListener("pagehide", stop);
  window.addEventListener("offline", stop);
  document.addEventListener("freeze", stop);
  document.addEventListener("resume", stop);
  document.addEventListener("visibilitychange", visibility);
  return () => {
    window.removeEventListener("pagehide", stop);
    window.removeEventListener("offline", stop);
    document.removeEventListener("freeze", stop);
    document.removeEventListener("resume", stop);
    document.removeEventListener("visibilitychange", visibility);
  };
}
