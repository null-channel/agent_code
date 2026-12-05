// A small app for the engine's tests: the real frame on a test server, with a feature whose
// pages mark a pane and its rows, register keys and commands, open a dialog, fill the
// bottom line's slot and supply a row model, as the views of K2 to K4 will.

import { ValueStore } from "@agentcode/client";
import type { AgentInfo, Project, ProjectId } from "@agentcode/protocol";
import { useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Dialog } from "../common/components/Dialog";
import { Tooltip } from "../common/components/Tooltip";
import { useStore } from "../common/hooks/app";
import {
  defineKeys,
  paneAttrs,
  promptAttrs,
  type RowModel,
  rowAttrs,
  useBottomLineSlot,
  useKeys,
  useRowModel,
} from "../common/hooks/keys";
import { buildRegistry } from "../extensions/registry";
import { defineFeature } from "../extensions/types";
import { FakeServer } from "../test/fake-server";
import { renderApp, savedServer } from "../test/render";

export const rowsStore = new ValueStore<readonly string[]>(["a", "b", "c", "d", "e"]);

export const DEMO_KEYS = defineKeys({
  section: "Demo list",
  keys: {
    x: "Mark the row",
    a: "Answer, while there is a question",
    "<Esc>": "Leave the list",
  },
  commands: {
    "<number>": "Go to that row",
    pick: { args: "<fruit>", help: "Pick a fruit" },
  },
});

export const marks: string[] = [];
export const asked = { open: false };

function DemoList() {
  const rows = useStore(rowsStore);
  const pane = useRef<HTMLDivElement>(null);
  const [dialog, setDialog] = useState(false);
  const slot = useBottomLineSlot();
  useKeys(
    DEMO_KEYS,
    {
      keys: {
        x: ({ row, say }) => {
          if (row === null) return false;
          marks.push(row.getAttribute("data-keys-row") ?? "");
          say(`marked ${row.getAttribute("data-keys-row")}`);
          return true;
        },
        a: { when: () => asked.open, run: ({ say }) => say("answered") },
        "<Esc>": ({ say }) => say("left the list"),
      },
      commands: {
        "<number>": ({ args }) => {
          pane.current?.querySelectorAll<HTMLElement>("[data-keys-row]")[Number(args) - 1]?.focus();
        },
        pick: {
          run: ({ args, say }) => say(`picked ${args}`),
          complete: () => ["apple", "apricot", "banana"],
        },
      },
    },
    { scope: pane },
  );
  const strip = <span data-testid="demo-strip">Usage strip</span>;
  return (
    <div className="flex">
      <div ref={pane} {...paneAttrs("demo")} data-testid="demo-pane">
        {rows.map((r) => (
          <div key={r} {...rowAttrs(r)} data-testid={`row-${r}`}>
            <a href={`#/demo/${r}`}>Open {r}</a>
          </div>
        ))}
      </div>
      <div {...paneAttrs("other")} data-testid="other-pane">
        <div {...rowAttrs("o1")}>One</div>
        <div {...rowAttrs("o2")}>Two</div>
        <div {...rowAttrs("o3")}>
          <input aria-label="Row field" />
        </div>
      </div>
      <button type="button" onClick={() => setDialog(true)}>
        Open dialog
      </button>
      <Tooltip text="Tuesday 1 December 2026, 10:00">
        <button type="button">Yesterday</button>
      </Tooltip>
      <label>
        Note
        <input aria-label="Note" />
      </label>
      <textarea aria-label="Prompt" {...promptAttrs} />
      {slot !== null ? createPortal(strip, slot) : strip}
      <Dialog open={dialog} onClose={() => setDialog(false)} title="Read this">
        <p>Body</p>
        <button type="button">Inside</button>
      </Dialog>
    </div>
  );
}

/** A pane drawing 3 of its 100 rows, near the one asked for, with a row model. */
function VirtualPane() {
  const ids = Array.from({ length: 100 }, (_, i) => `r${i}`);
  const [start, setStart] = useState(0);
  const pane = useRef<HTMLDivElement>(null);
  const waiting = useRef<{ id: string; resolve: (el: HTMLElement | null) => void } | null>(null);
  const model: RowModel = {
    step: (from, n) => ids[Math.max(0, Math.min(99, ids.indexOf(from) + n))] ?? null,
    first: () => "r0",
    last: () => "r99",
    reveal: (id) => {
      const at = ids.indexOf(id);
      const found = pane.current?.querySelector<HTMLElement>(`[data-keys-row="${id}"]`);
      if (found != null) return found;
      setStart(Math.max(0, Math.min(97, at - 1)));
      return new Promise((resolve) => {
        waiting.current = { id, resolve };
      });
    },
  };
  useRowModel(pane, model);
  useLayoutEffect(() => {
    const w = waiting.current;
    if (w === null) return;
    waiting.current = null;
    w.resolve(pane.current?.querySelector<HTMLElement>(`[data-keys-row="${w.id}"]`) ?? null);
  });
  return (
    <div ref={pane} {...paneAttrs("virtual")} data-testid="virtual-pane">
      {ids.slice(start, start + 3).map((id) => (
        <div key={id} {...rowAttrs(id)}>
          {id}
        </div>
      ))}
    </div>
  );
}

const demo = defineFeature({
  id: "demo",
  routes: [
    { path: "/demo", title: "Demo", component: DemoList },
    { path: "/virtual", title: "Virtual", component: VirtualPane },
    { path: "/usage", title: "Usage", component: () => <p>Usage page</p> },
  ],
});

const PROJECT: Project = {
  id: "prj_0001" as ProjectId,
  name: "webapp",
  root: "/home/me/webapp",
  git: true,
  created_at: "2026-01-01T00:00:00.000Z",
};

const AGENT = {
  id: "helper",
  name: "Helper",
  driver: "x",
  availability: "available",
  capabilities: {},
  config: [],
  models: [],
} as unknown as AgentInfo;

/** Renders the app at `hash` with the demo feature. */
export function renderKeysApp(hash = "#/demo", options: { storage?: Storage } = {}) {
  rowsStore.set(["a", "b", "c", "d", "e"]);
  marks.length = 0;
  asked.open = false;
  window.location.hash = hash;
  const server = new FakeServer();
  server.handler = (req) => {
    switch (req.method) {
      case "project/list":
        return { projects: [PROJECT] };
      case "agent/list":
        return { agents: [AGENT] };
      case "session/list":
        return { items: [] };
      default:
        return {};
    }
  };
  return renderApp({
    connectorFor: server.connectorFor,
    saved: [savedServer("act_good")],
    registry: buildRegistry({ "../features/demo/index.tsx": { feature: demo } }),
    ...(options.storage !== undefined ? { storage: options.storage } : {}),
  });
}
