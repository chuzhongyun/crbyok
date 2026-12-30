// Synthetic tickets for the standalone Rust/WASM wire interop test only.
// The database-backed issuer and the same relay are exercised in transport.rs.
import { createServer } from "node:http";
import { randomBytes, randomUUID } from "node:crypto";
import { once } from "node:events";
export async function authority() {
  const secret = randomBytes(32).toString("hex");
  const tickets = new Map<string, { desktop: boolean; id: string }>();
  const routes = new Map<string, string>();
  const server = createServer(async (req, res) => {
    const deny = () => {
      res.writeHead(403);
      res.end();
    };
    if (
      req.url !== "/internal/v1/relay" ||
      req.headers.authorization !== "Bearer " + secret
    )
      return deny();
    let body = "";
    for await (const chunk of req) body += chunk;
    const data = JSON.parse(body);
    if (data.action === "consume") {
      const record = tickets.get(data.ticket);
      if (!record || record.desktop !== !!data.owner) return deny();
      tickets.delete(data.ticket);
      if (record.desktop) routes.set(record.id, data.route);
      if (routes.get(record.id) !== data.route) return deny();
      res.end(record.id);
    } else {
      if (!routes.has(data.id)) return deny();
      if (data.action === "close") routes.delete(data.id);
      res.end(data.id);
    }
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const addr = server.address();
  if (!addr || typeof addr === "string") throw new Error("No test listener");
  return {
    env: { RELAY_SECRET: secret, ACCOUNT_LISTEN: "127.0.0.1:" + addr.port },
    issue() {
      const id = randomUUID();
      const issue = (desktop: boolean) => {
        const token = randomBytes(32).toString("hex");
        tickets.set(token, { desktop, id });
        return token;
      };
      return { desktop: issue(true), browser: issue(false) };
    },
    close() {
      server.closeAllConnections();
      server.close();
    },
  };
}
