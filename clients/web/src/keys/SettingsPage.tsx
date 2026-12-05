// Settings > Keyboard: the switch for the Vim keys (on by default), the switch for the list
// of what can follow a prefix key (off by default), and every key and command.

import { useId, useMemo, useState } from "react";
import { useApp, useStore } from "../common/hooks/app";
import type { SettingsPage } from "../extensions/types";
import { OWN_MAPS } from "./HelpDialog";
import { filterSections, helpSections } from "./help";
import { KeyFilter, KeyList } from "./KeyList";

function Switch({
  label,
  checked,
  onChange,
  disabled,
  testId,
}: {
  readonly label: string;
  readonly checked: boolean;
  readonly onChange: (checked: boolean) => void;
  readonly disabled?: boolean;
  readonly testId: string;
}) {
  const id = useId();
  return (
    <div className="flex items-center gap-2 text-sm">
      <input
        id={id}
        type="checkbox"
        checked={checked}
        disabled={disabled}
        onChange={(e) => onChange(e.currentTarget.checked)}
        data-testid={testId}
      />
      <label htmlFor={id} className={disabled === true ? "text-muted" : undefined}>
        {label}
      </label>
    </div>
  );
}

function KeyboardPage() {
  const { keys } = useApp();
  const settings = useStore(keys.settings);
  const [filter, setFilter] = useState("");
  const sections = useMemo(() => helpSections([], keys.allMaps(), OWN_MAPS), [keys]);
  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-2">
        <Switch
          label="Vim keys"
          checked={settings.enabled}
          onChange={(on) => keys.settings.setEnabled(on)}
          testId="keys-enabled"
        />
        <Switch
          label="After a prefix key, list what can follow it"
          checked={settings.whichKey}
          disabled={!settings.enabled}
          onChange={(on) => keys.settings.setWhichKey(on)}
          testId="keys-which-key"
        />
      </div>
      <div className="flex flex-col gap-3">
        <h3 className="text-base font-semibold">Keys</h3>
        <KeyFilter value={filter} onChange={setFilter} />
        <KeyList sections={filterSections(sections, filter)} />
      </div>
    </div>
  );
}

export const KEYBOARD_SETTINGS: SettingsPage = {
  id: "keyboard",
  title: "Keyboard",
  order: 20,
  component: KeyboardPage,
};
