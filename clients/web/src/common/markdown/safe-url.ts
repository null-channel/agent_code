// Which URLs in agent output may become links. Agent output is untrusted: only absolute
// http, https and mailto URLs are kept; `javascript:`, `data:`, `vbscript:`, relative URLs
// and anything unparseable are dropped (the text stays, without a link).

const ALLOWED = new Set(["http:", "https:", "mailto:"]);

/** The URL to link to, or null when it must not become a link. */
export function safeUrl(url: string | null | undefined): string | null {
  if (typeof url !== "string") return null;
  // Browsers ignore leading control characters and whitespace in href; so does the check.
  // biome-ignore lint/suspicious/noControlCharactersInRegex: stripping control characters is the point.
  const trimmed = url.replace(/^[\u0000- ]+|[\u0000- ]+$/g, "");
  if (trimmed === "") return null;
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }
  return ALLOWED.has(parsed.protocol) ? parsed.href : null;
}

/** Attributes every link to outside content gets: a new tab, no opener, no referrer. */
export const EXTERNAL_LINK = {
  target: "_blank",
  rel: "noopener noreferrer nofollow",
} as const;
