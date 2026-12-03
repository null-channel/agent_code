// Every scenario in fixtures/: feeding a client's received messages through the session
// store must give the expected view at each checkpoint and at the end.

import { describe, expect, it } from "vitest";
import { loadIndex, loadTranscript, loadViews } from "../test/fixtures.js";
import { key, runTranscript } from "../test/run-transcript.js";

describe("fixtures", () => {
  const index = loadIndex();

  it("lists the scenarios", () => {
    expect(index.format).toBe(1);
    expect(index.scenarios.length).toBeGreaterThanOrEqual(25);
  });

  for (const scenario of index.scenarios) {
    it(`reaches the expected views: ${scenario.name}`, () => {
      const transcript = loadTranscript(scenario.transcript);
      const expected = loadViews(scenario.views);
      const got = runTranscript(transcript);
      expect(got.order).toEqual(expected.views.map((v) => [v.client, v.session_id]));
      for (const v of expected.views) {
        const k = key(v.client, v.session_id);
        expect(got.finals.get(k), `${k} final`).toEqual(v.final);
        const cps = got.checkpoints.get(k) ?? {};
        expect(Object.keys(cps).sort(), `${k} checkpoints`).toEqual(
          Object.keys(v.checkpoints).sort(),
        );
        for (const [name, view] of Object.entries(v.checkpoints)) {
          expect(cps[name], `${k} checkpoint ${name}`).toEqual(view);
        }
      }
    });
  }
});
