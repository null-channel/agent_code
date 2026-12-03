// What an embedding application (the desktop shell) may take over from the web app: opening
// links to outside content, and wording that would be wrong inside it. In a browser neither
// is given and the app behaves as it always has: links open in a new tab, and tokens are
// said to be in this browser's local storage.

import { createContext, useContext } from "react";

/** A link to outside content a person clicked: its address and the text it showed. */
export interface ExternalLink {
  /** The address, as `safeUrl` kept it (absolute http, https or mailto). */
  readonly url: string;
  /** The link's visible text (an image's link shows `[Image: …]`). */
  readonly text: string;
}

/**
 * Sentences the embedding application supplies where the web app's own would not be true
 * there. Each one left out keeps the web app's wording (`DEFAULT_WORDING`).
 */
export interface HostWording {
  /** Where the server list and tokens are kept: the first sentence of the Servers page. */
  readonly serverStorage?: string;
  /** Where tokens are kept: the server dialog's description. */
  readonly tokenStorage?: string;
  /** What the app is called in sentences such as "the token this browser uses". */
  readonly thisClient?: string;
}

/** What the embedding application takes over; everything is optional. */
export interface HostIntegration {
  /**
   * Opens a link to outside content. Given, a click on such a link (also a middle click)
   * does nothing else: the host decides whether and how to open it. Not given, the link
   * opens in a new tab without the opener, as in any browser.
   */
  readonly openLink?: (link: ExternalLink) => void;
  readonly wording?: HostWording;
}

/** The browser's wording. */
export const DEFAULT_WORDING: Required<HostWording> = {
  serverStorage: "Servers and their tokens are kept in this browser's local storage only.",
  tokenStorage: "Tokens are kept in this browser's local storage only.",
  thisClient: "this browser",
};

const NONE: HostIntegration = {};

/** Provided by `App` from its options; empty outside it (a plain browser). */
export const HostContext = createContext<HostIntegration>(NONE);

/** What the embedding application took over, if anything. */
export function useHost(): HostIntegration {
  return useContext(HostContext);
}

/** The wording to use: the host's where it gave one, else the browser's. */
export function useWording(): Required<HostWording> {
  const wording = useContext(HostContext).wording;
  return wording === undefined ? DEFAULT_WORDING : { ...DEFAULT_WORDING, ...wording };
}
