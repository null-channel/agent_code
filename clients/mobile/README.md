# agentcode on a phone

The Android app connects to an existing daemon. Start sessions in existing
projects, read and update chats, respond to pending requests, run configured
workflows and review changes before committing and pushing. The daemon owns the
checkout, runs the agents and keeps the transcript. Closing the app leaves remote
work running.

See [the mobile design](DESIGN.md) for the shared UI, the iOS plan and the future
on-device Nullius runtime.

## Build and install on Android

Use the repository's Node and pnpm versions, JDK 17 or 21, Bash, zip, unzip, Android
SDK Platform 34 and Build Tools 34.0.0. Set `ANDROID_HOME` if the SDK is outside
`$HOME/Android/Sdk`. The build also accepts `ANDROID_SDK_ROOT` and
`ANDROID_BUILD_TOOLS_VERSION`. Run these from the repository root.

```sh
just deps
pnpm --filter @agentcode/web build:mobile
clients/mobile/android/build.sh
clients/mobile/android/verify.sh
```

The build creates [agentcode-debug.apk](android/build/agentcode-debug.apk) for
Android 8.0 or later with an up-to-date Android System WebView. It reuses
the standard Android debug key if present. Otherwise it creates one under
the ignored `android/build/` directory. Keep the same key across builds for
in-place updates. This APK is for development and sideloading.

For USB or wireless updates, use a local file containing the selected phone's
hardware serial. If you already have one, pass it directly to `install.sh`.
Otherwise, connect the phone with Android debugging enabled, then replace
`DEVICE` with its entry in the first column of the device list.

```sh
adb="${ANDROID_HOME:-$HOME/Android/Sdk}/platform-tools/adb"
"$adb" devices -l
"$adb" -s DEVICE shell getprop ro.serialno > clients/mobile/android/build/phone-serial
clients/mobile/android/install.sh clients/mobile/android/build/phone-serial
```

The script verifies the APK, checks the phone's identity on its current ADB
transport, installs with `-r`, and verifies the installed package. If that phone
is offline, the APK stays available. The script never uninstalls an app or
switches to a different device.

## Test over Wi-Fi with a private certificate

For a development computer without a trusted DNS certificate, use the optional
Android build below with Python 3 and OpenSSL 3. Replace the IP with the
computer’s private Wi-Fi IPv4 address and use the same address on every step.
Run the mobile web build first. This Linux example uses the installed desktop
daemon and a serial file selected as above.

```sh
export AGENTCODE_DEV_IP=192.168.1.20
clients/mobile/android/build.sh
clients/mobile/android/install.sh clients/mobile/android/build/phone-serial
python3 -B clients/mobile/android/serve_wifi.py "$AGENTCODE_DEV_IP" \
  --binary "$HOME/.local/share/agentcode-desktop/bin/agentcode" \
  --socket "$XDG_RUNTIME_DIR/agentcode/agentcode.sock"
```

The APK prefills the IP and port 7433. It uses an app-specific
[Android network security configuration](https://developer.android.com/privacy-and-security/security-config)
to trust the generated public CA for this IP only. The CA signing key is
discarded. The server key stays under `$XDG_CONFIG_HOME/agentcode/mobile/IP`
(normally `~/.config/agentcode/mobile/IP`). Keep that directory private. Reuse
the same IP for subsequent builds. If the address changes or the 180-day server
certificate expires, move the old directory aside and rebuild and reinstall.
Unset `AGENTCODE_DEV_IP` to build with system trust alone.

The helper expects a running local-only desktop daemon. Add `--check` for
preflight alone. It waits for running turns and pending requests to finish,
then uses `stop --if-idle` and starts the same binary with the local socket and
one TLS listener. Connected clients briefly disconnect. Leave the helper running
while testing. After it prints the verified address, create a fresh code.
This does not change the normal desktop startup settings. To end Wi-Fi access
when idle, run `agentcode stop --if-idle` and let the desktop reconnect locally.

## Connect to a computer

1. Give your phone a route to the daemon, for example through a private network.
   Use a TLS certificate valid for the hostname and trusted by Android. On the
   computer, start the daemon with a listener on its reachable interface.
   Replace the example IP and certificate paths with your own.

   ```sh
   agentcode serve --listen 192.168.1.20:7433 --tls-cert cert.pem --tls-key key.pem
   ```

2. In the desktop or web app, open **Settings → Access → Pair a new client**
   with an admin connection. Copy the phone server address if shown. For a
   listener on all interfaces, replace `HOST` with a reachable name on the
   certificate. Choose the scopes for this phone. Use `read` for review,
   add `operate` to start sessions, send messages or push, and grant `admin`
   only on a trusted device if you need workflows. Admin also lets the device
   manage tokens and server settings. Select **Create pairing code**. Alternatively, run
   `agentcode pair --name phone` on the computer. For review only, select
   just the read scope or run `agentcode pair --name phone --scope read`.
3. Enter the address on the phone, then the one-time code and tap **Connect**.
   Type the eight characters without the dash, or paste the full code.
   For example, `devbox.example.com:7433` expands to
   `wss://devbox.example.com:7433/ws`. A bare IP or hostname uses port 443.
   A code alone cannot open a port. The app also converts `https://` to
   `wss://` and keeps explicit proxy paths. Check the preview before entering
   a credential. Changing the address clears the credential field.
4. Search **Chats** or filter by **Waiting** or **Running**. Open a chat and
   scroll up for older messages. Replying requires both `read` and `operate`.
   Android Back returns to the list. Use **Disconnect** to clear this login.

A pairing code is valid once and normally expires after five minutes. Redeeming
it creates a server token. **Stay signed in** defaults to on in Android. The
phone encrypts this token, the exact WSS address and server identity using an
Android Keystore key. In-place updates signed by the same key preserve this
login. Drafts and transcripts stay in memory. Turn the option off for a
single app session. If Wi-Fi is unavailable, use **Retry** when online again.
After an uninstall, storage reset, revoked token or server identity change,
pair again. Disconnecting removes the saved login without revoking the server token.
Clean up old pairings and revoke lost-device access with `agentcode token list`
and `agentcode token revoke ID`.

If the connection fails, check reachability, hostname, certificate chain,
listener and WebSocket upgrade forwarding at the proxy. Plaintext, self-signed
certificate exceptions and desktop fingerprint settings are unavailable here.
See [remote use](../../docs/guide/07-remote.md) for server configuration.

## Get Android notifications

After connecting, open **Chats → Alerts → Turn on**. Allow notifications when
Android asks. The phone remembers this choice. Use **Alerts → Turn off** to
stop monitoring and clear the notifications.

- You'll get an alert when a turn finishes, an agent needs an answer or
  approval, or a turn or agent fails. Interruptions are quiet. Tap an alert
  to open the chat. Alerts include the chat title, which can be taken from
  the first prompt. Check Android's lock screen settings if titles are sensitive.
- Alerts cover all unarchived chats in the connected server's feed, including
  computers it connects to over SSH. The phone connects to that server over
  WSS. It needs no SSH key or separate notification account.
- A quiet **Monitoring agent chats** notification stays up while monitoring.
  You can switch apps or lock your phone. Keeping the connection open uses
  battery. Android power saving or a network outage can delay or drop alerts.
  Disconnecting, removing the app from Recents or stopping it ends monitoring.
  Open the app and reconnect to resume. There is no offline push service.

## Work from the phone

- **New session** opens a project and agent picker. In Git projects that
  support it, you can choose a worktree or the shared checkout. Start the
  session, then send your first message in the new chat.
- Chats update live. The refresh button reloads the project and chat lists
  and resubscribes to any open chat. It preserves unsent text.
- **Workflows** lists manual workflows for this project on the connected
  server. Review the steps and confirm to run one when the chat is idle.
  A workflow that commits, pushes and archives opens the review screen first.
- **Review changes** shows Git status and the diff since the session started.
  Check the file list, destination and message before confirming. The server
  commits all uncommitted changes, including pre-existing edits in a shared
  checkout. For worktrees, it rebases onto and pushes to `origin/main`. The
  current server combines committing and pushing in one operation.

## Verification

`just check-pkg web` includes the mobile screens, recorded chat and in-memory
reconnect tests. `just check` also exercises the rest of the repository. Build
and verify the APK separately. The verification script checks the signature,
alignment, manifest, permission list, DEX and packaged web assets.

For a device check, rotate the sign-in screen, use the keyboard in portrait and
landscape, and confirm that the first Back dismisses the keyboard. Against a
test server, open a chat, compare history with another client, send a follow-up
and verify a single new turn. Drop connectivity while composing, reconnect and
check that the draft survives. Repeat with a read-only token, confirm that
actions are disabled. Update in place and check automatic reconnection. Then
disconnect and relaunch to check that no credential or chat is restored.
