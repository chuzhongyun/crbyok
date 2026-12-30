# CR BYOK Native Mobile App (Tauri v2)

Native iOS & Android remote control companion for CR BYOK Desktop. Compiles `crates/remote-link` (`iroh` QUIC + TLS 1.3 + Ed25519 + `SessionMirror`) directly into the mobile Rust core with zero FFI glue.

## Connecting a phone

1. Install matching desktop and mobile builds. Link protocol v2 requires a fresh QR code. The first mobile launch with system-protected identity storage creates a new identity, resets local pairings and removes old offline snapshots. Remove the old phone entry on the desktop and pair again.
2. In the desktop remote-control page, enable Cursor, open a project in Cursor and start pairing. Allow local-network access on the phone, then scan the code or paste the link. Compare the safety code before confirming.
3. Wait for the session list and the selected chat to finish syncing. While offline you can read cached conversations and edit text drafts. Security settings can clear or disable offline history. Text drafts are separate and cleared on successful delivery or removal of the computer. Image drafts stay in memory.
4. A delivery warning means the desktop may have received the message. Query the receipt and check the conversation before manually resending. The last 512 operation results are held in the running desktop host and disappear when it stops.
5. Use Bark, ntfy or a webhook for notifications. Per-device endpoints replace the shared destination and receive no shared bearer token. A notification can open a paired computer's session. Approval always requires a separate user action.

## Using a paired computer

- Review the command and working directory or file details before approving a single operation. Requests with missing details and MCP forms must be handled in Cursor. Queued turns, pending approvals and background work block file review.
- Expand a running shell task to follow its last 8 KiB of output. Closing the panel releases the subscription. A separate stop action appears only for tasks Cursor marks as stoppable.
- Choose a workspace root before inserting a file path. The message includes the full path. This action does not attach file contents.
- Favorites and the last 50 visited chats stay on this phone, separately for each computer. Rename, pin and archive wait for Cursor to report the change. Switching to cached pending work requires confirmation and a fresh connection.

## Regression tests

Run from the repository root with Chrome installed. The web tests serve the production build locally and simulate Tauri commands and events. Native tests use temporary storage and local QUIC peers.

```sh
npm --prefix apps/mobile ci
npm --prefix apps/mobile test
CRBYOK_DATA_DIR=$(mktemp -d) cargo test --locked --manifest-path apps/mobile/src-tauri/Cargo.toml --lib
CRBYOK_DATA_DIR=$(mktemp -d) cargo test --locked -p remote-link -p crbyok-server --lib
```

### Check the installed Cursor build

The compatibility range is guidance for users. For development, compare the installed Agent Host descriptors with `protocols/cursor/agent_v1.proto` from the repository root.

```sh
node apps/mobile/scripts/check-cursor.mjs
```

The script reads `/Applications/Cursor.app/Contents/Resources/app` by default. Pass another app resource directory as the first argument to check a different installation. It checks RPC streaming modes, message field numbers and selected enum values. Verify permissions, task output and session changes separately in a paired test workspace.

## Zero-Certificate Build & Distribution Guide

### Android (Direct `.apk` — No Google Play Account Needed)

```bash
npm --prefix apps/mobile install
npx --prefix apps/mobile tauri android init
npx --prefix apps/mobile tauri android build --apk
```

The signed APK can be distributed directly via GitHub Releases.

### iOS Unsigned `.ipa` (Free Personal Apple ID Sideload — No \$99 Developer Account Needed)

Requires **Xcode 16+** (with the iOS 18+ SDK installed):

```bash
./apps/mobile/scripts/build-ios-ipa.sh
```

The default deployment target is **iOS 14.0**. Set `IOS_MIN_VERSION` to change it. Verify compatibility on each target device.

The script initializes the Xcode project, injects `NSLocalNetworkUsageDescription`, `NSBonjourServices` (`_crbyok._tcp`), and the `crbyok://` URL scheme into `Info.plist`, builds an unsigned `Release-iphoneos` `.app`, and packages:

`apps/mobile/src-tauri/target/release/bundle/ipa/CR BYOK_<version>_ios14_unsigned.ipa`

Install the `.ipa` via **AltStore / SideStore / Sideloadly** or open `src-tauri/gen/apple` in Xcode and sign with your free personal Apple ID.
- For lock-screen push notifications on iOS without an Apple Developer APNs certificate, configure **Bark** in CR BYOK Desktop → **手机远控 → 后台锁屏通知**.
