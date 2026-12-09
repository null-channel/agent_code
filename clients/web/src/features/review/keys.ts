// The Vim keys of this feature (docs/keyboard.md 3.7, 3.8, 3.9 and 3.10): what the help and
// Settings > Keyboard say of them. The screens bind them with `useKeys`.

import { defineKeys } from "../../common/hooks/keys";

export const CHANGES_KEYS = defineKeys({
  section: "Changes",
  keys: {
    za: "Open or close the file's diff",
    zo: "Open the file's diff",
    zc: "Close the file's diff",
    zR: "Open every diff",
    zM: "Close every diff",
    "]c": "Next change, into the next file's diff",
    "[c": "Previous change, into the previous file's diff",
    "]f": "Next file",
    "[f": "Previous file",
    zh: "Scroll the diff left",
    zl: "Scroll the diff right",
    R: "Reload the changes",
  },
  commands: {
    diff: { args: "[turn]", help: "The Changes tab, at that turn" },
    revert: { args: "[turn]", help: "Revert to before a turn (shows what changes, asks)" },
    push: {
      args: "[message]",
      help: "Push the session's work: shows what will be committed and pushed, asks",
    },
    pr: {
      args: "[title]",
      help: "Push, then open a pull request for the branch (shows what goes, asks)",
    },
  },
});

export const USAGE_KEYS = defineKeys({
  section: "Usage",
  keys: {
    "<CR>": "The turns behind the total",
    "-": "Close the turns",
    R: "Reload",
  },
  commands: {
    usage: {
      args: "[1d|7d|30d|90d|all] [by day|agent|model|project|session]",
      help: "The usage page, for that period and grouping",
    },
  },
});

export const SETTINGS_PAGE_KEYS = defineKeys({
  section: "Settings pages",
  keys: {
    "<CR>": "Act on the row's control; into its field or list",
    "<Space>": "Act on the row's control",
  },
  commands: {
    telemetry: { args: "[status|preview|log|on|off]", help: "Telemetry settings (on and off ask)" },
  },
});
