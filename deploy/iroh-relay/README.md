# Self-Hosted Blind `iroh-relay` for CR BYOK

When your desktop and phone are on different restrictive networks (such as symmetric NATs where UDP hole punching cannot establish a direct P2P path), `crbyok` falls back to an `iroh-relay` server.

Every connection uses end-to-end QUIC + TLS 1.3 authenticated with each device's Ed25519 keypair, so the relay **never** sees plaintext messages, code, or credentials.

## Quick Start

1. Point a DNS `A` / `AAAA` record (e.g. `relay.example.com`) to your VPS.
2. Open TCP `80`, TCP `443`, and UDP `3478` in your firewall.
3. Edit `relay.toml` and replace `hostname` and `contact`.
4. Start the relay:

```bash
docker compose up -d
```

5. In CR BYOK Desktop → **手机远控 → 网络与中继**, select **自定义中继** and enter `https://relay.example.com`.
