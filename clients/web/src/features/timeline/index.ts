// Feature: the timeline (work package A6). Fills the session route's `timeline` slot: the
// session's turns and items by kind, streamed in place, virtualised, paging older history
// as the person scrolls up. See Timeline.tsx.

import { subagentRuns } from "@agentcode/client";
import { defineFeature } from "../../extensions/types";
import { SubagentsTab } from "./SubagentsTab";
import { Timeline } from "./Timeline";

export const feature = defineFeature({
  id: "timeline",
  session: {
    timeline: Timeline,
    tabs: [
      {
        id: "subagents",
        label: "Subagents",
        order: 30,
        visible: ({ capabilities, view }) =>
          (capabilities.subagents && view.hasOlder) || subagentRuns(view).length > 0,
        component: SubagentsTab,
      },
    ],
  },
});
