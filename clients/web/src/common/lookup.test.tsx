// Words that come from an agent, a server or a project's files are looked up in tables. A
// plain object also answers to `constructor`, `toString` and `__proto__`; none of those may
// reach the page as a function or an object, where drawing them would fail.

import type { ItemStatus, Question, SessionStatus, ToolKind } from "@agentcode/protocol";
import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { optionDoes, optionStyle } from "../features/composer/PermissionBody";
import { modeLabel } from "../features/composer/Pickers";
import { buildAnswers } from "../features/composer/QuestionForm";
import { ChangeBadge, changeLabel } from "../features/review/diff/DiffView";
import { languageOf } from "../features/review/diff/language";
import { availabilityLabel, modesLine } from "../features/review/settings/capabilities";
import { purposeLabel } from "../features/review/usage/TurnsPanel";
import { ItemStatusText, itemStatusLabel } from "../features/timeline/parts";
import { StatusDot, statusLabel } from "./components/StatusBadge";
import { toolKindIcon, toolKindLabel } from "./icons/icons";
import { own } from "./lookup";

const INHERITED = ["__proto__", "constructor", "toString", "hasOwnProperty", "valueOf"];

describe("own", () => {
  it("answers to the table's own keys only", () => {
    const table = { idle: "Idle" };
    expect(own(table, "idle")).toBe("Idle");
    expect(own(table, "other")).toBeUndefined();
    for (const name of INHERITED) expect(own(table, name)).toBeUndefined();
  });

  it("finds an own key that is spelled like an inherited one", () => {
    const table = Object.fromEntries([["__proto__", "kept"]]);
    expect(own(table, "__proto__")).toBe("kept");
  });
});

describe("labels for words from outside", () => {
  it.each(INHERITED)("show %s as it is, as text", (name) => {
    expect(statusLabel(name as SessionStatus)).toBe(name);
    expect(itemStatusLabel(name as ItemStatus)).toBe(name);
    expect(modeLabel(name)).toBe(name);
    expect(changeLabel(name)).toBe(name);
    expect(availabilityLabel(name)).toBe(name);
    expect(purposeLabel(name)).toBe(name);
    expect(toolKindLabel(name as ToolKind)).toBe(name);
    expect(toolKindIcon(name as ToolKind)).toBe("tool");
    expect(optionStyle(name)).toEqual({ variant: "secondary" });
    expect(optionDoes({ id: "o", kind: name, label: "Go" } as never)).toBe(`kind: ${name}`);
    expect(modesLine({ permission_modes: [name] } as never)).toBe(name);
  });

  it.each(INHERITED)("take no language from a file named %s", (name) => {
    expect(languageOf(`src/${name}`)).toBeUndefined();
    expect(languageOf(`src/file.${name}`)).toBeUndefined();
  });

  it.each(INHERITED)("draw a status of %s without failing", (name) => {
    const { container } = render(
      <div>
        <StatusDot status={name as SessionStatus} />
        <ItemStatusText status={name as ItemStatus} />
        <ChangeBadge change={name} />
      </div>,
    );
    expect(container.textContent).toContain(name);
    expect(container.innerHTML).not.toContain("[object");
    expect(container.innerHTML).not.toContain("function");
  });
});

describe("answers to an agent's questions", () => {
  it.each(INHERITED)("keep the answer to a question whose id is %s", (id) => {
    const q = {
      id,
      text: "Which?",
      multi: false,
      allow_other: true,
      options: [{ id: "a", label: "A" }],
    } as unknown as Question;
    const chosen = Object.fromEntries([[id, ["a"]]]);
    const texts = Object.fromEntries([[id, "more"]]);
    const answers = buildAnswers([q], chosen, texts);
    expect(Object.hasOwn(answers, id)).toBe(true);
    expect(JSON.parse(JSON.stringify(answers))[id]).toEqual({ option_ids: ["a"], text: "more" });
    // Nothing chosen yet: no answer, and no failure.
    expect(buildAnswers([q], {}, {})).toEqual({});
  });
});
