# ac-llm

Model providers for the native agent loop (`docs/agents.md` section 8.1):
a provider-neutral request and stream model, three providers, provider
configuration and secrets, a `provider/model` registry, and a model catalog
for cost estimates.

## Use

```rust
let registry = Registry::from_config(&providers)?;       // BTreeMap<String, ProviderConfig> from TOML
let target = registry.resolve("anthropic/claude-opus-5-5")?;
let listed = registry.provider("anthropic").map(|p| p.models());  // a provider by name, no model id
let mut req = ModelRequest::new(target.model.clone(), history.clone());
req.system = Some(system_prompt);
req.tools = tools;
req.effort = Some(Effort::High);
let mut stream = target.provider.stream(req).await?;
while let Some(ev) = stream.next().await {
    match ev? {
        StreamEvent::TextDelta { text } => { /* show */ }
        StreamEvent::Done { turn } => {
            history.push(turn.message);          // append as is; never edit
            for call in turn.tool_calls { /* run, or send problem.error_result() */ }
        }
        _ => {}
    }
}
```

Rules for the caller:

- Append `AssistantTurn::message` to history unchanged. It carries the
  provider's own items (`Message::native`) and reasoning payloads, which are
  replayed byte-for-byte on the next request to the same dialect.
- Run the calls in `AssistantTurn::tool_calls`, not the `ToolCallEnd`
  events. A call with `Err(problem)` input gets `problem.error_result(id)`
  as its result. Do not run tools when the stop reason is `MaxTokens` or
  `Refusal`.
- On `PauseTurn`, append the message and send the request again with no new
  user message.
- Tool results may be added as one message each (`Message::tool_result`);
  every provider merges consecutive user messages and puts tool results
  first.
- Retrying is the caller's choice: `LlmError::is_retryable`,
  `LlmError::retry_after`, `Backoff::delay_for`.

Request bodies are canonical JSON: object keys sorted at every depth, array
order kept, no whitespace. The bytes do not depend on the order a caller
built a value (a tool schema from an MCP server) in, nor on whether
`serde_json`'s `preserve_order` feature is on in the build, so the prompt
cache sees a stable prefix. Stored native items and reasoning payloads are
the exception: they are embedded verbatim, never re-ordered or re-encoded.

## Configuration

```toml
[providers.anthropic]
kind = "anthropic"                    # anthropic | openai | openai_compatible
api_key = { env = "ANTHROPIC_API_KEY" }
# api_key = { file = "/home/me/.config/agentcode/anthropic.key" }   # must be mode 0600 or stricter
# base_url = "https://api.anthropic.com"
# headers = { "x-team" = "infra" }    # values are treated as secret
[providers.anthropic.options]
refusal_fallback = true               # anthropic: server-side refusal fallback (default true)
thinking_display = "summarized"       # anthropic: summarized | omitted
eager_input_streaming = true          # anthropic: turn off behind proxies that reject it

[providers.ollama]
kind = "openai_compatible"
base_url = "http://127.0.0.1:11434/v1"
[providers.ollama.options]
stream_usage = true                   # send stream_options.include_usage
```

The `openai` kind also takes `store` (default false) and
`reasoning_summary` (default `auto`). Every kind takes
`connect_timeout_secs` (default 30). There is no overall request timeout;
dropping the stream cancels the request.

## Network

The crate talks only to configured providers. `download_catalog` fetches a
catalog only from a URL its caller passes; nothing calls it automatically and
the crate contains no catalog URL. Loopback base URLs bypass any system
proxy. Tests use a mock server on 127.0.0.1.

## Documentation used

Anthropic (`anthropic` provider), worked from the `claude-api` skill
reference bundled with Claude Code 2.1.332 (`curl/examples.md`,
`shared/tool-use-concepts.md`, `shared/prompt-caching.md`,
`shared/error-codes.md`, `shared/models.md`, `shared/model-migration.md`)
and these pages fetched on 2026-11-29:

- https://platform.claude.com/docs/en/build-with-claude/streaming.md (event and delta shapes)
- https://platform.claude.com/docs/en/api/messages/create.md (usage, stop reasons, stop details, tool fields)
- https://platform.claude.com/docs/en/api/models/list.md (pagination, `max_input_tokens`, `max_tokens`)
- https://platform.claude.com/docs/en/about-claude/pricing.md (cache-write and cache-read prices)
- https://platform.claude.com/docs/en/api/errors.md

OpenAI (`openai` and `openai_compatible` providers), fetched on 2026-11-29
as Markdown from developers.openai.com:

- https://developers.openai.com/api/reference/resources/responses/methods/create.md
- https://developers.openai.com/api/reference/resources/responses/streaming-events.md
- https://developers.openai.com/api/docs/guides/streaming-responses.md
- https://developers.openai.com/api/docs/guides/prompt-caching.md (usage accounting)
- https://developers.openai.com/api/docs/guides/error-codes.md
- https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create.md
- https://developers.openai.com/api/reference/resources/chat/subresources/completions/streaming-events.md
- https://developers.openai.com/api/reference/resources/models/methods/list.md
- https://developers.openai.com/api/docs/pricing.md and
  https://developers.openai.com/api/docs/models/{gpt-6.2-astra,gpt-6.2-sol,gpt-5.4-mini}.md (catalog)

## Catalog

`catalog/models.json` (schema 1). Prices are US dollars per million tokens;
`cache_write` is the default cache lifetime (Anthropic 5 minutes, OpenAI 30
minutes) and `cache_write_long` the longer one (1 hour, 12 hours). A
`long_context` tier applies when one request's total input tokens exceed
its threshold: `Catalog::estimate_cost` prices one request's usage and
chooses the tier; `Catalog::estimate_cost_summed` prices usage summed over
several requests (a turn's totals) and never applies the tier.
Missing prices are `null`; an estimate that needs one returns `None`.
