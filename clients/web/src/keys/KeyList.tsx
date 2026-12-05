// The key list: sections of keys and `:` commands, with a filter. The help (`?`) shows the
// keys live where the cursor is first; Settings > Keyboard shows them all.

import { Fragment, useId } from "react";
import { inputClass } from "../common/components/Field";
import type { HelpSection } from "./help";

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

export function KeyList({ sections }: { readonly sections: readonly HelpSection[] }) {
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
