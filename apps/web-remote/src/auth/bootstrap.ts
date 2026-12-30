// Only the short first-party cookie handshake takes a lock. Never lock the OTP form.
export async function prepare(staff: boolean) {
  const url = staff ? "/console/auth/prepare" : "/auth/prepare";
  const init = async () => {
    const send = async (receipt?: string) => {
      const response = await fetch(url, {
        method: "POST",
        headers: receipt ? { "X-Login-Receipt": receipt } : undefined,
        redirect: "error",
        cache: "no-store",
        signal: AbortSignal.timeout(10000),
      });
      if (response.status === 429) throw Error("throttled");
      if (response.status === 409) throw Error("cookies");
      if (!response.ok) throw Error("unavailable");
      return response;
    };
    const locked = !!navigator.locks;
    const first = await send(locked ? undefined : "request");
    const binding = first.headers.get("X-Login-Binding");
    if (binding === "ready") return;
    if (binding !== "created") throw Error("unavailable");

    const receipt = first.headers.get("X-Login-Receipt");
    if (!locked && !receipt) throw Error("cookies");
    const check = await send(receipt ?? undefined);
    if (check.headers.get("X-Login-Binding") !== "ready")
      throw Error("cookies");
  };
  if (navigator.locks) await navigator.locks.request(url, init);
  else await init();
}
export function bootstrap(staff: boolean) {
  if (!location.hash.startsWith("#start:")) return false;
  const target = location.hash.slice(7);
  const valid = staff
    ? target === "/console/auth/login"
    : /^\/auth\/(login|register|recover|restore)(\?(remember=(true|false)(&locale=(zh-CN|en))?|locale=(zh-CN|en)))?$/.test(
        target,
      );
  const home = staff ? "/console/" : "/";
  history.replaceState(null, "", home);
  const fail = (error?: unknown) => {
    const code = error instanceof Error ? error.message : "";
    const reason =
      code === "throttled"
        ? "#login-throttled"
        : code === "cookies"
          ? "#login-cookies"
          : "#login-failed";
    history.replaceState(null, "", home + reason);
    location.reload();
  };
  if (!valid) {
    fail();
    return true;
  }
  const mark = "crbyok.init." + home;
  try {
    if (Date.now() - Number(sessionStorage.getItem(mark)) < 3000) {
      fail();
      return true;
    }
    sessionStorage.setItem(mark, String(Date.now()));
  } catch {
    /* Readback still verifies cookie availability. */
  }
  void prepare(staff)
    .then(() => location.replace(target))
    .catch(fail);
  return true;
}
