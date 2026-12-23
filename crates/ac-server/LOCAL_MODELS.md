# Choose a model for Nullius

Nullius is built in. Choose **Nullius** and then **Model** beside a prompt
in the web or desktop app. Each choice includes the provider ID, so two
servers can offer the same model. Enter `provider/model` manually if the
server cannot list models. Keep any slashes and tags in the model ID.
The picker remembers a listed choice for the next session. It never
selects an arbitrary provider on your behalf.

Change **Model** in the composer to switch for the next turn. The new
provider receives the conversation context, including prior prompts and
tool results. Start a new session to keep previous work on its original
provider. For the CLI, use `agentcode run --agent native --model desk/my-model "your prompt"`.

## Add an API provider

As an administrator, open **Settings → Model Servers**. Enter an OpenAI
API key for GPT and Codex models, or an Anthropic API key for Claude
models, then select **Connect** for that provider. Nullius calls the
configured APIs directly. The separate Codex and Claude agents keep their
own sign-ins. The picker suggests text models returned by each provider.
Access and support for tools can vary by model.

Use a local connection, SSH or TLS for key entry. Keys entered here are
stored in separate files in the daemon configuration directory (mode
`0600` on Unix). Settings returns no key values. You can replace the key
or disconnect a managed provider. Alternatively, supply `OPENAI_API_KEY`
or `ANTHROPIC_API_KEY` in the daemon environment before startup and click
**Connect** with the field blank. Environment variables alone do not
enable cloud providers.

## Add a local or LAN server

Start an OpenAI-compatible Chat Completions service separately. For coding,
choose a model and server that support streamed tool calls and tool results.

1. Connect to the agentcode server with admin access. Open **Settings →
   Model Servers → Add model server**.
2. Pick a short server ID, such as `desk`. Enter the API base URL including
   its API path, such as `http://127.0.0.1:8080/v1` or
   `https://gpu.lan/v1`. The agentcode daemon connects to this address.
   With a remote daemon, loopback means the remote machine.
3. For a bearer token, enable **Use a server-side API key**. Set the
   variable shown by Settings in the daemon's environment before starting
   it. For `desk`, use `AGENTCODE_MODEL_KEY_DESK`. Use HTTPS on shared
   networks. HTTP sends prompts, source code and credentials in clear text.
4. Choose **Test connection & discover models** and save the server.
   Discovery reads up to 100 IDs from `GET /models` under the base URL.
   An endpoint without discovery can still be saved.
5. Start a session with **Nullius** and choose the model beside the prompt.

## Optional custom agents

Use **Add custom agent** to save a profile scoped to one compatible
endpoint, with a default model. **Test model** sends synthetic prompts
and a synthetic tool result. It never runs a command or reads the project.

New agents use Ask permissions. Automatic titles are off to avoid an
additional model request. Advanced settings control input and output
budgets, calls per turn, permissions, built-in tools, and which existing
MCP servers to use. Custom instructions replace the default coding prompt.
Trusted project instructions still apply.

## Configuration

Settings writes the daemon user's `~/.config/agentcode/config.toml` (or
`$XDG_CONFIG_HOME/agentcode/config.toml`). An example with explicit limits
and read-only tools follows. Only the provider table is needed for the
built-in picker.

```toml
[providers.desk]
kind = "openai_compatible"
base_url = "http://127.0.0.1:8080/v1"
# api_key = { env = "AGENTCODE_MODEL_KEY_DESK" }

[providers.desk.options]
direct = true
stream_usage = false

[agents.reviewer]
driver = "native"
name = "Reviewer"
provider = "desk"
model = "desk/family/coder:small"
permission_mode = "ask"
titles = false
tools = ["read", "glob", "grep"]

[agents.reviewer.limits]
context_tokens = 6144
max_output_tokens = 1024
max_model_calls = 30
```

The model ID entered in Settings here is `family/coder:small`. In TOML,
prefix it with `desk/`. Omit `tools` for all built-ins or use `tools = []`
for none. Select MCP servers separately using `mcp = ["server-id"]`.
The provider restriction covers model requests, including compaction and
titles. It does not sandbox tools or restrict network activity by commands
or MCP servers. Scoped agents disable subagents, images and reasoning
effort selection.

Edits from Settings apply to new sessions immediately. Open sessions keep
their driver. Reopening a session requires the saved provider and agent.
Changing a provider URL changes where future requests to that provider go.
Give a different service a new ID to keep old sessions on the original
service. After manual edits, restart the daemon. Settings leaves custom
headers and nonstandard key sources under file control.

## Troubleshooting

- For an unreachable server, check the address from the daemon machine.
  Use the final API URL because redirects are disabled. Endpoints created
  in Settings bypass system proxies. Agentcode never scans the LAN.
- To refresh availability after a server comes back, use **Settings →
  Agents → Check again**. New sessions will see the refreshed list.
- For a rejected `stream_options` parameter, disable **Request token usage
  in streamed replies**. Missing token counts can leave usage unavailable.
- An input budget should leave room for output. With unknown model limits,
  the local provider assumes an 8,192-token window and reserves 1,024 tokens
  for output. Adjust the limits to match the running server.
- If tool calls are unconfirmed, check the model's tool support and the
  inference service's chat template. Streaming text alone suffices for
  tool-free Questions sessions.
