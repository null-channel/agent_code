// Links in agent output, opened in the person's default browser (or mail program) by the
// shell. The web app hands every click on such a link to `LinkOpener.open` (its `openLink`
// option); the shell's `open_link` command checks the address (http, https and mailto only;
// no control characters or credentials) and either opens it or answers with the exact
// address to show first: when the link's text is not that address, or its host is not plain
// ASCII (shown in punycode). The person then sees that address in `LinkConfirm` and, if they
// choose to open it, exactly that address goes back with `confirmed`; the shell opens it only
// if it is still the address it asked to show.

import { type ReadableStore, ValueStore } from "@agentcode/client";
import { type ExternalLink, useFocusTrap } from "@agentcode/web";
import { useEffect, useId, useRef, useState, useSyncExternalStore } from "react";
import { errorText, type Host } from "./host";

/** Why the shell wants the address shown first (`Reason` in src-tauri/src/external.rs). */
export type LinkReason = "text_differs" | "non_ascii_host";

/** `open_link`'s answer (`Outcome` in src-tauri/src/external.rs). */
export type LinkOutcome =
  | { readonly kind: "opened"; readonly url: string }
  | {
      readonly kind: "confirm";
      readonly url: string;
      readonly host: string | null;
      readonly reasons: readonly LinkReason[];
    };

/** What the link dialog shows: nothing, an address to confirm, or why a link was not opened. */
export type LinkPrompt =
  | { readonly kind: "none" }
  | {
      readonly kind: "confirm";
      readonly url: string;
      readonly host: string | null;
      readonly reasons: readonly LinkReason[];
      readonly text: string;
      readonly busy: boolean;
      readonly error: string | null;
    }
  | { readonly kind: "refused"; readonly url: string; readonly error: string };

const NONE: LinkPrompt = { kind: "none" };

export class LinkOpener implements ReadableStore<LinkPrompt> {
  private readonly value = new ValueStore<LinkPrompt>(NONE);

  constructor(private readonly host: Host) {}

  readonly getSnapshot = (): LinkPrompt => this.value.getSnapshot();

  readonly subscribe = (listener: () => void): (() => void) => this.value.subscribe(listener);

  /** The web app's `openLink`: a person clicked a link in untrusted text. */
  readonly open = (link: ExternalLink): void => {
    this.host
      .invoke<LinkOutcome>("open_link", { url: link.url, text: link.text, confirmed: false })
      .then(
        (outcome) => {
          if (outcome.kind === "confirm") {
            this.value.set({
              kind: "confirm",
              url: outcome.url,
              host: outcome.host,
              reasons: outcome.reasons,
              text: link.text,
              busy: false,
              error: null,
            });
          }
        },
        (error: unknown) =>
          this.value.set({ kind: "refused", url: link.url, error: errorText(error) }),
      );
  };

  /** Opens the address being shown: exactly that address, confirmed. */
  confirm(): void {
    const prompt = this.getSnapshot();
    if (prompt.kind !== "confirm" || prompt.busy) return;
    this.value.set({ ...prompt, busy: true, error: null });
    this.host.invoke<LinkOutcome>("open_link", { url: prompt.url, text: "", confirmed: true }).then(
      () => this.value.set(NONE),
      (error: unknown) => this.value.set({ ...prompt, busy: false, error: errorText(error) }),
    );
  }

  dismiss(): void {
    this.value.set(NONE);
  }
}

const REASONS: Record<LinkReason, string> = {
  text_differs: "The link's text is not this address.",
  non_ascii_host:
    "Its host name has characters outside plain ASCII, which can imitate another name. It is shown as the browser will receive it.",
};

/**
 * How long the Open button stays disabled after an address is shown. The dialog appears
 * where the person's pointer may already be: without this, the second click of a double
 * click on a link (placed by the agent's text under where Open appears) would open the
 * address unread.
 */
export const ARM_DELAY_MS = 500;

const button =
  "rounded-md border border-line bg-surface px-3 py-1.5 text-sm hover:bg-raised disabled:opacity-50";

/**
 * The dialog: the full address to open, or why a link was not opened. From the keyboard it
 * behaves as the app's own dialogs: the safe button has the focus, Tab stays inside, Escape
 * (from wherever the focus is) closes it, and the focus goes back where it was.
 */
export function LinkConfirm({ opener }: { readonly opener: LinkOpener }) {
  const prompt = useSyncExternalStore(opener.subscribe, opener.getSnapshot);
  const titleId = useId();
  const panel = useRef<HTMLDivElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const shown = prompt.kind !== "none";
  useFocusTrap(shown, panel, {
    onEscape: () => opener.dismiss(),
    initialFocus: () => cancel.current,
  });
  // Armed again for every address shown.
  const showing = prompt.kind === "confirm" ? prompt.url : null;
  const [armed, setArmed] = useState<string | null>(null);
  useEffect(() => {
    if (showing === null) return;
    const timer = setTimeout(() => setArmed(showing), ARM_DELAY_MS);
    return () => clearTimeout(timer);
  }, [showing]);
  if (prompt.kind === "none") return null;
  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4">
      <div
        ref={panel}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        tabIndex={-1}
        data-desktop-link-dialog={prompt.kind}
        className="flex max-h-full w-full max-w-lg flex-col gap-3 overflow-auto rounded-lg border border-line bg-surface p-5 text-fg shadow-xl outline-none"
      >
        {prompt.kind === "confirm" ? (
          <>
            <h2 id={titleId} className="text-base font-semibold">
              {prompt.url.startsWith("mailto:")
                ? "Write to this address in your mail program?"
                : "Open this address in your browser?"}
            </h2>
            <p
              className="break-all rounded-md border border-line bg-raised p-2 font-mono text-sm"
              data-link-address=""
            >
              {prompt.url}
            </p>
            {prompt.host !== null ? (
              <p className="text-sm">
                Host: <span className="break-all font-mono font-medium">{prompt.host}</span>
              </p>
            ) : null}
            <ul className="flex list-disc flex-col gap-1 pl-5 text-sm text-muted">
              {prompt.reasons.map((r) => (
                <li key={r}>{REASONS[r]}</li>
              ))}
            </ul>
            {prompt.error !== null ? (
              <p role="alert" className="text-sm text-danger">
                It was not opened: {prompt.error}
              </p>
            ) : null}
            <div className="flex justify-end gap-2">
              <button
                ref={cancel}
                type="button"
                className={`${button} border-accent font-medium`}
                onClick={() => opener.dismiss()}
              >
                Cancel
              </button>
              <button
                type="button"
                className={button}
                disabled={prompt.busy || armed !== prompt.url}
                onClick={() => {
                  if (armed === prompt.url) opener.confirm();
                }}
              >
                Open
              </button>
            </div>
          </>
        ) : (
          <>
            <h2 id={titleId} className="text-base font-semibold">
              This link was not opened
            </h2>
            <p className="break-all font-mono text-sm">{prompt.url}</p>
            <p role="alert" className="text-sm text-danger">
              {prompt.error}
            </p>
            <div className="flex justify-end">
              <button
                ref={cancel}
                type="button"
                className={button}
                onClick={() => opener.dismiss()}
              >
                Close
              </button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}
