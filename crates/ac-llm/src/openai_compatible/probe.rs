//! Model discovery and a synthetic tool round trip for a configured endpoint.

use std::collections::BTreeSet;
use std::time::Duration;

use reqwest::header::AUTHORIZATION;
use serde::Serialize;
use serde_json::{Value, json};

use crate::config::{ProviderConfig, ProviderKind};
use crate::error::LlmError;
use crate::events::{AssistantTurn, StopReason, Usage};
use crate::http;
use crate::types::{ContentBlock, Message, ModelInfo, ModelRequest, ToolDefinition};

use super::{ChatCompletionsProvider, base_url, stream};

const LIST_TIMEOUT: Duration = Duration::from_secs(10);
const TURN_TIMEOUT: Duration = Duration::from_secs(30);
const GENERATION_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_MODELS: usize = 100;
const MAX_MODEL_ID_BYTES: usize = 512;

const TOOL_NAME: &str = "probe_status";
const TOOL_RESULT: &str = "nullius-probe-ready";

/// Capabilities exercised by a compatible endpoint test. With no model
/// selected, generation, streaming, tools and usage are left false.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct CompatibleReport {
    pub models: Vec<String>,
    pub generation: bool,
    pub streaming: bool,
    pub tools: bool,
    pub usage: bool,
    pub message: Option<String>,
}

/// List models and, if a model is specified, verify a synthetic tool round
/// trip over streaming Chat Completions. No tools are executed. Tool support
/// requires a valid structured call and a final text response using its
/// result. Usage is optional.
pub async fn test_compatible(
    cfg: &ProviderConfig,
    model: Option<&str>,
) -> Result<CompatibleReport, LlmError> {
    if cfg.kind != ProviderKind::OpenAiCompatible {
        return Err(LlmError::Config(
            "endpoint test requires an openai_compatible provider".to_owned(),
        ));
    }
    if model.is_some_and(|id| !valid_model_id(id)) {
        return Err(LlmError::Config(
            "invalid model id for endpoint test".to_owned(),
        ));
    }

    let base = base_url(cfg)?;
    let key = cfg
        .api_key
        .as_ref()
        .map(|source| source.load())
        .transpose()
        .map_err(|e| LlmError::Config(e.to_string()))?;
    let provider = ChatCompletionsProvider::with_base(cfg, key, base)?;
    let mut report = CompatibleReport::default();
    let list_error = match bounded_models(&provider).await {
        Ok(models) => {
            report.models = models.into_iter().map(|model| model.id).collect();
            None
        }
        Err(error) if model.is_none() => return Err(error),
        Err(error) => Some(format!("Could not list models ({error}).")),
    };
    if let Some(model) = model {
        let generation = test_generation(&provider, model, &mut report);
        let detail = tokio::time::timeout(GENERATION_TIMEOUT, generation)
            .await
            .unwrap_or_else(|_| Some("The model test timed out.".to_owned()));
        report.message = match (list_error, detail) {
            (Some(first), Some(second)) => Some(format!("{first} {second}")),
            (first, second) => first.or(second),
        };
    }
    Ok(report)
}

fn valid_model_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_MODEL_ID_BYTES
        && id.trim() == id
        && !id.chars().any(char::is_control)
}

pub(super) async fn bounded_models(
    provider: &ChatCompletionsProvider,
) -> Result<Vec<ModelInfo>, LlmError> {
    let request = provider
        .client
        .get(http::join(&provider.base_url, "models"))
        .headers(provider.headers.clone())
        .timeout(LIST_TIMEOUT);
    let response = read_json(http::send_status_only(request).await?).await?;
    let data = response
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| LlmError::Protocol("model list has no data array".to_owned()))?;
    let mut ids = BTreeSet::new();
    for id in data
        .iter()
        .filter_map(|item| item.get("id").and_then(Value::as_str))
        .filter(|id| valid_model_id(id) && !reflects_header_value(provider, id))
    {
        ids.insert(id.to_owned());
        if ids.len() >= MAX_MODELS {
            break;
        }
    }
    Ok(ids
        .into_iter()
        .map(|id| ModelInfo {
            id,
            display_name: None,
            context_window: None,
            max_output_tokens: None,
        })
        .collect())
}

fn reflects_header_value(provider: &ChatCompletionsProvider, id: &str) -> bool {
    provider.headers.iter().any(|(name, value)| {
        let Ok(value) = std::str::from_utf8(value.as_bytes()) else {
            return false;
        };
        let value = value.trim();
        if !value.is_empty() && id.contains(value) {
            return true;
        }
        // A reflected Authorization token can omit its scheme.
        name == AUTHORIZATION
            && value
                .split_once(char::is_whitespace)
                .map(|(_, credential)| credential.trim())
                .is_some_and(|credential| !credential.is_empty() && id.contains(credential))
    })
}

async fn read_json(mut response: reqwest::Response) -> Result<Value, LlmError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|err| {
        let message = if err.is_timeout() {
            "response timed out"
        } else {
            "could not read the response"
        };
        LlmError::Network(message.to_owned())
    })? {
        if chunk.len() > MAX_RESPONSE_BYTES - body.len() {
            return Err(http::response_too_large());
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body)
        .map_err(|_| LlmError::Protocol("response is not valid JSON".to_owned()))
}

async fn stream_turn(
    provider: &ChatCompletionsProvider,
    request: &ModelRequest,
) -> Result<AssistantTurn, LlmError> {
    let response =
        http::send_status_only(provider.chat_request(request, true)?.timeout(TURN_TIMEOUT)).await?;
    http::sse_stream_with_limit(
        response,
        stream::Parser::new(true),
        Some(MAX_RESPONSE_BYTES),
    )
    .final_turn()
    .await
    .map_err(|error| {
        if matches!(error, LlmError::Network(_)) {
            // Errors from the response body may include arbitrary transport details.
            LlmError::Network("chat stream did not complete".to_owned())
        } else {
            error
        }
    })
}

fn short_request(model: &str, prompt: &str) -> ModelRequest {
    let mut request = ModelRequest::new(model, vec![Message::user_text(prompt)]);
    request.max_output_tokens = Some(256);
    request
}

fn text_blocks(turn: &AssistantTurn) -> impl Iterator<Item = &str> {
    turn.message.content.iter().filter_map(|block| match block {
        ContentBlock::Text { text } if !text.trim().is_empty() => Some(text.as_str()),
        _ => None,
    })
}

fn observe_stream(report: &mut CompatibleReport, turn: &AssistantTurn) {
    report.usage |= turn.usage != Usage::default();
    if text_blocks(turn).next().is_some()
        || turn.tool_calls.iter().any(|call| !call.name.is_empty())
    {
        report.streaming = true;
        report.generation = true;
    }
}

async fn test_generation(
    provider: &ChatCompletionsProvider,
    model: &str,
    report: &mut CompatibleReport,
) -> Option<String> {
    let expected = json!({"value": "probe"});
    let mut request = short_request(
        model,
        r#"Call the probe_status tool once with {"value":"probe"}, then reply with the value returned by the tool."#,
    );
    request.tools.push(ToolDefinition {
        name: TOOL_NAME.to_owned(),
        description: "Returns a short status marker for this connection test.".to_owned(),
        input_schema: json!({
            "type": "object",
            "properties": {"value": {"type": "string"}},
            "required": ["value"],
            "additionalProperties": false
        }),
    });

    let issue = match stream_turn(provider, &request).await {
        Ok(turn) => {
            observe_stream(report, &turn);
            if let [call] = turn.tool_calls.as_slice()
                && turn.stop_reason == StopReason::ToolUse
                && call.name == TOOL_NAME
                && call.input.as_ref().is_ok_and(|value| *value == expected)
            {
                request.messages.push(turn.message);
                request
                    .messages
                    .push(Message::tool_result(&call.id, TOOL_RESULT, false));
                return test_tool_followup(provider, &request, report).await;
            }
            "The model did not return the expected structured tool call.".to_owned()
        }
        Err(error) => format!("The streaming tool request failed ({error})."),
    };
    if report.generation {
        return Some(issue);
    }

    let plain_request = short_request(model, "Reply with the single word ready.");
    if let Ok(turn) = stream_turn(provider, &plain_request).await {
        observe_stream(report, &turn);
    }
    if report.generation {
        return Some(issue);
    }
    if let Ok((generation, usage)) = test_plain_chat(provider, &plain_request).await {
        report.generation = generation;
        report.usage |= usage;
    }
    let plain_result = if report.generation {
        "Plain chat worked without streaming."
    } else {
        "Plain chat did not return a text response."
    };
    Some(format!("{issue} {plain_result}"))
}

async fn test_tool_followup(
    provider: &ChatCompletionsProvider,
    request: &ModelRequest,
    report: &mut CompatibleReport,
) -> Option<String> {
    let turn = match stream_turn(provider, request).await {
        Ok(turn) => turn,
        Err(error) => return Some(format!("The tool result follow-up failed ({error}).")),
    };
    observe_stream(report, &turn);
    report.tools = turn.stop_reason == StopReason::EndTurn
        && turn.tool_calls.is_empty()
        && text_blocks(&turn).any(|text| text.contains(TOOL_RESULT));
    (!report.tools).then(|| "The model did not use the tool result in its final text.".to_owned())
}

async fn test_plain_chat(
    provider: &ChatCompletionsProvider,
    request: &ModelRequest,
) -> Result<(bool, bool), LlmError> {
    let response =
        http::send_status_only(provider.chat_request(request, false)?.timeout(TURN_TIMEOUT))
            .await?;
    let value = read_json(response).await?;
    let generation = value
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .is_some_and(|text| !text.trim().is_empty());
    let usage = value
        .get("usage")
        .is_some_and(|u| stream::parse_usage(u) != Usage::default());
    Ok((generation, usage))
}
