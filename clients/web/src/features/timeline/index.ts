// Feature: the timeline (work package A6). Fills the session route's `timeline` slot: the
// session's turns and items by kind, streamed in place, virtualised, paging older history
// as the person scrolls up. See Timeline.tsx.

import { defineFeature } from "../../extensions/types";
import { Timeline } from "./Timeline";

export const feature = defineFeature({
  id: "timeline",
  session: { timeline: Timeline },
});
