import { verifyConsole } from "./console.mjs";
import { writeFileSync, existsSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { createRequire } from "node:module";
import { randomBytes, createHmac } from "node:crypto";
import assert from "node:assert/strict";
const { chromium } = createRequire(
  process.cwd() + "/apps/web-remote/package.json",
)("playwright");
const { KC_BASE, MP_BASE, TEST_REALM, WEB_CALLBACK, DESKTOP_CALLBACK } =
  process.env;
const email = TEST_REALM + "@example.test";
const password = "Qa!42" + randomBytes(16).toString("hex");
const browser = await chromium.launch();
const submit = async (p) =>
  p.locator("button[type=submit],input[type=submit]").last().click();
const messageIds = new Set();
async function capture(page, name) {
  const dir = process.env.WEB_REMOTE_SCREENSHOTS;
  if (dir)
    await page.screenshot({
      path: dir + "/" + name + ".png",
      animations: "disabled",
    });
}
async function follow(p) {
  const url = MP_BASE + "/api/v1/";
  for (let n = 0; n < 40; n++) {
    const items = await (await fetch(url + "messages")).json();
    const m = items.messages.find(
      (m) => !messageIds.has(m.ID) && m.To[0]?.Address === email,
    );
    if (m) {
      messageIds.add(m.ID);
      const mail = await (await fetch(url + "message/" + m.ID)).json();
      const link = mail.Text.match(/http[^\s]+/)[0];
      assert.equal(new URL(link).origin, process.env.KC_HOSTNAME || KC_BASE);
      await p.goto(link);
      return;
    }
    await new Promise((r) => setTimeout(r, 250));
  }
  throw Error("No verification email received");
}
async function update(p, secret) {
  await p.fill("[name=password-new]", secret);
  await p.fill("[name=password-confirm]", secret);
  await submit(p);
}
try {
  const siteOrigin = process.env.TEST_SITE;
  const p = await browser.newPage({
    locale: "en-US",
    ignoreHTTPSErrors: !!siteOrigin,
  });
  if (siteOrigin) {
    await p.goto(siteOrigin);
    await p.getByRole("button", { name: "Create account" }).click();
    await p.waitForURL((u) => u.pathname.endsWith("/registrations"));
  } else {
    await p.goto(new URL("/login", WEB_CALLBACK).href);
    await p.getByRole("link", { name: "Create account" }).click();
  }
  assert.equal(await p.locator("html").getAttribute("lang"), "en");
  await p
    .locator('link[href*="/crbyok/css/identity.css"]')
    .waitFor({ state: "attached" });
  await capture(p, "registration");
  await p.locator("#kc-current-locale-link").click();
  await p.getByRole("menuitem", { name: "简体中文" }).click();
  await p.getByRole("heading", { name: "创建账号" }).waitFor();
  await p.locator("#kc-current-locale-link").click();
  await p.getByRole("menuitem", { name: "English" }).click();
  await p.getByRole("heading", { name: "Create an account" }).waitFor();
  for (const f of ["firstName", "lastName", "email"])
    await p.fill("input[name=" + f + "]", f === "email" ? email : "Fixture");
  await submit(p);
  await follow(p);
  const secret = await p.locator("[name=totpSecret]").inputValue();
  // Only the random test account in this temporary Keycloak realm.
  let last = 0;
  async function otp() {
    while (
      Math.floor(Date.now() / 30000) === last ||
      Date.now() % 30000 > 28000
    )
      await new Promise((r) => setTimeout(r, 200));
    last = Math.floor(Date.now() / 30000);
    const n = Buffer.alloc(8);
    n.writeBigUInt64BE(BigInt(last));
    const h = createHmac("sha1", secret).update(n).digest();
    return String((h.readUInt32BE(h[19] & 15) & 0x7fffffff) % 1000000).padStart(
      6,
      "0",
    );
  }
  await p.fill("[name=totp]", await otp());
  await p.fill("[name=userLabel]", "Test");
  await submit(p);
  await update(p, password);
  await p.waitForURL(
    (url) =>
      url.origin === (siteOrigin || new URL(WEB_CALLBACK).origin) &&
      !url.pathname.startsWith("/realms/"),
  );
  await p.close();
  for (const callback of [WEB_CALLBACK, DESKTOP_CALLBACK]) {
    const context = await browser.newContext({
      locale: "zh-CN",
      ignoreHTTPSErrors: !!process.env.TEST_SITE,
    });
    const q = await context.newPage();
    const account =
      callback === WEB_CALLBACK && !!process.env.ACCOUNT_TEST_SOCKET;
    const site = account && process.env.TEST_SITE;
    let other, lateCallback;
    const countSessions = () =>
      Number(
        execFileSync(
          "psql",
          [
            "-X",
            "-h",
            process.env.ACCOUNT_TEST_SOCKET,
            "-p",
            "5453",
            "-U",
            "account_test",
            "-d",
            "postgres",
            "-Atc",
            "SELECT count(*) FROM web_sessions w JOIN accounts a ON a.id=w.account_id WHERE a.issuer LIKE '%/realms/crbyok'",
          ],
          { encoding: "utf8" },
        ),
      );
    let startCount;
    if (site) {
      startCount = countSessions();
      await q.goto(site);
      await q.getByRole("button", { name: "登录", exact: true }).click();
    } else {
      await q.goto(new URL(account ? "/auth/login" : "/login", callback).href);
    }
    if (site) {
      await q.locator("#username").waitFor();
      await capture(q, "identity-login");
    }
    if (site) {
      // Hold a genuine, independently authenticated return until the second page wins.
      await q.fill("#username", email);
      await q.fill("#password", password);
      await submit(q);
      await q.locator("#otp").waitFor();
      await capture(q, "otp");
      other = await q.context().newPage();
      await other.goto(site + "/auth/login?locale=zh-CN");
      if (await other.locator("#username").isVisible())
        await other.fill("#username", email);
      await other.fill("#password", password);
      await submit(other);
      await other.fill("#otp", await otp());
      const form = await other.locator("#otp").evaluate((input) => ({
        action: input.form.action,
        body: Object.fromEntries(new FormData(input.form)),
      }));
      assert.equal(new URL(form.action).origin, process.env.KC_HOSTNAME);
      const withheld = await other.request.post(form.action, {
        form: form.body,
        maxRedirects: 0,
        headers: { Origin: process.env.KC_HOSTNAME },
      });
      assert.ok(
        [302, 303].includes(withheld.status()),
        "Expected successful OTP redirect",
      );
      lateCallback = new URL(withheld.headers().location, site);
      assert.ok(
        lateCallback.origin === site &&
          lateCallback.pathname === "/auth/callback" &&
          lateCallback.searchParams.has("code"),
      );
    } else {
      await q.fill("#username", email);
      await q.fill("#password", password);
      await submit(q);
    }
    const nextOtp = await otp();
    // Keycloak may restart this tab when its sibling establishes SSO. Wait
    // for the next actual step, including after submitting a fresh password.
    // An instantaneous isVisible() can miss the new OTP form mid-navigation.
    const home = q.getByRole("heading", { name: "我的电脑" });
    const challenge = q.locator("#otp");
    if (site) {
      const pwd = q.locator("#password");
      await challenge.or(pwd).or(home).first().waitFor();
      if (await pwd.isVisible()) {
        if (await q.locator("#username").isVisible())
          await q.fill("#username", email);
        await pwd.fill(password);
        await submit(q);
        console.log("Provider rechecked first tab");
      }
      await challenge.or(home).first().waitFor();
    }
    if (!site || !(await home.isVisible())) {
      await challenge.fill(nextOtp);
      await submit(q);
    }
    if (account) {
      if (site) {
        await q.getByRole("heading", { name: "我的电脑" }).waitFor();
        assert.equal(q.url(), site + "/");
        console.log("Release HTTPS login and clean callback verified");
        const session = await (await q.request.get(site + "/api/v1/me")).json();
        const response = await other.request.get(lateCallback.href, {
          maxRedirects: 0,
        });
        assert.equal(response.status(), 303);
        assert.equal(response.headers()["set-cookie"], undefined);
        assert.equal(response.headers().location, "/#login-complete");
        await other.goto(site + response.headers().location);
        await other.getByRole("heading", { name: "我的电脑" }).waitFor();
        const same = await (
          await other.request.get(site + "/api/v1/me")
        ).json();
        assert.ok(
          same.csrf === session.csrf && same.account_id === session.account_id,
        );
        assert.equal(countSessions(), startCount + 1);
        await other.close();
        console.log(
          "Two OTP logins with reversed callbacks created one database session, no late cookie write",
        );
      } else {
        assert.equal(await q.locator("body").innerText(), "account");
      }
      const details = await q.evaluate(async () =>
        (await fetch("/api/v1/account/profile")).json(),
      );
      assert.equal(details.email, email);
      assert.equal(details.verified, true);
      if (site) {
        const action = async (kind) => {
          const target = await q.evaluate(async (action) => {
            const me = await (await fetch("/api/v1/me")).json();
            const response = await fetch("/api/v1/account/identity-actions", {
              method: "POST",
              headers: {
                "Content-Type": "application/json",
                "X-CSRF-Token": me.csrf,
              },
              body: JSON.stringify({ action, locale: "zh-CN" }),
            });
            if (!response.ok)
              throw Error("identity action failed " + response.status);
            return (await response.json()).url;
          }, kind);
          assert.equal(
            new URL(target).origin,
            process.env.KC_HOSTNAME || KC_BASE,
          );
          await q.goto(target);
          // Keycloak can retain the authenticated username on prompt=login.
          if (await q.locator("#username").isVisible())
            await q.fill("#username", email);
          if (!(await q.locator("#password").isVisible())) {
            console.log(
              "Unexpected identity challenge",
              kind,
              new URL(q.url()).pathname,
              await q
                .locator("input")
                .evaluateAll((nodes) => nodes.map((n) => n.name)),
            );
          }
          await q.fill("#password", password);
          await submit(q);
          await q.fill("#otp", await otp());
          await submit(q);
        };
        const before = await q.evaluate(
          async () => (await (await fetch("/api/v1/me")).json()).csrf,
        );
        await action("reauthenticate");
        await q.waitForURL(site + "/account/");
        const after = await q.evaluate(
          async () => (await (await fetch("/api/v1/me")).json()).csrf,
        );
        assert.ok(before && after && before !== after);
        console.log("Same-subject reauthentication rotated session and CSRF");
        for (const [kind, field] of [
          ["password", "[name=password-new]"],
          ["email", "#kc-update-email-form input[name=email]"],
          ["add_otp", "[name=totpSecret]"],
        ]) {
          await action(kind);
          await q
            .locator(field)
            .waitFor({ state: "attached", timeout: 8000 })
            .catch(async (err) => {
              console.log(
                "Unexpected action form",
                kind,
                new URL(q.url()).pathname,
                await q
                  .locator("input")
                  .evaluateAll((nodes) => nodes.map((n) => n.name)),
              );
              throw err;
            });
          await q.locator("[name=cancel-aia]").click();
          await q.waitForURL(
            (url) =>
              url.origin === site && url.pathname === "/account/security",
          );
          assert.equal(
            (await q.request.get(site + "/api/v1/me")).status(),
            200,
          );
          console.log("Verified cancellation of " + kind);
        }
      }
      const logoutUser = async () => {
        const ended = q.waitForResponse(
          (r) =>
            new URL(r.url()).pathname === "/auth/logout" && r.status() === 204,
        );
        const status = await q.evaluate(async () => {
          const me = await (await fetch("/api/v1/me")).json();
          const list = await (await fetch("/api/v1/computers")).json();
          const invalid = await fetch("/auth/logout", { method: "POST" });
          const valid = await fetch("/auth/logout", {
            method: "POST",
            headers: { "X-CSRF-Token": me.csrf },
          });
          const after = await fetch("/api/v1/me");
          return [
            !!me.account_id,
            list.length,
            invalid.status,
            valid.status,
            after.status,
          ];
        });
        assert.deepEqual(status, [true, 0, 403, 204, 401]);
        assert.equal(await (await ended).headerValue("set-cookie"), null);
      };
      if (site) await verifyConsole(context, logoutUser);
      else await logoutUser();
    } else {
      assert.equal(await q.locator("body").innerText(), "verified");
    }
    await context.close();
    console.log(
      "Verified " + (callback === WEB_CALLBACK ? "web" : "desktop") + " login",
    );
  }
  if (process.env.TEST_BEFORE_RESET) {
    const signal = process.env.TEST_BEFORE_RESET;
    writeFileSync(signal, "ready");
    for (let i = 0; !existsSync(signal + ".done"); i++) {
      if (i >= 1500) throw Error("Backup did not complete");
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
  }
  const r = await browser.newPage({
    locale: "zh-CN",
    ignoreHTTPSErrors: !!siteOrigin,
  });
  if (siteOrigin) {
    await r.goto(siteOrigin);
    await r.getByRole("button", { name: "找回密码" }).click();
    await r.waitForURL((u) => u.pathname.endsWith("/forgot-credentials"));
    await capture(r, "recovery");
  } else {
    await r.goto(new URL("/login", WEB_CALLBACK).href);
    await r.getByRole("link", { name: "忘记密码？" }).click();
  }
  await r.getByRole("heading", { name: "找回密码" }).waitFor();
  await r.fill("#username", email);
  await submit(r);
  await follow(r);
  assert.equal(await r.locator("[name=totpSecret]").count(), 0);
  await r.fill("#otp", await otp());
  await submit(r);
  await update(r, "Qa!42" + randomBytes(16).toString("hex"));
} finally {
  await browser.close();
}
