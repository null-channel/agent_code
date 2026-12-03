// A link to outside content from untrusted text. Only an address `safeUrl` keeps becomes a
// link; anything else stays plain text. In a browser it opens in a new tab without the
// opener or a referrer. When the embedding application takes links over (`openLink`, see
// common/host.ts), every activation (a click, Enter, a middle click) goes to it instead and
// the page itself opens nothing.

import type { MouseEvent, ReactNode } from "react";
import { useHost } from "../host";
import { EXTERNAL_LINK, safeUrl } from "./safe-url";

export interface UntrustedLinkProps {
  /** The address as the untrusted text gave it. */
  readonly href: string | null | undefined;
  readonly children?: ReactNode;
}

export function UntrustedLink({ href, children }: UntrustedLinkProps) {
  const { openLink } = useHost();
  const url = safeUrl(href);
  if (url === null) return <span data-unsafe-link="">{children}</span>;
  if (openLink === undefined) {
    return (
      <a href={url} {...EXTERNAL_LINK}>
        {children}
      </a>
    );
  }
  const take = (e: MouseEvent<HTMLAnchorElement>) => {
    e.preventDefault();
    openLink({ url, text: e.currentTarget.textContent ?? "" });
  };
  return (
    <a
      href={url}
      {...EXTERNAL_LINK}
      data-host-link=""
      onClick={take}
      onAuxClick={(e) => {
        // The middle button; the right one keeps its menu.
        if (e.button === 1) take(e);
      }}
    >
      {children}
    </a>
  );
}
