import { describe, expect, it } from "vitest";
import { commandLines } from "./commands";

describe("command display", () => {
  it("shows the conditions between pipelines and handles continuation lines", () => {
    expect(commandLines("cd src &&\n rg foo |\n head -10 ||\n echo missing;\n\npwd")).toEqual([
      { prompt: "$", text: "cd src" },
      { prompt: "&&", text: "rg foo |\n head -10" },
      { prompt: "||", text: "echo missing" },
      { prompt: "$", text: "pwd" },
    ]);
  });

  it("keeps quoted, escaped and nested separators with their command", () => {
    const commands = [
      "rg 'a;b||c' file",
      'printf "%s" "$(echo "a;b"; pwd)"',
      "echo a\\;b",
      "(cd src && ls)",
      "echo `pwd; date`",
      "sh -c 'foo && bar'",
    ];
    expect(commandLines(commands.join("\n")).map((line) => line.text)).toEqual(commands);
  });

  it("decodes the outer quotes of a shell script only", () => {
    expect(commandLines(String.raw`/bin/bash -lc "echo \"a;b\"; pwd"`)).toEqual([
      { prompt: "$", text: 'echo "a;b"' },
      { prompt: "$", text: "pwd" },
    ]);
    expect(commandLines(`sh -c 'rg '"'"'a;b'"'"' file'`)).toEqual([
      { prompt: "$", text: "rg 'a;b' file" },
    ]);
  });

  it.each([
    "sh -c 'one; two' arg",
    "bash -c 'one; two' 'three'",
    "echo 'one; two'",
    "if test -f a; then cat a; fi",
    "cat <<EOF\nx;y\nEOF\npwd",
    "pwd # note; comment\nls",
    "echo first; echo 'unfinished",
    "echo first &&",
    "pwd; ".repeat(500),
  ])("keeps ambiguous or complex input intact: %.32s", (command) => {
    expect(commandLines(command)).toEqual([{ prompt: "$", text: command }]);
  });
});
