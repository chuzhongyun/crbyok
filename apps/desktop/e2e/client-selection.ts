import { expect, type Page } from "@playwright/test";
import { E2E_TOKEN } from "./env";

/** Other specs may start with a new database or an existing layout. */
export async function confirmClientsIfNeeded(page: Page) {
  const response = await page.request.get("./api/v2/settings/sidebar-clients", {
    headers: { "x-byok-token": E2E_TOKEN },
  });
  expect(response.ok()).toBe(true);
  const settings = await response.json();
  if (!settings.pending) return;
  const saved = await page.request.put("./api/v2/settings/sidebar-clients", {
    headers: { "x-byok-token": E2E_TOKEN },
    data: { items: settings.items.map((item: { client: string }) => ({ client: item.client, visible: true })) },
  });
  expect(saved.ok()).toBe(true);
  // The bootstrap token is consumed and stripped from the hash on first load.
  const url = new URL(page.url());
  const [path, query] = url.hash.split("?");
  const params = new URLSearchParams(query);
  params.set("token", E2E_TOKEN);
  url.hash = path + "?" + params;
  url.searchParams.set("reload", "sidebar");
  await page.goto(url.href);
}
