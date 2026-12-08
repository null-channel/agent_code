import { describe, expect, it } from "vitest";
import { projectAction, readProjectInput } from "./project-input";

describe("readProjectInput", () => {
  it("reads a path from its first character", () => {
    expect(readProjectInput("/home/me/app", true)).toEqual({ kind: "path", path: "/home/me/app" });
    expect(readProjectInput("~/code/app", true)).toEqual({ kind: "path", path: "~/code/app" });
    expect(readProjectInput("~", true)).toEqual({ kind: "path", path: "~" });
    expect(readProjectInput("  /srv/x  ", true)).toEqual({ kind: "path", path: "/srv/x" });
  });

  it("reads what git clone takes as a repository", () => {
    for (const url of [
      "https://github.com/me/app.git",
      "http://git.example.com/app",
      "ssh://git@host:2222/me/app.git",
      "git://host/app",
      "file:///srv/git/app.git",
      "git@github.com:me/app.git",
      "host:me/app",
      "me@host.example.com:app",
    ]) {
      expect(readProjectInput(url, true)).toEqual({ kind: "url", url });
    }
  });

  it("reads a name of letters, digits, dots, dashes and underscores", () => {
    for (const name of ["app", "my-app", "my_app", "app.v2", "2fa", "_x"]) {
      expect(readProjectInput(name, true)).toEqual({ kind: "name", name });
    }
  });

  it("refuses what is none of them", () => {
    for (const text of ["my app", "-app", ".app", "a/b", "app!", "ü", "a".repeat(101)]) {
      expect(readProjectInput(text, true)).toEqual({ kind: "invalid" });
    }
    expect(readProjectInput("a".repeat(100), true).kind).toBe("name");
  });

  it("reads nothing from blanks", () => {
    expect(readProjectInput("", true)).toEqual({ kind: "empty" });
    expect(readProjectInput("   ", false)).toEqual({ kind: "empty" });
  });

  it("takes everything as a path where projects cannot be created", () => {
    expect(readProjectInput("app", false)).toEqual({ kind: "path", path: "app" });
    expect(readProjectInput("git@github.com:me/app.git", false).kind).toBe("path");
  });

  it("names the work", () => {
    expect(projectAction({ kind: "name", name: "x" }).busy).toBe("Creating…");
    expect(projectAction({ kind: "url", url: "x" }).busy).toBe("Cloning…");
    expect(projectAction({ kind: "path", path: "/x" }).busy).toBe("Adding…");
  });
});
