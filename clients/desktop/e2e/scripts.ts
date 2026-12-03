// Mock-agent scripts the walk sends as prompts (`script-json: {...}`, see the mock driver in
// crates/ac-driver-api/src/mock). Built-in scripts are chosen with `script: <name>`.

/** A reply streamed a few characters at a time, slowly enough to be seen arriving. */
export const STREAMED_TEXT =
  "Streaming check: this reply arrives four characters at a time, so the window shows it growing before the turn ends.";

export const streamed = {
  steps: [{ op: "message", text: STREAMED_TEXT, chunk: 4, interval_ms: 40 }],
};

/** The command behind the permission request: three lines. */
export const COMMAND_LINES = ["set -e", "rm -rf build", "echo cleaned"];

export const multiLinePermission = {
  steps: [
    {
      op: "start",
      item: {
        id: "cmd",
        status: "in_progress",
        kind: "tool_call",
        tool: { kind: "execute", name: "bash", title: "Run a cleanup script" },
        content: [
          { type: "terminal", command: COMMAND_LINES.join("\n"), output: "", truncated: false },
        ],
        locations: [],
      },
    },
    {
      op: "request",
      request: {
        id: "perm",
        item_id: "cmd",
        liveness: "live",
        kind: "permission",
        permission: {
          title: "Run a three-line script",
          options: [
            { id: "allow", label: "Allow once", kind: "allow_once" },
            { id: "deny", label: "Deny", kind: "deny" },
          ],
        },
      },
      on: {
        allow: [
          { op: "complete", item_id: "cmd" },
          { op: "message", text: "Ran it ({resolution})." },
        ],
      },
      otherwise: [{ op: "message", text: "Not run ({resolution})." }],
    },
  ],
};

/**
 * An edit that waits for a permission before it finishes; the walk changes the file on disk
 * while it waits, so the turn's checkpoint has a real diff to show and revert.
 */
export const editWithPause = {
  steps: [
    {
      op: "start",
      item: {
        id: "edit",
        status: "in_progress",
        kind: "tool_call",
        tool: { kind: "edit", name: "edit", title: "Edit src/main.rs" },
        content: [],
        locations: [{ path: "src/main.rs", line: 2 }],
      },
    },
    {
      op: "request",
      request: {
        id: "apply",
        item_id: "edit",
        liveness: "live",
        kind: "permission",
        permission: {
          title: "Apply the edit to src/main.rs",
          options: [
            { id: "allow", label: "Apply", kind: "allow_once" },
            { id: "deny", label: "Skip", kind: "deny" },
          ],
        },
      },
      on: {
        allow: [
          { op: "complete", item_id: "edit" },
          { op: "message", text: "Edited src/main.rs." },
        ],
      },
      otherwise: [{ op: "message", text: "Left src/main.rs alone." }],
    },
  ],
};

/** A prompt that runs `script`. */
export function scriptPrompt(script: object): string {
  return `script-json: ${JSON.stringify(script)}`;
}
