# Per-project nono policies

The daemon can run a project's agents through the [nono CLI](https://github.com/nolabs-ai/nono).
With no policy, agentcode launches agents exactly as before. Installing nono alone
doesn't change permissions.

## Enable a policy

1. On the machine running the project, install nono with support for
   [the launch flags](https://www.nono.sh/docs/cli/usage/flags) below. The Linux
   smoke test used nono 0.84.0. Check `nono run --help` and keep the binary and
   its profiles outside agent-writable paths.
2. Run `agentcode projects --all` and copy the project's full `prj_…` ID.
3. Choose an installed nono profile, or create one under
   `~/.config/nono/profiles/`. Add the policy to the daemon user's
   `~/.config/agentcode/config.toml`. Both paths respect `XDG_CONFIG_HOME`.
   Repository files under `.agentcode/` cannot set these policies.
4. Restart the daemon after finishing active turns. Check the result with
   `agentcode agents --project prj_example --probe`, replacing the example ID.
   Probing starts the eligible agents with their grants and requires operate access.

For example, to allow one configured agent to review files and call one API
operation, replace the ID, agent name, profile and binary path as appropriate.

```toml
[nono]
binary = "/usr/local/bin/nono"  # optional, defaults to nono on the daemon's PATH

[nono.projects.prj_example]
profile = "review"
agents = ["reviewer"]
credentials = ["openai"]
allow_endpoints = ["openai:POST:/v1/responses"]
```

Only `profile` is required. Omit `agents` to allow all supported agents, or
set it to `[]` to prevent agent sessions in that project. Omit `credentials`
and `allow_endpoints` for profile-only isolation. A profile can have grants of
its own. Review inherited permissions too.

An example starting point for `~/.config/nono/profiles/review.json` follows.
Add the specific runtime, executable and state paths your harness needs.
Keep credential stores, agentcode's socket and data, and other private paths
outside its grants. A read grant on the repository includes files like `.env`
if the profile allows them. Keep secrets outside the repository.

```json
{
  "meta": {
    "name": "review",
    "version": "1.0.0",
    "description": "Read the current workspace"
  },
  "workdir": { "access": "read" },
  "environment": { "allow_vars": ["PATH", "HOME", "LANG"] }
}
```

Agentcode runs `nono --silent run --profile review --workdir <workspace> --allow-cwd`
with any proxy flags, then `--` and the original program and arguments. The
[profile](https://www.nono.sh/docs/cli/features/profiles-groups) controls
filesystem and network access. Set `workdir.access` to `readwrite` for editing.
The session's permission mode still applies inside this boundary.

## Give an agent API access without sharing the key

Keep the actual value in a nono-supported secret store. For the example above,
store the key under service `nono`, account `openai`. On Linux with Secret
Service, use `secret-tool store --label="nono OpenAI" service nono username openai`
and enter the key at the prompt. Never paste a key into agentcode settings,
arguments, chat or files the agent can read.

Each `credentials` entry names a nono proxy service. The supervisor retrieves
the key and injects it into upstream requests. The sandboxed client needs to
use the proxy's base URL and temporary token. Confirm that your particular tool
honors them. See [credential injection and custom routes](https://www.nono.sh/docs/cli/features/credential-injection).
Agentcode clears the inherited environment before starting nono and passes only
absolute PATH entries, HOME, USER, LANG, XDG config/data/runtime directories
and the session bus address. Use keyring-backed or other out-of-sandbox sources.
Routes that require a host API key in an environment variable will need a
custom source. Avoid profiles with `env_credentials` or secrets in
`environment.set_vars`, which expose values to the child.

For a custom API, add a route like this to the top level of the nono profile.
Replace the upstream and the path with your own. Keep the file private and
outside all sandbox grants.

```json
{
  "network": {
    "custom_credentials": {
      "inventory": {
        "upstream": "https://inventory.example.invalid",
        "env_var": "INVENTORY_API_KEY",
        "credential_key": "file:///private/credentials/inventory"
      }
    }
  }
}
```

In the project policy, set `credentials = ["inventory"]` and
`allow_endpoints = ["inventory:GET:/widgets/*"]`. The client receives a
temporary token in `INVENTORY_API_KEY` and must send it to the local route.
Only nono needs access to the key file.

A proxy grant lets **any process inside that sandbox** make authorized requests.
Each service without endpoint restrictions may allow all operations for its
credential. Limit methods and paths, use narrowly scoped accounts and avoid
endpoints that echo credentials or return private data. The agent can see
responses. For other confidential information, expose only the operation or
filtered result it needs through a trusted service.

## Scope and limitations

- Policies apply to project probes, sessions, reopens and worktrees for that
  project ID, even when the repository is untrusted. A trusted repository can
  supply commands or replace an allowed agent by ID. Review its definitions.
- Codex, ACP and external drivers (including the Claude bridge) run through
  nono. ACP host filesystem and terminal calls are disabled. In-process drivers
  such as the native loop are unavailable in restricted projects. Agent
  environment overrides and inline MCP environment variables or headers are
  rejected. Keep other settings and MCP URLs free of secrets.
- An invalid policy or unknown project ID stops startup. A missing supervisor
  or failed sandbox launch never retries outside nono. Remove the policy if
  deleting a project. Adding the same directory again with a new ID requires
  a new policy.
- The policy covers the agent process tree. Daemon operations such as Git,
  workflow hooks, global probes, and other projects run as before. This does
  not isolate the entire user account or protect a directory from another
  unrestricted project. Configure the daemon on each machine that runs agents.
