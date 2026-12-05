// The key notation and the sequence parser, alone.

import { describe, expect, it } from "vitest";
import { parseKeys, showKeys, tokenOf } from "./notation";
import { SequenceParser } from "./parser";

const press = (
  key: string,
  mods: Partial<Record<"ctrl" | "shift" | "alt" | "meta", boolean>> = {},
) =>
  tokenOf({
    key,
    ctrlKey: mods.ctrl === true,
    shiftKey: mods.shift === true,
    altKey: mods.alt === true,
    metaKey: mods.meta === true,
  });

describe("tokenOf", () => {
  it("names keys as Vim writes them", () => {
    expect(press("j")).toBe("j");
    expect(press("G", { shift: true })).toBe("G");
    expect(press(":", { shift: true })).toBe(":");
    expect(press("Enter")).toBe("<CR>");
    expect(press("Escape")).toBe("<Esc>");
    expect(press(" ")).toBe("<Space>");
    expect(press("d", { ctrl: true })).toBe("<C-d>");
    expect(press("W", { ctrl: true, shift: true })).toBe("<C-S-w>");
    expect(press("^", { ctrl: true, shift: true })).toBe("<C-^>");
    expect(press("6", { ctrl: true, shift: true })).toBe("<C-^>");
    // As most people type it in Vim: without Shift.
    expect(press("6", { ctrl: true })).toBe("<C-^>");
  });

  it("reads Ctrl-[ as Esc", () => {
    expect(press("[", { ctrl: true })).toBe("<Esc>");
  });

  it("leaves Alt, Super and lone modifiers alone", () => {
    expect(press("j", { alt: true })).toBeNull();
    expect(press("j", { meta: true })).toBeNull();
    expect(press("Shift", { shift: true })).toBeNull();
    expect(press("Control", { ctrl: true })).toBeNull();
    expect(press("Dead")).toBeNull();
    expect(press("Process")).toBeNull();
  });
});

describe("parseKeys and showKeys", () => {
  it("splits written keys into tokens", () => {
    expect(parseKeys("gg")).toEqual(["g", "g"]);
    expect(parseKeys("<C-w>h")).toEqual(["<C-w>", "h"]);
    expect(parseKeys("<c-W>p")).toEqual(["<C-W>", "p"]);
    expect(parseKeys("<cr>")).toEqual(["<CR>"]);
    expect(parseKeys("]s")).toEqual(["]", "s"]);
    expect(parseKeys("<")).toEqual(["<"]);
    expect(parseKeys("<<")).toEqual(["<", "<"]);
  });

  it("shows keys to people", () => {
    expect(showKeys("gg")).toBe("gg");
    expect(showKeys("<C-w>h")).toBe("Ctrl-w h");
    expect(showKeys("<C-d>")).toBe("Ctrl-d");
    expect(showKeys("<CR>")).toBe("Enter");
    expect(showKeys("g?")).toBe("g?");
  });
});

type B = { readonly keys: readonly string[]; readonly name: string; readonly decline?: boolean };

function parserOver(bindings: readonly B[]) {
  const parser = new SequenceParser<B>();
  const ran: { name: string; count: number | null }[] = [];
  const feed = (token: string) =>
    parser.feed(
      token,
      (keys) => {
        const starts = (b: B) => keys.every((k, i) => b.keys[i] === k);
        return {
          exact: bindings.filter((b) => b.keys.length === keys.length && starts(b)),
          longer: bindings.some((b) => b.keys.length > keys.length && starts(b)),
        };
      },
      (b, count) => {
        if (b.decline === true) return false;
        ran.push({ name: b.name, count });
        return true;
      },
    ).kind;
  return { parser, ran, feed };
}

describe("SequenceParser", () => {
  const bindings: B[] = [
    { keys: ["j"], name: "down" },
    { keys: ["g", "g"], name: "top" },
    { keys: ["g", "t"], name: "tab" },
    { keys: ["G"], name: "bottom" },
    { keys: ["<C-w>", "h"], name: "left" },
  ];

  it("runs a single key at once", () => {
    const p = parserOver(bindings);
    expect(p.feed("j")).toBe("ran");
    expect(p.ran).toEqual([{ name: "down", count: null }]);
  });

  it("waits for a sequence's next key for as long as it takes", () => {
    const p = parserOver(bindings);
    expect(p.feed("g")).toBe("pending");
    expect(p.parser.pending()).toEqual(["g"]);
    expect(p.feed("g")).toBe("ran");
    expect(p.ran).toEqual([{ name: "top", count: null }]);
    expect(p.parser.isPending()).toBe(false);
  });

  it("reads counts before a key or a sequence", () => {
    const p = parserOver(bindings);
    expect(p.feed("5")).toBe("pending");
    expect(p.feed("j")).toBe("ran");
    expect(p.feed("3")).toBe("pending");
    expect(p.feed("g")).toBe("pending");
    expect(p.parser.pending()).toEqual(["3", "g"]);
    expect(p.feed("t")).toBe("ran");
    expect(p.feed("1")).toBe("pending");
    expect(p.feed("2")).toBe("pending");
    expect(p.feed("G")).toBe("ran");
    expect(p.ran.map((r) => r.count)).toEqual([5, 3, 12]);
  });

  it("does not start a count with 0", () => {
    const p = parserOver(bindings);
    expect(p.feed("0")).toBe("none");
    expect(p.feed("1")).toBe("pending");
    expect(p.feed("0")).toBe("pending");
    expect(p.feed("j")).toBe("ran");
    expect(p.ran[0]?.count).toBe(10);
  });

  it("drops a half-typed sequence on Esc, and leaves a lone Esc alone", () => {
    const p = parserOver(bindings);
    expect(p.feed("<Esc>")).toBe("none");
    p.feed("2");
    p.feed("<C-w>");
    expect(p.feed("<Esc>")).toBe("dropped");
    expect(p.parser.isPending()).toBe(false);
    expect(p.feed("h")).toBe("none");
    expect(p.ran).toEqual([]);
  });

  it("drops a sequence that nothing completes, and lets an unbound key through", () => {
    const p = parserOver(bindings);
    p.feed("g");
    expect(p.feed("x")).toBe("dropped");
    expect(p.feed("x")).toBe("none");
  });

  it("tries the next binding when one declines", () => {
    const p = parserOver([
      { keys: ["a"], name: "first", decline: true },
      { keys: ["a"], name: "second" },
    ]);
    expect(p.feed("a")).toBe("ran");
    expect(p.ran).toEqual([{ name: "second", count: null }]);
  });

  it("leaves the key to the page when every binding declines", () => {
    const p = parserOver([{ keys: ["a"], name: "only", decline: true }]);
    expect(p.feed("a")).toBe("none");
  });
});
