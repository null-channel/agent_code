// What the one new-project field holds, read from the shape of the text: a path to an
// existing directory (`/…`, `~…`), something `git clone` takes (`https://…`, `ssh://…`,
// `git@host:path`, `file://…`), or the name of a new project. Only GitHub restricts names
// to ASCII letters, digits, `.`, `-` and `_`. Servers without `projects.create` take only a path.

import type { RepositoryKind } from "@agentcode/protocol";

export type ProjectInput =
  | { readonly kind: "empty" }
  | { readonly kind: "path"; readonly path: string }
  | { readonly kind: "url"; readonly url: string }
  | { readonly kind: "name"; readonly name: string }
  | { readonly kind: "invalid"; readonly message: string };

/** The most bytes a project's name may have (the server's limit). */
export const NAME_MAX_BYTES = 100;

/** `scheme://rest`: any URL `git clone` takes, `file://` included. */
const URL_FORM = /^[A-Za-z][A-Za-z0-9+.-]*:\/\/\S+$/;
/** `[user@]host:path`, git's scp-like form: a `:` before any `/`, no white space. */
const SCP_FORM = /^(?:[^\s@/:]+@)?[^\s@/:]+:[^\s]+$/;
const GITHUB_NAME = /^[A-Za-z0-9_][A-Za-z0-9._-]*$/;

/** Reads what was typed. `canCreate`: the computer's server has `project/create`. */
export function readProjectInput(
  text: string,
  canCreate: boolean,
  repository: RepositoryKind = "local",
): ProjectInput {
  const t = text.trim();
  if (t === "") return { kind: "empty" };
  if (!canCreate || t.startsWith("/") || t.startsWith("~")) return { kind: "path", path: t };
  if (URL_FORM.test(t) || SCP_FORM.test(t)) return { kind: "url", url: t };
  // Match ProjectCreateParams.name, including the byte limit for non-ASCII names.
  if (t.startsWith("-") || t.startsWith(".")) {
    return { kind: "invalid", message: "A project name cannot start with “-” or “.”." };
  }
  if (t.includes("/") || /\p{Cc}/u.test(t)) {
    return { kind: "invalid", message: "A project name cannot contain “/” or control characters." };
  }
  if (new TextEncoder().encode(t).length > NAME_MAX_BYTES) {
    return { kind: "invalid", message: `A project name can be at most ${NAME_MAX_BYTES} bytes.` };
  }
  if (repository === "github" && !GITHUB_NAME.test(t)) {
    return {
      kind: "invalid",
      message:
        "GitHub repository names can only contain English letters, digits, “.”, “-” and “_”.",
    };
  }
  return { kind: "name", name: t };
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
