import { useId, useLayoutEffect, useState } from "react";
import { IconButton } from "../../common/components/Button";
import { Menu } from "../../common/components/Menu";
import { useApp } from "../../common/hooks/app";
import { defineKeys, useKeys } from "../../common/hooks/keys";
import { Icon } from "../../common/icons/icons";
import { navigate } from "../router";

const NAVIGATION_KEYS = defineKeys({
  section: "Page history",
  keys: {
    "<C-o>": "Go back one page",
    "<C-i>": "Go forward one page",
    "<C-^>": "Toggle between the last two pages (Ctrl-6)",
  },
});

// Mark the browser's hash entries so Back stays within this server and Ctrl-6
// can revisit the alternate entry without pushing another copy onto the stack.
// The frame remounts this component when the saved server or its URL changes.
function usePageHistory(path: string) {
  const id = useId();
  const scope = `${performance.timeOrigin}:${id}`;
  const [stack, setStack] = useState({ index: -1, end: -1, alternate: -1 });
  useLayoutEffect(() => {
    void path;
    const { history } = window;
    const entry = history.state?.agentcode;
    // A replaced route (e.g. changing session tabs) retains the same index.
    if (entry?.scope === scope) {
      if (entry.index !== stack.index) {
        // Keep navigation in Normal mode even when a fresh visit would focus a prompt.
        if (stack.index >= 0) history.replaceState({ ...history.state, focusMain: true }, "");
        setStack({ ...stack, index: entry.index, alternate: stack.index });
      }
      return;
    }
    const index = entry ? 0 : stack.index + 1;
    history.replaceState({ ...history.state, agentcode: { scope, index } }, "");
    setStack({ index, end: index, alternate: index === 0 ? -1 : stack.index });
  }, [path, scope, stack]);
  return stack;
}

export function Navigation({ path }: { path: string }) {
  const { registry } = useApp();
  const { index, end, alternate } = usePageHistory(path);
  const items = registry.routes.flatMap((route) =>
    route.menuIcon
      ? [
          {
            id: route.path,
            label: route.title,
            icon: route.menuIcon,
            onSelect: () => navigate(route.path),
          },
        ]
      : [],
  );
  const direct = index === 0 && items.some((item) => item.id === path);
  const back = () => {
    if (index > 0) window.history.back();
    else if (direct) navigate("/", { replace: true });
  };
  useKeys(NAVIGATION_KEYS, {
    keys: {
      "<C-o>": back,
      "<C-i>": () => {
        if (index < end) window.history.forward();
      },
      "<C-^>": ({ say }) => {
        if (alternate < 0) say("No previous page");
        else window.history.go(alternate - index);
      },
    },
  });
  return (
    <>
      <Menu
        ariaLabel="Main menu"
        label={<Icon name="menu" />}
        triggerClassName="flex h-7 w-7 items-center justify-center rounded-md hover:bg-raised focus-visible:outline-2 focus-visible:outline-accent"
        items={[
          ...items,
          {
            id: "/settings",
            label: "Settings",
            icon: "settings",
            onSelect: () => navigate("/settings"),
          },
        ]}
      />
      {(index > 0 || direct) && <IconButton icon="back" label="Back" size="sm" onClick={back} />}
    </>
  );
}
