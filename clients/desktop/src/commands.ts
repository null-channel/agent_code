// The desktop shell's own `:` commands, for what the shell does that no screen of the web
// app reaches otherwise. Listed by `?` and Settings > Keyboard with the app's keys; bound by
// the component that owns the action (`outdated.tsx`), which the feature mounts on every
// route.

import { defineKeys } from "@agentcode/web";

export const DESKTOP_KEYS = defineKeys({
  section: "Desktop app",
  commands: {
    restart:
      "Restart the server on this computer that an older version of the app left running; asks first while sessions are at work",
  },
});
