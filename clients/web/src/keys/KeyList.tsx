// The key list: sections of keys and `:` commands, with a filter. The help (`?`) shows the
// keys live where the cursor is first; Settings > Keyboard shows them all.

import { Fragment, useId } from "react";
import { inputClass } from "../common/components/Field";
import { filterSections, type HelpSection } from "./help";

export function KeyFilter({
  value,
  onChange,
  autoFocus,
}: {
  readonly value: string;
  readonly onChange: (value: string) => void;
  readonly autoFocus?: boolean;
}) {
  const id = useId();
  return (
    <div className="flex items-center gap-2">
      <label htmlFor={id} className="sr-only">
        Filter the keys
      </label>
      <input
        id={id}
        type="search"
        className={inputClass}
        placeholder="Filter"
        value={value}
        // biome-ignore lint/a11y/noAutofocus: the help opens to type a filter at once.
        autoFocus={autoFocus}
        onChange={(e) => onChange(e.currentTarget.value)}
        data-testid="key-filter"
      />
    </div>
  );
}

function Keys({ keys }: { readonly keys: string }) {
  return (
    <kbd className="rounded border border-line bg-raised px-1.5 py-0.5 font-mono text-xs whitespace-nowrap">
      {keys}
    </kbd>
  );
}

// Keep this first screen short. Each row names its source section so a key reused in
// another context (notably h, l and Enter) cannot supply the wrong binding.
const ESSENTIALS = [
  {
    title: "Navigation",
    rows: [
      { section: "Moving in any pane", keys: ["j", "k"], label: "Next / previous row" },
      { section: "Moving in any pane", keys: ["Enter"], label: "Open the selected row" },
      { section: "Anywhere", keys: ["i"], label: "Focus the prompt or text field" },
      { section: "Page history", keys: ["Ctrl-o", "Ctrl-i"], label: "Back / forward" },
      { section: "Page history", keys: ["Ctrl-^"], label: "Toggle last two pages (Ctrl-6)" },
      { section: "Sessions", keys: ["gs"], label: "Switch sessions" },
      { section: "Sessions", keys: ["gj", "gk"], label: "Hold g to browse sessions" },
      {
        section: "Sessions",
        keys: ["gh", "gl"],
        label: "Hold g to browse sessions needing attention",
      },
      { section: "Sessions", keys: ["]m", "[m"], label: "Next / previous computer" },
    ],
  },
  {
    title: "Panels and tabs",
    rows: [
      { section: "Anywhere", keys: ["h", "l"], label: "Move to the left / right pane" },
      { section: "Sessions", keys: ["gb"], label: "Show / hide the project sidebar" },
      { section: "Session", keys: ["gc"], label: "Show / hide conversation changes" },
      { section: "Session", keys: ["gt", "gT"], label: "Next / previous session tab" },
    ],
  },
];

export function ShortcutReference({
  sections,
  filter,
}: {
  readonly sections: readonly HelpSection[];
  readonly filter: string;
}) {
  const query = filter.trim().toLowerCase();
  const results = filterSections(sections, filter);
  // An ordinary search goes straight to the complete reference. Searching for one of
  // the group names also finds its shortcuts (for example, "navigation").
  const groups = ESSENTIALS.map((group) => ({
    ...group,
    rows: group.rows.filter(
      (row) =>
        (group.title.toLowerCase().includes(query) ||
          (results.length === 0 && row.label.toLowerCase().includes(query))) &&
        sections.some(
          (s) =>
            s.title === row.section &&
            row.keys.every((key) => s.keys.some((entry) => entry.keys === key)),
        ),
    ),
  })).filter((group) => group.rows.length > 0);
  return (
    <>
      {groups.length > 0 && (
        <div className="grid gap-x-6 gap-y-3 border-b border-line pb-3 sm:grid-cols-2">
          {groups.map((group) => (
            <section key={group.title} aria-label={group.title}>
              <h3 className="mb-2 text-sm font-semibold">{group.title}</h3>
              <dl className="grid grid-cols-[auto_1fr] items-baseline gap-x-3 gap-y-2 text-sm">
                {group.rows.map((row) => (
                  <Fragment key={row.label}>
                    <dt className="flex items-center gap-1">
                      {row.keys.map((key, index) => (
                        <Fragment key={key}>
                          {index > 0 && <span className="text-xs text-muted">/</span>}
                          <Keys keys={key} />
                        </Fragment>
                      ))}
                    </dt>
                    <dd>{row.label}</dd>
                  </Fragment>
                ))}
              </dl>
            </section>
          ))}
        </div>
      )}
      {query === "" && <h3 className="text-base font-semibold">All shortcuts</h3>}
      {(results.length > 0 || groups.length === 0) && <KeyList sections={results} />}
    </>
  );
}

function KeyList({ sections }: { readonly sections: readonly HelpSection[] }) {
  if (sections.length === 0) {
    return <p className="text-sm text-muted">No keys match.</p>;
  }
  const firstElsewhere = sections.findIndex((s) => !s.here);
  const anyHere = sections.some((s) => s.here);
  return (
    <div className="flex flex-col gap-4" data-testid="key-list">
      {sections.map((s, i) => (
        <Fragment key={`${s.here ? "h" : "e"}:${s.title}`}>
          {anyHere && i === firstElsewhere ? <hr className="border-line" /> : null}
          <section aria-label={s.title} data-here={s.here ? "" : undefined}>
            <h3 className="mb-1 text-sm font-semibold">{s.title}</h3>
            <table className="w-full text-sm">
              <tbody>
                {s.keys.map((e) => (
                  <tr key={`${e.keys}:${e.help}`} className="align-top">
                    <td className="w-32 py-0.5 pr-3">
                      <Keys keys={e.keys} />
                    </td>
                    <td className="py-0.5">
                      {e.help}
                      {e.browser ? (
                        <span className="text-muted"> (desktop app; a browser keeps this key)</span>
                      ) : null}
                    </td>
                  </tr>
                ))}
                {s.commands.map((c) => (
                  <tr key={`:${c.name}`} className="align-top">
                    <td className="w-32 py-0.5 pr-3">
                      <Keys keys={`:${c.name === "<number>" ? "<n>" : c.name}`} />
                    </td>
                    <td className="py-0.5">
                      {c.args !== "" ? (
                        <span className="mr-2 font-mono text-xs text-muted">{c.args}</span>
                      ) : null}
                      {c.help}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </section>
        </Fragment>
      ))}
    </div>
  );
}
