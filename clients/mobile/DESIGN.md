# Mobile client design

## First release

One phone connects to one user-selected server at a time. The primary task is
to continue a chat that started on a computer. The app can be backgrounded
without stopping remote work. It offers existing sessions, live messages,
history, tool details, text replies, interruptions, pending requests, new sessions
in existing projects, manual workflow runs and Git review and push.
Creating projects, managing servers, arbitrary local files, offline push notifications
and on-device execution are outside this release.

```text
Android Activity + WebView                iOS host + WKWebView (planned)
             |                                         |
             +------- signed, bundled mobile UI -------+
                                  |
                   MobileConnection + AgentClient
                                  |
                  Connector -> Transport (JSON-RPC)
                       /                       \
          WSS to agentcode serve       native channel (future)
                 remote                 on-device Nullius
```

### Shared client

The [mobile entry point](../web/src/mobile/main.tsx) is built in the existing
web package so it uses the same pinned toolchain, generated protocol, store
reducers, Markdown renderer and fixture tests. The ordinary web and desktop
entry points stay separate. Neither desktop layout nor desktop token storage
is loaded to manage mobile connections.

- `MobileConnection` validates the endpoint, supplies a connector and credentials
  to `AgentClient`, and publishes an active client, feed, scopes and connectivity.
  The initial handshake uses `auth/pair/redeem` then `initialize`, or a token
  in `initialize`. The client identity is `agentcode.mobile`, kind `other`.
  The UI requires `read` and gates mutations on `operate`. The daemon enforces
  its own authorization on every call.
- The inbox consumes the server feed. The selected chat holds one subscription
  with a bounded initial history window, pages older items on demand and releases
  the subscription on Back. Filters and drafts survive this navigation. Agent
  capabilities and request options drive the controls.
- With alerts enabled, `watchAgents` observes the same server store across
  navigation and reconnects. It uses the first synced list as a baseline.
  SSH machine events arrive on this feed alongside local ones. Any future
  connector supplying the same store inherits the same rules. Entering
  `waiting` covers questions and permission requests. Returning to `idle`
  can indicate success, failure or interruption. The watcher briefly takes
  a reference to the session to check the latest turn, then releases it.
- The client monitors the socket with pings. On transient loss it reconnects,
  reloads the server feed and resubscribes using the last sequence. The UI keeps
  the last view and disables writes during recovery. A lost acknowledgement is
  ambiguous. Chat actions cancel pending retries on disconnect and an unchanged
  prompt can reuse its idempotency key. There is no persistent offline send queue.
- The optional native `LoginStore` saves one token with its exact endpoint
  and server identity after a successful handshake. It never saves pairing
  codes, drafts or transcripts. Process teardown preserves the saved login.
  Explicit disconnect removes it. On restore the app sends the token only to
  the saved WSS endpoint, then checks identity before subscribing. Network
  errors preserve the login for retry. A refused login clears the saved record.
- The session and review panels use the same RPCs as desktop. Sync renews
  subscriptions without tearing down the authenticated client. The manual
  workflow adapter checks server support and scopes and passes the current
  revision and ticket. The Git form checks workspace status again before push.

### Android host

The APK contains the Vite output. The Activity loads `https://localhost/` by
intercepting a fixed entry point and a restricted set of packaged assets.
There is no loopback HTTP listener. This origin is already permitted by the
daemon. Navigation, cleartext, arbitrary file access, cookies, persistent DOM
storage and mixed content are disabled. Only the configured WSS connection
carries protocol messages. The app has no native execution bridge, storage
permission, telemetry or relay. Back sends the cancelable `mobileback` event.
When the UI has nothing to dismiss the Activity goes to the background.
The native host sends two private message ports to the bundled main page at
`https://localhost`. The first can read, save and forget a single login.
The host uses AES-GCM with a fresh IV and a key held by
[Android Keystore](https://developer.android.com/privacy-and-security/keystore).
Only the encrypted record and IV go into private preferences. Backups are off.
If secure storage is unavailable the app can still use in-memory credentials.

The second port controls opt-in Android alerts and returns notification taps
to the current connection. Each alert contains a session ID, a short title
and a fixed kind. Android replaces or clears alerts by session ID. A foreground
service keeps the WebView process active for the existing connection while the
app is in the background. It holds no login and creates no network destination.
Disconnect, renderer exit and Activity teardown stop the service.

## iOS implementation plan

1. Add a Swift host in `clients/mobile/ios` with a build phase packaging the
   same Vite output. Load only bundled assets through a `WKURLSchemeHandler`
   and a nonpersistent `WKWebsiteDataStore`. Reject external navigation and
   subframes. Use safe-area insets and keyboard-aware resizing. Route swipe
   Back and the visible back control through the same navigation state.
2. Supply a native `URLSessionWebSocketTask` connector. A custom asset scheme
   can have an opaque Origin, which the server refuses. Use a native client
   transport and keep the existing origin checks. Pass only open, send, close,
   text and error events over a main-frame, origin-checked message channel.
   Restrict destinations to the selected WSS endpoint, enforce normal TLS
   validation, reject redirects, bound frame sizes and preserve message order.
   Keep pairing, protocol negotiation, replay and scopes in the shared client.
3. Implement `LoginStore` with a device-only iOS Keychain item. On
   suspension assume the transport may disappear. Signal closure once,
   and reconnect on foreground. Test sign-in, offline recovery, duplicate
   prevention, keyboard, safe areas, Dynamic Type and VoiceOver on simulator
   and hardware before distribution. No iOS binary is built in this pass.

## On-device Nullius implementation plan

Add an explicit **On this device** choice only when an embedded runtime is
available. Extract the remote login form's client construction from the shared
connection lifecycle. Construct a second `AgentClient` using a native
`Connector` for the embedded service. Keep the same JSON-RPC calls,
subscriptions and capability checks. Give local sessions a distinct server
identity and isolated storage. A remote login must never silently fall back to
local execution or supply its token to the embedded service.

1. Run a Rust service in the app sandbox behind an ordered, bounded in-process
   channel. Expose only transport frames via JNI or Swift bindings. Keep the
   protocol, session ownership and permission decisions on the Rust side.
   Start with a mock driver and replay the same transcripts on both transports.
2. Audit target portability of the native loop, store and tools. Separate host
   integrations that assume a shell, Git CLI, process groups or a desktop
   filesystem. Offer only app-private workspaces and explicitly granted files.
   Start with text and scoped file tools. Advertise unavailable operations
   through capabilities. Keep model credentials separate from daemon tokens.
   Running the agent loop locally still needs a configured model provider.
3. Checkpoint durable state at turn boundaries and on suspension. Exercise
   cancellation, process death, storage limits and provider outages before
   enabling execution. Require a visible foreground session initially. Evaluate
   longer-running work separately for each platform's lifecycle limits.
