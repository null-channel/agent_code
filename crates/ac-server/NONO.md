# Per-project nono policies

Agentcode builds [nono](https://docs.rs/nono/0.83.0/nono/) 0.83.0 into
the server executable through Cargo. A separate nono installation is
unnecessary. Projects without a policy keep their usual permissions.

## Enable a policy

1. Run `agentcode projects --all` and copy the project's full `prj_…` ID.
2. If migrating from the CLI launcher, remove `binary` under `[nono]`.
   The daemon rejects this obsolete setting. Check the supported profile
   fields below before restarting.
3. Create a named JSON profile under
   `~/.config/nono/profiles/`. Add the policy to the daemon user's
   `~/.config/agentcode/config.toml`. Both paths respect `XDG_CONFIG_HOME`.
   Repository files under `.agentcode/` cannot set these policies.
4. Restart the daemon after finishing active turns. Check the result with
   `agentcode agents --project prj_example --probe`, replacing the example ID.
   Probing starts the eligible agents with their grants and requires operate access.

For example, to allow one configured agent to review files and call one API
operation, replace the ID, agent name and profile as appropriate.

```toml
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

## How the embedded sandbox works

The server starts its own executable in private `sandbox-worker` mode. This
supervisor loads the profile, retains any credential routes and creates a
private temporary directory. It launches a single-threaded `sandbox-exec`
child in the same process group. The child builds a nono `CapabilitySet`,
applies Landlock and seccomp on Linux or Seatbelt on macOS, then replaces
itself with the configured program. Agent stdio stays connected to the
driver. Neither the daemon nor another project's workers receive these
irreversible restrictions.

Agentcode interprets a subset of nono profiles. Use a simple name and
a JSON file. The built-in `default` has system runtime access, a private
scratch directory, no workspace access and unrestricted network access.
A user `default.json` overrides it. Unsupported fields, JSONC and pack names
fail closed. Convert CLI groups, inheritance and other extensions to explicit
supported fields first.

- `meta` is descriptive. `workdir.access` accepts `none` (default), `read`,
  `write` or `readwrite`. The session permission mode still applies.
- `filesystem` accepts `allow`, `read`, `write` and the corresponding
  `allow_file`, `read_file`, `write_file` arrays. Use existing absolute
  paths. Include any additional runtime files the agent needs. System
  executables, libraries and common runtime files are available by default.
- `environment.allow_vars` and `deny_vars` filter the sanitized environment.
  The child also receives `TMPDIR` and any temporary proxy settings.
- **Network access is unrestricted by default.** Set `network.block` to
  `true` for an offline project. Port grants (`connect_port`, `listen_port`,
  `open_port`) and broker routes restrict networking to the resulting
  exceptions. TCP port filtering requires Linux Landlock V4 or newer.
  Linux filters ports independently of the destination IP.
- `network.allow_domain` enables authenticated HTTPS CONNECT on port 443.
  `deny_domain` entries take precedence. A broker without allowed domains
  rejects tunnels. Configure `credentials` and `custom_credentials` under
  `network` for header-based API access.

## Give an agent API access without sharing the key

Keep the actual value in a nono-supported secret store. For the example above,
store the key under service `nono`, account `openai`. On Linux with Secret
Service, use `secret-tool store --label="nono OpenAI" service nono username openai`
and enter the key at the prompt. Never paste a key into agentcode settings,
arguments, chat or files the agent can read.

The trusted supervisor uses nono's keystore and host filter with agentcode's
HTTP stack. Built-in routes cover `openai` and `anthropic`. Define other
services explicitly. Credential references can be keyring account names,
`keyring://` references or `file://` paths. Keep the backing value outside
all grants. Profiles cannot inject arbitrary environment variables or run
secret commands.

The client must use the loopback `<SERVICE>_BASE_URL` and session token.
Upstreams use HTTPS, with HTTP allowed for numeric loopback hosts. The
broker checks the token and endpoint before adding the upstream credential.
It does not follow redirects. Use `*` for one path segment and a final
`**` for a subtree. Encoded and ambiguous paths are rejected. Test the
specific API and client, especially if they need nonstandard headers.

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

## Nullius

Nullius runs in a separate `agentcode native-worker` process for each open
session. Probes use short-lived workers. The daemon retains the client
connection, session records and approval flow. The worker runs the model
loop, tools, MCP clients and subagents. Agent settings cannot replace the
worker command or supply an environment.

For example, to run the built-in Nullius agent with a configured OpenAI
provider through nono, use the following policy. Set up the `openai`
credential in nono first. The GET rule allows model discovery.

```toml
[nono.projects.prj_example]
profile = "review"
agents = ["native"]
credentials = ["openai"]
allow_endpoints = ["openai:GET:/v1/models", "openai:POST:/v1/responses"]
```

Keep the existing `[providers.openai]` entry. For a proxy-only setup it
can contain just `kind = "openai"`. Choose `openai/<model>` in the prompt.
The daemon's global probes and provider tests run outside project policies.
Use `serve --no-probe` to disable automatic probes at startup.

- The provider ID selects a matching service in `credentials`. Providers
  using the default OpenAI or Anthropic endpoint can also match the service
  by vendor. The worker uses the service's loopback URL and temporary
  `NONO_PROXY_TOKEN`. It receives no original URL, key source or extra
  headers for that provider. Use header-based routes with standard tokens
  and an upstream rooted at the API origin. Nullius adds the v1 path.
- Providers without a route are omitted, except for anonymous loopback
  endpoints at `/` or `/v1` without extra headers. The profile must allow
  access to any local model server you want to use.
- The optional agent list also limits Nullius subagents. List each allowed
  subagent ID. Repository definitions are loaded only after trust is granted.
- The launcher grants read access to the CLI executable and write access
  to `native/sandbox/<project-id>/` inside the daemon data directory.
  This holds that project's Nullius journals and saved approvals. Processes
  in the same sandbox can access that state. Keep the rest of the data
  directory private. Ordinary sessions continue to use the original
  `native/` store. Start a new session when switching a project into or out
  of sandboxing. Journals and saved approvals do not migrate between stores.

## Request additional access

In a sandboxed project, the main Nullius agent can call `request_access`
with one resource and a reason. For example, it can request
`{"kind":"read_file","resource":"/srv/specs/api.yaml","reason":"Check the response fields"}`.
The tool is absent from subagents, question sessions and agents with an
explicit tool list. A failed operation does not request access automatically.

The daemon validates the target and presents three choices in the web,
mobile and Neovim clients. Granting access requires the admin scope.
`agentcode run --permission allow` cannot approve a sandbox expansion.

- **Deny** leaves permissions unchanged.
- **Grant temporarily** applies only to this session. Choose the session
  lifetime or a positive number of minutes from approval. Session access
  survives idle worker restarts. Deleting the session or restarting the
  daemon clears all temporary grants.
- **Add to project** saves the grant for future sandbox launches of all
  permitted agents in this project, including after daemon restarts.
  Other running workers keep their current permissions.

The sandbox reopens after the requesting turn finishes. Continue with the
next prompt to use the grant. When a timer expires, the daemon stops the
worker and its process group, interrupting any active turn. The next prompt
reopens the session without the expired grant. Expiry cannot undo writes
or remove information already seen or saved in the session.

File and directory requests (`read_file`, `write_file`, `read_directory`,
`write_directory`) require existing, canonical absolute paths. Write includes
read and directory access is recursive. A `domain` allows proxy access to
the host, while `connect_port` allows outbound TCP to **any host** on that
port. A `credential` names an existing nono proxy service. Check its allowed
operations before approval. Never grant file access to the backing key.
All grants apply to the sandbox process tree and remain subject to nono's
profile and platform limits.

The daemon stores project grants as resource kinds and names in
`nono-grants/<project-id>.json` beside `config.toml`. To revoke a saved
grant, stop the daemon, remove the entry from the JSON array (or remove the
file to clear all saved grants for this project), then restart. This leaves
the project's configured policy unchanged.

## Scope and limitations

- Policies apply to project probes, sessions, reopens and worktrees for that
  project ID, even when the repository is untrusted. A trusted repository can
  supply commands or replace an allowed agent by ID. Review its definitions.
- Codex, ACP, Nullius and external drivers (including the Claude bridge)
  run through nono. ACP host filesystem and terminal calls are disabled. Agent
  environment overrides and inline MCP environment variables or headers are
  rejected. Keep other settings and MCP URLs free of secrets.
- An invalid policy or unknown project ID stops startup. A failed sandbox
  launch never retries outside nono. Remove the policy if
  deleting a project. Adding the same directory again with a new ID requires
  a new policy.
- The policy covers the agent process tree. Daemon operations such as Git,
  workflow hooks, global probes, and other projects run as before. This does
  not isolate the entire user account or protect a directory from another
  unrestricted project. Configure the daemon on each machine that runs agents.
