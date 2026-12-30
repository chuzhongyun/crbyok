import { prepare } from "../auth/bootstrap";
import { request, type Me } from "./account";
import { currentLocale } from "../i18n";
export async function identityAction(
  me: Me,
  action: "password" | "email" | "add_otp" | "reauthenticate",
) {
  await prepare(false);
  const flow = await request<{ url: string }>("account/identity-actions", me, {
    action,
    locale: currentLocale(),
  });
  const url = new URL(flow.url);
  const expected = new URL(me.issuer + "/protocol/openid-connect/auth");
  if (
    url.origin !== expected.origin ||
    url.pathname !== expected.pathname ||
    (url.protocol !== "https:" && url.hostname !== "127.0.0.1") ||
    url.username ||
    url.password
  )
    throw new Error("invalid");
  location.assign(url);
}
