// Feature: the composer and requests. Owned by work package A7. This directory holds
// PLACEHOLDERS that A7 replaces; keep exporting `feature` with `session.composer` and
// `session.requests` filled.

import { defineFeature } from "../../extensions/types";
import { Composer } from "./Composer";
import { RequestCards } from "./RequestCards";

export const feature = defineFeature({
  id: "composer",
  session: { composer: Composer, requests: RequestCards },
});
