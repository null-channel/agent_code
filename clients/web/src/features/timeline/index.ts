// Feature: the timeline. Owned by work package A6. This directory holds a PLACEHOLDER that
// A6 replaces; keep exporting `feature` with `session.timeline` filled.

import { defineFeature } from "../../extensions/types";
import { Timeline } from "./Timeline";

export const feature = defineFeature({
  id: "timeline",
  session: { timeline: Timeline },
});
