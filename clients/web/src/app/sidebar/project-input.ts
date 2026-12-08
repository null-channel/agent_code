// What the one new-project field holds, decided by the shape of the text alone: a path to an
// existing directory (`/…`, `~…`), something `git clone` takes (`https://…`, `ssh://…`,
// `git@host:path`, `file://…`), or the name of a new project (letters, digits, `.`, `-`,
// `_`). A server that cannot create projects (`projects.create` absent) takes only a path,
// so there everything typed is one, as before.

export type ProjectInput =
  | { readonly kind: "empty" }
  | { readonly kind: "path"; readonly path: string }
  | { readonly kind: "url"; readonly url: string }
  | { readonly kind: "name"; readonly name: string }
  | { readonly kind: "invalid" };

/** The most bytes a project's name may have (the server's limit). */
export const NAME_MAX_BYTES = 100;

/** `scheme://rest`: any URL `git clone` takes, `file://` included. */
const URL_FORM = /^[A-Za-z][A-Za-z0-9+.-]*:\/\/\S+$/;
/** `[user@]host:path`, git's scp-like form: a `:` before any `/`, no white space. */
const SCP_FORM = /^(?:[^\s@/:]+@)?[^\s@/:]+:[^\s]+$/;
/** A new project's name: one path component git, GitHub and the server all accept. */
const NAME_FORM = /^[A-Za-z0-9_][A-Za-z0-9._-]*$/;

/** Reads what was typed. `canCreate`: the computer's server has `project/create`. */
export function readProjectInput(text: string, canCreate: boolean): ProjectInput {
  const t = text.trim();
  if (t === "") return { kind: "empty" };
  if (!canCreate || t.startsWith("/") || t.startsWith("~")) return { kind: "path", path: t };
  if (URL_FORM.test(t) || SCP_FORM.test(t)) return { kind: "url", url: t };
  if (NAME_FORM.test(t) && new TextEncoder().encode(t).length <= NAME_MAX_BYTES) {
    return { kind: "name", name: t };
  }
  return { kind: "invalid" };
}

/** What the button does for this input, and what it says while it does it. */
export function projectAction(input: ProjectInput): {
  readonly label: string;
  readonly busy: string;
} {
  switch (input.kind) {
    case "name":
      return { label: "Create project", busy: "Creating…" };
    case "url":
      return { label: "Clone", busy: "Cloning…" };
    default:
      return { label: "Add project", busy: "Adding…" };
  }
}
