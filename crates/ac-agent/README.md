# Delegating to native agents

A native agent can delegate work to another native agent with the built-in
`task` tool. The server needs a configured model provider. To define a
helper, put this in `~/.config/agentcode/agents/scout.md` or in a trusted
project's `.agentcode/agents/scout.md`.

```markdown
---
driver: native
mode: subagent
description: Finds the implementation and tests for a feature.
permission_mode: plan
---
Find the relevant source and tests. Return file paths and explain what each
one covers. Leave the files unchanged.
```

Use `mode: all` for an agent that people can also start directly. The file
name supplies the agent ID. The native loop lists available IDs and their
descriptions in the tool schema. For example, the parent could call
`task` with this input.

```json
{
  "agent": "scout",
  "description": "Locate session tests",
  "prompt": "Find where session history is paged and which tests cover it."
}
```

Give the child a self-contained prompt. It has a separate conversation and
returns its final answer to the caller. The parent's permission restrictions
still apply, and child usage counts toward the parent turn. By default a
child cannot delegate again. The native driver's `limits.subagent_depth`
controls nesting.

Open **Subagents** in the parent session to inspect tasks, steps, requests
and results. Native agent files need no extra reporting code. For a custom
TypeScript driver, see [Reporting subagents](../../packages/driver-sdk/README.md#reporting-subagents).
