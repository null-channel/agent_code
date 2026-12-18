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

  it("allows spaces and Unicode locally but keeps GitHub's naming rules", () => {
    for (const name of ["AI Games", "app!", "ü", "ü".repeat(50)]) {
      expect(readProjectInput(`  ${name}  `, true)).toEqual({ kind: "name", name });
      expect(readProjectInput(name, true, "github").kind).toBe("invalid");
    }
  });

  it("refuses invalid folder names and enforces the UTF-8 byte limit", () => {
    for (const text of [
      "-app",
      ".app",
      "a/b",
      "a\tb",
      "a\u007fb",
      "a".repeat(101),
      "ü".repeat(51),
    ]) {
      expect(readProjectInput(text, true).kind).toBe("invalid");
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
