// The theme switch: follow the system, or force light or dark.

import { Menu } from "../common/components/Menu";
import { useApp, useStore } from "../common/hooks/app";
import { Icon } from "../common/icons/icons";
import type { ThemePreference } from "./theme";

const CHOICES: readonly [ThemePreference, string][] = [
  ["system", "System"],
  ["light", "Light"],
  ["dark", "Dark"],
];

export function ThemeMenu({ above }: { above: boolean }) {
  const { theme } = useApp();
  const state = useStore(theme);
  return (
    <Menu
      ariaLabel={`Theme: ${state.preference}`}
      align="end"
      above={above}
      triggerClassName="inline-flex h-8 w-8 items-center justify-center rounded-md hover:bg-raised"
      label={
        <Icon
          name={
            state.preference === "system" ? "monitor" : state.resolved === "dark" ? "moon" : "sun"
          }
        />
      }
      items={CHOICES.map(([value, label]) => ({
        id: value,
        label,
        checked: state.preference === value,
        onSelect: () => theme.set(value),
      }))}
    />
  );
}
