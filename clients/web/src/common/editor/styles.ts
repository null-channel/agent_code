// CodeMirror's own styles under a strict content security policy. CodeMirror (through
// `style-mod`) writes its base styles, and Vim's block cursor, as the text of a `<style>`
// element in the document's head. The desktop app's policy is `style-src 'self'`: the
// browser ignores that text, and the editor would be drawn without them. The policy is
// not loosened; the rules are copied into a constructed style sheet instead, which the
// policy does not govern (it covers style elements and attributes, not the CSSOM).
//
// Where nothing blocks the element (a browser without such a policy, the tests), nothing is
// copied.

/** The element `style-mod` keeps CodeMirror's rules in, if it is in `doc`. */
function editorStyleTag(doc: Document): HTMLStyleElement | null {
  for (const el of doc.head.querySelectorAll("style")) {
    if (el.textContent?.includes(".cm-") === true) return el;
  }
  return null;
}

/** Whether the browser ignored the element's text (no rules came of it). */
function blocked(tag: HTMLStyleElement): boolean {
  const sheet = tag.sheet;
  if (sheet === null) return true;
  try {
    return sheet.cssRules.length === 0;
  } catch {
    return true;
  }
}

let copy: CSSStyleSheet | null = null;
let watching: HTMLStyleElement | null = null;
let observer: MutationObserver | null = null;

function sync(doc: Document, tag: HTMLStyleElement): void {
  if (!blocked(tag)) return;
  const win = doc.defaultView;
  if (win === null || typeof win.CSSStyleSheet !== "function") return;
  if (copy === null) {
    const sheet = new win.CSSStyleSheet();
    if (typeof sheet.replaceSync !== "function") return;
    copy = sheet;
  }
  copy.replaceSync(tag.textContent ?? "");
  if (!doc.adoptedStyleSheets.includes(copy)) {
    doc.adoptedStyleSheets = [...doc.adoptedStyleSheets, copy];
  }
}

/**
 * Makes CodeMirror's styles hold in `doc` when a content security policy keeps them out.
 * Call after an editor is created (its styles are mounted then); it follows later changes.
 */
export function keepEditorStyles(doc: Document): void {
  const tag = editorStyleTag(doc);
  if (tag === null) return;
  sync(doc, tag);
  if (watching === tag) return;
  observer?.disconnect();
  watching = tag;
  const win = doc.defaultView;
  if (win === null || typeof win.MutationObserver !== "function") return;
  // `style-mod` rewrites the element's text when another editor part adds styles.
  observer = new win.MutationObserver(() => sync(doc, tag));
  observer.observe(tag, { childList: true, characterData: true, subtree: true });
}
