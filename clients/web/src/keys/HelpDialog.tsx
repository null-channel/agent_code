// The help (`?`, `g?`, `:help`, `:keys`): the keys for where the cursor is, then all the
// others, with a filter. Built from what is defined and registered, nothing written here.

import { useMemo, useState, useSyncExternalStore } from "react";
import { Dialog } from "../common/components/Dialog";
import { useStore } from "../common/hooks/app";
import { ANYWHERE_KEYS, DIALOG_KEYS, MOVING_KEYS } from "./builtin";
import type { KeyEngine } from "./engine";
import { filterSections, helpSections } from "./help";
import { KeyFilter, KeyList } from "./KeyList";

/** The engine's own maps, whose commands a view's map may stand in for. */
export const OWN_MAPS: ReadonlySet<number> = new Set([
  ANYWHERE_KEYS.id,
  MOVING_KEYS.id,
  DIALOG_KEYS.id,
]);

export function HelpDialog({ engine }: { readonly engine: KeyEngine }) {
  const ui = useStore(engine.ui);
  const help = ui.help;
  if (help === null) return null;
  return <HelpBody engine={engine} initial={help.filter} context={help.context} />;
}

function HelpBody({
  engine,
  initial,
  context,
}: {
  readonly engine: KeyEngine;
  readonly initial: string;
  readonly context: HTMLElement | null;
}) {
  const [filter, setFilter] = useState(initial);
  // Redraw when views come and go while it is open.
  const version = useSyncExternalStore(
    (l) => engine.registry.subscribe(l),
    () => engine.registry.all().length,
  );
  const sections = useMemo(() => {
    void version;
    return helpSections(engine.liveMaps(context), engine.allMaps(), OWN_MAPS);
  }, [engine, context, version]);
  return (
    <Dialog open onClose={() => engine.closeHelp()} title="Keys" wide>
      <div className="flex flex-col gap-3">
        <KeyFilter value={filter} onChange={setFilter} autoFocus />
        <KeyList sections={filterSections(sections, filter)} />
      </div>
    </Dialog>
  );
}
