import { type FormEvent, useId, useState } from "react";
import { Icon } from "../../common/icons/icons";
import { mobileEndpoint } from "../../common/mobile-endpoint";
import "./connect.css";

type Method = "pair" | "token";

function formatCode(input: HTMLInputElement, previous: string, inputType: string) {
  const raw = input.value;
  let caret = input.selectionStart ?? raw.length;
  let code = raw.replace(/[\s-]/g, "").toUpperCase();
  caret = raw.slice(0, caret).replace(/[\s-]/g, "").length;

  // Deleting only the automatic dash should delete the adjacent character
  // instead of restoring the dash and trapping the cursor.
  if (previous[4] === "-" && raw === previous.replace("-", "")) {
    if (inputType === "deleteContentBackward") {
      code = code.slice(0, 3) + code.slice(4);
      caret = 3;
    } else if (inputType === "deleteContentForward") {
      code = code.slice(0, 4) + code.slice(5);
    }
  }

  const formatted = code.length < 4 ? code : `${code.slice(0, 4)}-${code.slice(4, 8)}`;
  if (formatted !== raw) {
    input.value = formatted;
    const position = caret >= 4 ? caret + 1 : caret;
    input.setSelectionRange(position, position);
  }
  return formatted;
}

interface ConnectProps {
  readonly onConnect: (
    address: string,
    credential: string,
    method: Method,
    remember?: boolean,
  ) => void;
  readonly canRemember?: boolean;
  readonly busy: boolean;
  readonly error: string | null;
  readonly onCancel: () => void;
  readonly initialAddress: string;
}

export function Connect({
  onConnect,
  busy,
  error,
  onCancel,
  initialAddress,
  canRemember,
}: ConnectProps) {
  const id = useId();
  const [address, setAddress] = useState(initialAddress);
  const [credential, setCredential] = useState("");
  const [method, setMethod] = useState<Method>("pair");
  const [remember, setRemember] = useState(true);
  const pairing = method === "pair";
  const endpoint = mobileEndpoint(address);

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy) return;
    if (canRemember) onConnect(address, credential, method, remember);
    else onConnect(address, credential, method);
    setCredential("");
  }

  return (
    <section className="mobile-connect" aria-labelledby={`${id}-heading`}>
      <div className="mobile-connect-layout">
        <div className="mobile-connect-brand">
          <span className="mobile-connect-mark">
            <svg
              aria-hidden="true"
              width="32"
              height="32"
              viewBox="0 0 32 32"
              fill="none"
              stroke="currentColor"
              strokeWidth="2.7"
              strokeLinecap="round"
              strokeLinejoin="round"
            >
              <path d="m7 10 7 6-7 6m11 0h7" />
            </svg>
          </span>
          <span>agentcode</span>
        </div>
        <header className="mobile-connect-intro">
          <h1 id={`${id}-heading`}>Connect to your server</h1>
          <p>Open your agent chats from this device.</p>
        </header>
        <form className="mobile-connect-form" autoComplete="off" onSubmit={submit}>
          <label className="mobile-connect-field">
            Server address
            <input
              type="text"
              inputMode="url"
              autoCapitalize="none"
              autoCorrect="off"
              spellCheck={false}
              placeholder="192.168.1.20:7433"
              aria-describedby={`${id}-address-help`}
              value={address}
              onChange={(event) => {
                setAddress(event.target.value);
                setCredential("");
              }}
              disabled={busy}
              required
            />
          </label>
          <p className="mobile-address-help" id={`${id}-address-help`}>
            {endpoint ? (
              <>
                Connects to <code>{endpoint}</code>. Port{" "}
                {new URL(endpoint).port || "443 (default)"}.
              </>
            ) : (
              <>
                Enter the IP or hostname and port from Access. Secure WebSocket only. You can omit{" "}
                <code>wss://</code> and <code>/ws</code>.
              </>
            )}
          </p>
          <fieldset className="mobile-connect-method" disabled={busy}>
            <legend>Sign-in method</legend>
            <div className="mobile-connect-options">
              {(["pair", "token"] as const).map((option) => (
                <label key={option}>
                  <input
                    type="radio"
                    name={`${id}-method`}
                    value={option}
                    checked={method === option}
                    onChange={() => {
                      setMethod(option);
                      setCredential("");
                    }}
                  />
                  {option === "pair" ? "Pairing code" : "Server token"}
                </label>
              ))}
            </div>
          </fieldset>
          <label className="mobile-connect-field">
            {pairing ? "One-time code" : "Server token"}
            <input
              key={method}
              type={pairing ? "text" : "password"}
              autoComplete="off"
              autoCapitalize={pairing ? "characters" : "none"}
              autoCorrect="off"
              spellCheck={false}
              placeholder={pairing ? "XXXX-XXXX" : "act_…"}
              value={credential}
              onChange={(event) =>
                setCredential(
                  pairing
                    ? formatCode(
                        event.currentTarget,
                        credential,
                        (event.nativeEvent as InputEvent).inputType,
                      )
                    : event.currentTarget.value,
                )
              }
              aria-describedby={`${id}-help`}
              disabled={busy}
              required
            />
          </label>
          {canRemember && (
            <label className="mobile-remember">
              <input
                type="checkbox"
                checked={remember}
                disabled={busy}
                onChange={(event) => setRemember(event.target.checked)}
              />
              Stay signed in on this phone
            </label>
          )}
          {error && !busy ? (
            <p className="mobile-connect-error" role="alert">
              <Icon name="alert" size={18} />
              {error}
            </p>
          ) : null}
          <button className="mobile-connect-submit" type="submit" disabled={busy}>
            {busy ? <span className="mobile-connect-spinner" aria-hidden="true" /> : null}
            {busy ? "Connecting…" : "Connect"}
            {busy ? null : <Icon name="chevronRight" size={19} />}
          </button>
          {busy ? (
            <div className="mobile-connect-pending">
              <span role="status">Waiting for the server</span>
              <button
                type="button"
                onClick={() => {
                  setCredential("");
                  onCancel();
                }}
              >
                Cancel
              </button>
            </div>
          ) : (
            <p className="mobile-connect-memory">
              <Icon name="shield" size={15} />
              {canRemember && remember
                ? "Disconnect to remove the saved login."
                : "Sign-in stays in memory for this app session."}
            </p>
          )}
        </form>
        <aside className="mobile-connect-help" id={`${id}-help`}>
          <Icon name="execute" size={19} />
          <div>
            <h2>{pairing ? "Get a pairing code" : "Create a server token"}</h2>
            <p>
              {pairing
                ? "Open Settings → Access → Pair a new client on your computer, or run this command."
                : "Run this on your server and paste the token it prints."}
            </p>
            <code>
              {pairing
                ? "agentcode pair --name phone"
                : "agentcode token create phone --expires-in 30d"}
            </code>
            <p>
              For workflows, select read, operate and admin in Access. Admin also grants control
              over tokens and server settings.
            </p>
          </div>
        </aside>
      </div>
    </section>
  );
}
