// Feature: the composer and requests (work package A7). The prompt box with its pickers and
// attachments, the cards that answer permission requests and questions, and a notice on
// every view while the open session waits for the person.

import { defineFeature } from "../../extensions/types";
import { Composer } from "./Composer";
import { RequestCards } from "./RequestCards";
import { RequestJump } from "./RequestJump";
import { WaitingIndicator } from "./WaitingIndicator";

export const feature = defineFeature({
  id: "composer",
  session: { composer: Composer, requests: RequestCards },
  global: [WaitingIndicator, RequestJump],
});
