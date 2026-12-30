import { createRequire } from "node:module";
import assert from "node:assert/strict";
const { chromium } = createRequire(
  process.cwd() + "/apps/web-remote/package.json",
)("playwright");
const site = process.env.TEST_SITE;
const browser = await chromium.launch();
try {
  const rounds = [];
  for (let i = 0; i < 20; i++) {
    const started = performance.now();
    const context = await browser.newContext({ ignoreHTTPSErrors: true });
    const paths = ["/auth", "/console/auth", "/auth", "/console/auth"];
    const attempts = await Promise.all(
      paths.map(async (prefix) => {
        const p = await context.newPage();
        await p.goto(site + prefix + "/login");
        await p.waitForURL((u) => u.pathname.endsWith("/openid-connect/auth"), {
          timeout: 12000,
        });
        const url = new URL(p.url());
        assert.equal(url.origin, process.env.KC_HOSTNAME);
        assert.equal(
          url.pathname,
          "/realms/" +
            (prefix === "/auth" ? "crbyok" : "crbyok-staff") +
            "/protocol/openid-connect/auth",
        );
        return { prefix, state: url.searchParams.get("state"), p };
      }),
    );
    assert.equal(new Set(attempts.map((a) => a.state)).size, 4);
    for (const { prefix, state, p } of attempts.reverse()) {
      const r = await p.request.get(
        site +
          prefix +
          "/callback?error=access_denied&state=" +
          encodeURIComponent(state),
        { maxRedirects: 0 },
      );
      assert.equal(r.status(), 303);
      assert.equal(r.headers()["set-cookie"], undefined);
      await p.close();
    }
    for (const prefix of ["/console", ""]) {
      assert.equal(
        (await context.request.get(site + prefix + "/api/v1/me")).status(),
        401,
      );
    }
    await context.close();
    const duration = performance.now() - started;
    rounds.push(Math.round(duration));
    // Daily traffic shares the configured 60/minute bucket per realm. Each
    // cold pair makes two initial requests plus two after preparation.
    await new Promise((resolve) =>
      setTimeout(resolve, Math.max(0, 4050 - duration)),
    );
  }
  rounds.sort((a, b) => a - b);
  console.log("20 cold 4-tab rounds, p50/p95 ms", rounds[9], rounds[18]);
  // These sessions represent independent browsers sharing one exit address.
  // Use API request contexts to avoid starting twenty renderers at once.
  const timings = [];
  const clients = await Promise.all(
    Array.from({ length: 20 }, () =>
      browser.newContext({ ignoreHTTPSErrors: true }),
    ),
  );
  try {
    await Promise.all(
      clients.map(async (c, index) => {
        const prefix = index % 2 ? "/auth" : "/console/auth";
        const start = performance.now();
        const headers = { Origin: site };
        if (index % 4 < 2) headers["X-Login-Receipt"] = "request";
        const response = await c.request.post(site + prefix + "/prepare", {
          headers,
        });
        assert.equal(response.status(), 204);
        assert.equal(response.headers()["x-login-binding"], "created");
        if (index % 4 < 2) {
          const receipt = response.headers()["x-login-receipt"];
          assert.ok(receipt);
          const read = await c.request.post(site + prefix + "/prepare", {
            headers: { Origin: site, "X-Login-Receipt": receipt },
          });
          assert.equal(read.status(), 204);
          assert.equal(read.headers()["x-login-binding"], "ready");
          assert.equal(read.headers()["set-cookie"], undefined);
        }
        const begin = await c.request.get(site + prefix + "/login", {
          maxRedirects: 0,
        });
        assert.equal(begin.status(), 303);
        const url = new URL(begin.headers().location);
        assert.ok(
          url.origin === process.env.KC_HOSTNAME && url.pathname.endsWith("/openid-connect/auth"),
        );
        const page = await c.request.get(url.href);
        assert.equal(page.status(), 200);
        assert.ok((await page.text()).includes('id="kc-form-login"'));
        timings.push(Math.round(performance.now() - start));
        const cancel = await c.request.get(
          site +
            prefix +
            "/callback?error=access_denied&state=" +
            encodeURIComponent(url.searchParams.get("state")),
          { maxRedirects: 0 },
        );
        assert.equal(cancel.status(), 303);
        assert.equal(cancel.headers()["set-cookie"], undefined);
      }),
    );
    timings.sort((a, b) => a - b);
    console.log(
      "20 isolated clients on one exit, login form p50/p95 ms",
      timings[9],
      timings[18],
    );
  } finally {
    await Promise.all(clients.map((c) => c.close()));
  }
  console.log(
    "Parallel initial browser redirects, both realms and reverse cancellation verified",
  );
} finally {
  await browser.close();
}
