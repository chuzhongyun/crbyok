import { createHmac, randomUUID } from "node:crypto";
import assert from "node:assert/strict";
const site = process.env.TEST_SITE;

// Keep both identities in one browser. Test both logout orders across the
// deployment matrix without transferring any cookies or credentials.
export async function verifyConsole(context, logoutUser) {
  const user = async () => {
    const r = await context.request.get(site + "/api/v1/me");
    assert.equal(r.status(), 200);
    return r.json();
  };
  const original = await user();
  const assertUserUnchanged = async () => {
    const current = await user();
    assert.ok(
      current.account_id === original.account_id &&
        current.csrf === original.csrf,
    );
  };
  const p = await context.newPage();
  await p.addInitScript(() => {
    if (
      location.pathname.startsWith("/console/") &&
      !sessionStorage.getItem("crbyok-console-language")
    )
      sessionStorage.setItem("crbyok-console-language", "en");
  });
  const login = async (retry = false) => {
    if (retry) await p.getByRole("link", { name: "Sign in again" }).click();
    else await p.goto(site + "/console/auth/login");
    await p.waitForURL(
      (u) => u.pathname === "/realms/crbyok-staff/protocol/openid-connect/auth",
    );
    assert.equal(
      new URL(p.url()).pathname,
      "/realms/crbyok-staff/protocol/openid-connect/auth",
    );
    await p
      .getByRole("heading", { name: /^(Staff sign-in|管理员登录)$/ })
      .waitFor();
    if (!retry && process.env.WEB_REMOTE_SCREENSHOTS)
      await p.screenshot({
        path: process.env.WEB_REMOTE_SCREENSHOTS + "/staff-login.png",
        animations: "disabled",
      });
    if (await p.locator("#username").isVisible())
      await p.fill("#username", "site-owner@example.test");
    await p.fill("#password", process.env.TEST_STAFF_PASSWORD);
    await p.locator("#kc-login").click();
  };
  await login();
  // The request context shares cookies with the pending, valid browser login.
  for (const args of [
    "error=temporarily_unavailable&error_description=authentication_expired&state=old",
    "state=old",
    "state=old&state=duplicate&code=test",
    "state=old&code=test&error=denied",
    "state=old&code=test",
  ]) {
    const r = await p.request.get(site + "/console/auth/callback?" + args, {
      maxRedirects: 0,
    });
    assert.equal(r.status(), 303);
    assert.equal(r.headers().location, "/console/#login-expired");
    assert.equal(r.headers()["set-cookie"], undefined);
  }
  const secret = await p.locator("[name=totpSecret]").inputValue();
  let last = 0;
  async function code() {
    while (
      Math.floor(Date.now() / 30000) === last ||
      Date.now() % 30000 > 28000
    )
      await p.waitForTimeout(200);
    last = Math.floor(Date.now() / 30000);
    const n = Buffer.alloc(8);
    n.writeBigUInt64BE(BigInt(last));
    const h = createHmac("sha1", secret).update(n).digest();
    return String((h.readUInt32BE(h[19] & 15) & 0x7fffffff) % 1000000).padStart(
      6,
      "0",
    );
  }
  await p.fill("[name=totp]", await code());
  await p.fill("[name=userLabel]", "Test staff");
  await p.locator("button[type=submit],input[type=submit]").last().click();
  await p.getByText(/wait for the next code/).waitFor({ timeout: 8000 });
  assert.equal(p.url(), site + "/console/");
  assert.equal(
    (await p.request.get(site + "/console/api/v1/me")).status(),
    401,
  );
  await p.getByRole("button", { name: "简体中文" }).click();
  await p.getByText(/下一组动态验证码/).waitFor();
  await p.getByRole("button", { name: "English" }).click();
  // Leave an earlier attempt outstanding while this page finishes verification.
  const sibling = await p.context().newPage();
  await sibling.goto(site + "/console/auth/login");
  const older = new URL(sibling.url()).searchParams.get("state");
  assert.ok(older);
  // Follow Keycloak's own restart link, including its original query, rather
  // than guessing a restart URL or exercising only a mock proxy.
  const restart = sibling.locator("#reset-login");
  if (!(await restart.count())) {
    if (await sibling.locator("#username").isVisible())
      await sibling.fill("#username", "site-owner@example.test");
    await sibling.fill("#password", process.env.TEST_STAFF_PASSWORD);
    await sibling.locator("#kc-login").click();
  }
  await restart.waitFor();
  const path = "/realms/crbyok-staff/login-actions/restart";
  const href = new URL(await restart.getAttribute("href"), sibling.url());
  assert.equal(href.pathname, path);
  const restarted = sibling.waitForResponse((r) => r.url() === href.href);
  await restart.click();
  assert.ok([200, 302, 303].includes((await restarted).status()));
  await sibling.locator("#password").waitFor();
  console.log("Real staff restart through identity proxy verified");
  await login(true);
  await p.fill("#otp", await code());
  await p.locator("button[type=submit],input[type=submit]").last().click();
  await p.waitForURL(site + "/console/");
  await p.getByRole("heading", { name: "Overview" }).waitFor({ timeout: 8000 });
  await p.locator(".overview .event").first().waitFor();
  await p.locator(".metrics b").first().waitFor();
  if (process.env.WEB_REMOTE_SCREENSHOTS) {
    await p.screenshot({
      path: process.env.WEB_REMOTE_SCREENSHOTS + "/console-live.png",
      animations: "disabled",
    });
  }
  await p.getByRole("link", { name: "Members" }).click();
  await p
    .getByText(process.env.TEST_REALM[0] + "***@example.test", { exact: true })
    .waitFor({ timeout: 8000 });
  assert.equal(
    await p.evaluate(() =>
      performance
        .getEntriesByType("resource")
        .some((e) => /\.wasm|\/assets\/web-/.test(e.name)),
    ),
    false,
  );
  const api = site + "/console/api/v1/";
  const who = await p.request.get(api + "me");
  assert.equal(who.status(), 200);
  const me = await who.json();
  assert.equal(me.role, "owner");
  const stale = await sibling.request.get(
    site +
      "/console/auth/callback?error=access_denied&state=" +
      encodeURIComponent(older),
    { maxRedirects: 0 },
  );
  assert.equal(stale.status(), 303);
  assert.equal(stale.headers()["set-cookie"], undefined);
  assert.ok(
    (await (await sibling.request.get(api + "me")).json()).csrf === me.csrf,
  );
  await sibling.close();
  await assertUserUnchanged();
  assert.equal(
    (await p.request.post(api + "users/search", { data: {} })).status(),
    403,
  );
  const post = (path, data) =>
    p.request.post(api + path, {
      data,
      headers: { Origin: site, "X-CSRF-Token": me.csrf },
    });
  const response = await post("users/search", {
    email: process.env.TEST_REALM + "@example.test",
  });
  assert.equal(response.status(), 200);
  const rows = await response.json();
  assert.equal(rows.length, 1);
  assert.deepEqual(Object.keys(rows[0]).sort(), [
    "banned",
    "email",
    "id",
    "reason",
    "registered",
    "verified",
    "version",
  ]);
  assert.equal(
    (
      await post("staff/invite", {
        role: "owner",
        email: "invalid@example.test",
      })
    ).status(),
    400,
  );
  assert.equal(
    (
      await post("staff/invite", {
        role: "support",
        email: "help@example.test",
      })
    ).status(),
    202,
  );
  let sent = false;
  for (let n = 0; n < 60 && !sent; n++) {
    const mail = await (
      await fetch(process.env.MP_BASE + "/api/v1/messages")
    ).json();
    sent = mail.messages.some((m) => m.To[0]?.Address === "help@example.test");
    if (!sent) await p.waitForTimeout(250);
  }
  assert.ok(sent, "Staff invitation not delivered");
  const cmd = {
    id: randomUUID(),
    action: "announcement",
    expected: 1,
    reason: "maintenance",
    message: "Test",
    confirm: true,
  };
  assert.equal((await post("actions", cmd)).status(), 202);
  assert.equal((await post("actions", cmd)).status(), 202);
  assert.equal(
    (
      await post("actions", { ...cmd, action: "sign_out_all", message: "" })
    ).status(),
    409,
  );
  await p.waitForTimeout(1200);
  assert.equal(
    (await (await p.request.get(api + "actions/" + cmd.id)).json()).status,
    "applied",
  );
  const userFirst = process.env.TEST_TOPOLOGY.startsWith("dual-");
  if (userFirst) {
    await logoutUser();
    const current = await p.request.get(api + "me");
    assert.equal(current.status(), 200);
    assert.ok((await current.json()).csrf === me.csrf);
  }
  const logout = await p.request.post(site + "/console/auth/logout", {
    headers: { Origin: site, "X-CSRF-Token": me.csrf },
  });
  assert.equal(logout.status(), 204);
  assert.equal(logout.headers()["set-cookie"], undefined);
  assert.equal((await p.request.get(api + "me")).status(), 401);
  console.log(
    "Staff OIDC, OTP, cookie isolation, directory, CSRF, idempotent policy and logout verified",
  );
  if (!userFirst) {
    await assertUserUnchanged();
    await logoutUser();
  }
  assert.equal((await p.request.get(site + "/api/v1/me")).status(), 401);
  assert.equal((await p.request.get(api + "me")).status(), 401);
  await p.close();
  console.log(
    "Shared browser, separate live sessions verified, first logout",
    userFirst ? "user" : "staff",
  );
}
