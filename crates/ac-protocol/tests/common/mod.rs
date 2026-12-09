//! Shared test helpers: a schema-driven instance generator, a small JSON
//! Schema validator for what the Rust types write, and a registry mapping
//! every schema definition name to its Rust type.

#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

mod validate;

#[allow(unused_imports, reason = "not every test file validates")]
pub use validate::validate_written;

pub const TS: &str = "2026-11-29T22:41:07.120Z";

/// The `$defs` of the generated protocol schema.
pub fn defs() -> Map<String, Value> {
    ac_protocol::codegen::protocol_schema()["$defs"]
        .as_object()
        .unwrap()
        .clone()
}

pub fn resolve<'a>(defs: &'a Map<String, Value>, r: &str) -> &'a Value {
    let name = r.rsplit('/').next().unwrap();
    defs.get(name)
        .unwrap_or_else(|| panic!("dangling $ref {r}"))
}

fn is_skippable_member(m: &Value) -> bool {
    m.get("x-unknown-variant").is_some()
        || m.get("type").and_then(Value::as_str) == Some("null")
        || m.as_object().is_some_and(Map::is_empty)
}

fn union_members(s: &Value) -> Vec<&Value> {
    s.get("anyOf")
        .or_else(|| s.get("oneOf"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter(|m| !is_skippable_member(m)).collect())
        .unwrap_or_default()
}

fn merge(into: &mut Value, other: Value) {
    match (into, other) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                a.insert(k, v);
            }
        }
        (slot, other) => *slot = other,
    }
}

/// The required property names of an object schema.
pub fn required_of(s: &Value) -> BTreeSet<String> {
    s.get("required")
        .and_then(Value::as_array)
        .map(|r| {
            r.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// True for a property readers may leave out: not required, or required
/// for writers but carrying a `default` (the Rust type defaults it).
pub fn reader_optional(s: &Value, key: &str, prop: &Value) -> bool {
    !required_of(s).contains(key) || prop.get("default").is_some()
}

/// True for a schema that accepts any JSON (`true`, or an object with only
/// annotations such as `description`).
pub fn is_opaque(s: &Value) -> bool {
    s == &Value::Bool(true)
        || s.as_object().is_some_and(|o| {
            o.keys()
                .all(|k| matches!(k.as_str(), "description" | "default" | "title"))
        })
}

/// How many properties a sample includes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fill {
    /// Every property.
    Full,
    /// Only the properties readers require.
    Min,
}

/// One sample instance for a schema: every property present (`Full`) or
/// only those readers require (`Min`), and the first member of each union.
pub fn sample_with(s: &Value, defs: &Map<String, Value>, fill: Fill) -> Value {
    let Some(o) = s.as_object() else {
        return json!({ "any": "value" });
    };
    if let Some(p) = o.get("x-id-prefix").and_then(Value::as_str) {
        return Value::String(format!("{p}abc123"));
    }
    if o.get("x-open-enum").is_some() {
        return o["anyOf"][0]["enum"][0].clone();
    }
    if let Some(c) = o.get("const") {
        return c.clone();
    }
    if let Some(e) = o.get("enum").and_then(Value::as_array) {
        return e.iter().find(|v| !v.is_null()).cloned().unwrap();
    }
    if o.get("format").and_then(Value::as_str) == Some("date-time") {
        return Value::String(TS.to_owned());
    }
    let mut out: Option<Value> = None;
    let mut add = |v: Value| match &mut out {
        None => out = Some(v),
        Some(cur) => merge(cur, v),
    };
    if let Some(r) = o.get("$ref").and_then(Value::as_str) {
        add(sample_with(resolve(defs, r), defs, fill));
    }
    if let Some(all) = o.get("allOf").and_then(Value::as_array) {
        for a in all {
            add(sample_with(a, defs, fill));
        }
    }
    if let Some(first) = union_members(s).first() {
        add(sample_with(first, defs, fill));
    }
    if let Some(props) = o.get("properties").and_then(Value::as_object) {
        let mut m = Map::new();
        for (k, p) in props {
            if fill == Fill::Full || !reader_optional(s, k, p) {
                m.insert(k.clone(), sample_with(p, defs, fill));
            }
        }
        add(Value::Object(m));
    }
    if let Some(a) = o.get("additionalProperties").filter(|a| a.is_object()) {
        if fill == Fill::Full {
            add(json!({ "key": sample_with(a, defs, fill) }));
        } else {
            add(json!({}));
        }
    }
    if let Some(v) = out {
        return v;
    }
    let ty = match o.get("type") {
        Some(Value::String(t)) => t.as_str(),
        Some(Value::Array(ts)) => ts
            .iter()
            .filter_map(Value::as_str)
            .find(|t| *t != "null")
            .unwrap_or("null"),
        _ => return json!({ "any": "value" }),
    };
    match ty {
        "string" => json!("s"),
        "integer" => json!(1),
        "number" => json!(1.5),
        "boolean" => json!(true),
        "array" if fill == Fill::Min => json!([]),
        "array" => json!([sample_with(
            o.get("items").unwrap_or(&Value::Bool(true)),
            defs,
            fill
        )]),
        "object" if o.get("additionalProperties") == Some(&Value::Bool(true)) => {
            if fill == Fill::Full {
                json!({ "key": "value" })
            } else {
                json!({})
            }
        }
        "object" => json!({}),
        _ => Value::Null,
    }
}

/// A full sample. See [`sample_with`].
pub fn sample(s: &Value, defs: &Map<String, Value>) -> Value {
    sample_with(s, defs, Fill::Full)
}

/// One sample instance per union member when the definition itself is (or
/// contains at top level) a union, else one; each with the schema parts that
/// apply to it (the definition without its union, plus the chosen member).
pub fn instances_with<'a>(
    s: &'a Value,
    defs: &Map<String, Value>,
    fill: Fill,
) -> Vec<(Value, Vec<&'a Value>)> {
    if s.get("x-open-enum").is_some() {
        // A known value and one this version does not know.
        return vec![
            (sample_with(s, defs, fill), vec![s]),
            (json!("future_value"), vec![s]),
        ];
    }
    let members = union_members(s);
    if members.is_empty() {
        return vec![(sample_with(s, defs, fill), vec![s])];
    }
    let mut base = s.clone();
    if let Some(b) = base.as_object_mut() {
        b.remove("anyOf");
        b.remove("oneOf");
    }
    members
        .into_iter()
        .map(|m| {
            let mut v = sample_with(&base, defs, fill);
            if v == json!({ "any": "value" }) {
                v = json!({});
            }
            let mv = sample_with(m, defs, fill);
            let inst = if v.is_object() && mv.is_object() {
                merge(&mut v, mv);
                v
            } else {
                mv
            };
            (inst, vec![s, m])
        })
        .collect()
}

/// Full sample instances. See [`instances_with`].
pub fn instances(s: &Value, defs: &Map<String, Value>) -> Vec<Value> {
    instances_with(s, defs, Fill::Full)
        .into_iter()
        .map(|(v, _)| v)
        .collect()
}

/// The object properties that apply to an instance built from `parts`:
/// name to (property schema, readers may omit it), following `$ref` and
/// `allOf` but not unions (the chosen member is one of the parts).
pub fn properties_of(
    parts: &[&Value],
    defs: &Map<String, Value>,
) -> BTreeMap<String, (Value, bool)> {
    fn walk(s: &Value, defs: &Map<String, Value>, out: &mut BTreeMap<String, (Value, bool)>) {
        if let Some(r) = s.get("$ref").and_then(Value::as_str) {
            walk(resolve(defs, r), defs, out);
        }
        if let Some(all) = s.get("allOf").and_then(Value::as_array) {
            for a in all {
                walk(a, defs, out);
            }
        }
        if let Some(props) = s.get("properties").and_then(Value::as_object) {
            for (k, p) in props {
                let optional = reader_optional(s, k, p);
                out.entry(k.clone())
                    .and_modify(|e| e.1 = e.1 && optional)
                    .or_insert((p.clone(), optional));
            }
        }
    }
    let mut out = BTreeMap::new();
    for p in parts {
        walk(p, defs, &mut out);
    }
    out
}

/// Deserialises `v` as `T`, serialises it again, and deserialises that.
/// Returns (the re-serialised JSON, whether the two typed values are equal).
pub fn roundtrip<T>(v: &Value) -> Result<(Value, bool), String>
where
    T: Serialize + DeserializeOwned + PartialEq,
{
    let t: T = serde_json::from_value(v.clone()).map_err(|e| format!("parse: {e}"))?;
    let out = serde_json::to_value(&t).map_err(|e| format!("serialise: {e}"))?;
    let t2: T = serde_json::from_value(out.clone()).map_err(|e| format!("reparse: {e}"))?;
    Ok((out, t == t2))
}

pub type RoundTrip = fn(&Value) -> Result<(Value, bool), String>;

macro_rules! registry {
    ($($name:literal => $ty:ty),* $(,)?) => {{
        let mut m: BTreeMap<&'static str, RoundTrip> = BTreeMap::new();
        $( m.insert($name, roundtrip::<$ty> as RoundTrip); )*
        m
    }};
}

/// Every schema definition name mapped to its Rust round trip.
pub fn registry() -> BTreeMap<&'static str, RoundTrip> {
    use ac_protocol::bridge::*;
    use ac_protocol::driver::*;
    use ac_protocol::error::*;
    use ac_protocol::events::*;
    use ac_protocol::ids::*;
    use ac_protocol::jsonrpc::*;
    use ac_protocol::methods::*;
    use ac_protocol::model::*;
    use ac_protocol::sync::*;
    use ac_protocol::timestamp::Timestamp;
    registry! {
        "AgentChangedData" => AgentChangedData, "AgentId" => AgentId, "AgentInfo" => AgentInfo,
        "AgentListParams" => AgentListParams, "AgentListResult" => AgentListResult,
        "AgentMessageItem" => AgentMessageItem, "AgentProbeParams" => AgentProbeParams,
        "AgentProbeResult" => AgentProbeResult, "Answer" => Answer,
        "AnswersResolution" => AnswersResolution, "DeclinedResolution" => DeclinedResolution, "AuthPairRedeemParams" => AuthPairRedeemParams,
        "AuthPairStartParams" => AuthPairStartParams, "AuthPairStartResult" => AuthPairStartResult,
        "AuthTokenCreateParams" => AuthTokenCreateParams,
        "AuthTokenCreateResult" => AuthTokenCreateResult,
        "AuthTokenListParams" => AuthTokenListParams, "AuthTokenListResult" => AuthTokenListResult,
        "AuthTokenRevokeParams" => AuthTokenRevokeParams,
        "AuthTokenRevokeResult" => AuthTokenRevokeResult, "Availability" => Availability,
        "Billing" => Billing, "BridgeState" => BridgeState,
        "BridgeStatusParams" => BridgeStatusParams, "Capabilities" => Capabilities,
        "Changes" => Changes, "CheckpointCreatedData" => CheckpointCreatedData,
        "CheckpointPosition" => CheckpointPosition, "ClientCapabilities" => ClientCapabilities,
        "ClientInfo" => ClientInfo, "ClientKind" => ClientKind,
        "ConfigChangedEvent" => ConfigChangedEvent, "ConfigChoice" => ConfigChoice,
        "ConfigEffect" => ConfigEffect, "ConfigOption" => ConfigOption,
        "ConfigOptionKind" => ConfigOptionKind, "ConfigValue" => ConfigValue,
        "ContentBlock" => ContentBlock, "ContextUsage" => ContextUsage, "Cost" => Cost,
        "CostDetail" => CostDetail, "CostSource" => CostSource, "DeltaChannel" => DeltaChannel,
        "Diagnostic" => Diagnostic, "DiagnosticSeverity" => DiagnosticSeverity,
        "DiagnosticsBlock" => DiagnosticsBlock, "DiffPoint" => DiffPoint,
        "DriverAck" => DriverAck, "DriverDescriptor" => DriverDescriptor,
        "DriverError" => DriverError, "DriverErrorCode" => DriverErrorCode,
        "DriverEvent" => DriverEvent, "DriverEventParams" => DriverEventParams,
        "DriverForkParams" => DriverForkParams, "DriverForkResult" => DriverForkResult,
        "DriverInitializeParams" => DriverInitializeParams,
        "DriverInitializeResult" => DriverInitializeResult, "DriverItem" => DriverItem,
        "DriverKind" => DriverKind, "DriverOpenParams" => DriverOpenParams,
        "DriverOpenResult" => DriverOpenResult, "DriverProbeParams" => DriverProbeParams,
        "DriverRequest" => DriverRequest, "DriverResolveParams" => DriverResolveParams,
        "DriverRewindParams" => DriverRewindParams, "DriverSessionParams" => DriverSessionParams,
        "DriverSetConfigParams" => DriverSetConfigParams,
        "DriverSetConfigResult" => DriverSetConfigResult,
        "DriverShutdownParams" => DriverShutdownParams,
        "DriverTurnInputParams" => DriverTurnInputParams, "Durations" => Durations,
        "EditorCapabilities" => EditorCapabilities, "ErrorCode" => ErrorCode,
        "ErrorData" => ErrorData, "ErrorObject" => ErrorObject, "Event" => Event,
        "EventPayload" => EventPayload, "EventScope" => EventScope,
        "FatalEvent" => FatalEvent, "ForkOrigin" => ForkOrigin, "FileBlock" => FileBlock, "FileChange" => FileChange,
        "FileDiff" => FileDiff, "FsEncoding" => FsEncoding, "FsEntry" => FsEntry,
        "FsEntryKind" => FsEntryKind, "FsListParams" => FsListParams,
        "FsListResult" => FsListResult, "FsMatch" => FsMatch, "FsReadParams" => FsReadParams,
        "FsReadResult" => FsReadResult, "FsSearchKind" => FsSearchKind,
        "FsSearchParams" => FsSearchParams, "FsSearchResult" => FsSearchResult,
        "HostInfo" => HostInfo, "ImageBlock" => ImageBlock, "InPlaceWorkspace" => InPlaceWorkspace,
        "InitializeParams" => InitializeParams, "InitializeResult" => InitializeResult,
        "Item" => Item, "ItemBody" => ItemBody, "ItemCompletedData" => ItemCompletedData,
        "ItemCompletedEvent" => ItemCompletedEvent, "ItemDeltaData" => ItemDeltaData,
        "ItemDeltaEvent" => ItemDeltaEvent, "ItemId" => ItemId, "ItemPatch" => ItemPatch,
        "ItemStartedData" => ItemStartedData, "ItemStartedEvent" => ItemStartedEvent,
        "ItemStatus" => ItemStatus, "ItemUpdatedData" => ItemUpdatedData,
        "ItemUpdatedEvent" => ItemUpdatedEvent, "JsonRpcVersion" => Version,
        "LineRange" => LineRange, "Liveness" => Liveness, "McpServer" => McpServer,
        "McpHttpServer" => McpHttpServer, "McpSseServer" => McpSseServer,
        "McpStdioServer" => McpStdioServer,
        "ModelInfo" => ModelInfo, "ModelUsage" => ModelUsage, "NoticeCode" => NoticeCode,
        "NoticeItem" => NoticeItem, "NoticeLevel" => NoticeLevel,
        "OptionResolution" => OptionResolution, "PermissionMode" => PermissionMode,
        "PermissionOption" => PermissionOption, "PermissionOptionKind" => PermissionOptionKind,
        "PermissionPrompt" => PermissionPrompt, "PermissionRequest" => PermissionRequest,
        "PingParams" => PingParams, "PingResult" => PingResult, "PlanEntry" => PlanEntry,
        "PlanEntryStatus" => PlanEntryStatus, "PlanItem" => PlanItem,
        "ProbeReport" => ProbeReport, "Project" => Project,
        "ProjectAddParams" => ProjectAddParams, "ProjectAddResult" => ProjectAddResult,
        "ProjectChangedData" => ProjectChangedData, "ProjectId" => ProjectId,
        "ProjectListParams" => ProjectListParams, "ProjectListResult" => ProjectListResult,
        "ProjectRemoveParams" => ProjectRemoveParams,
        "ProjectRemoveResult" => ProjectRemoveResult,
        "ProjectTrustParams" => ProjectTrustParams, "ProjectTrustResult" => ProjectTrustResult,
        "ProjectConfigParams" => ProjectConfigParams,
        "ProjectConfigResult" => ProjectConfigResult, "ProjectConfigFile" => ProjectConfigFile,
        "ProjectConfigFileKind" => ProjectConfigFileKind,
        "ProjectConfigAgent" => ProjectConfigAgent,
        "ProjectConfigMcpServer" => ProjectConfigMcpServer, "McpTransport" => McpTransport,
        "ProjectConfigProblem" => ProjectConfigProblem, "AgentOrigin" => AgentOrigin, "Question" => Question,
        "ProjectConfigRule" => ProjectConfigRule, "PermissionRuleAction" => PermissionRuleAction,
        "PermissionRuleEffect" => PermissionRuleEffect,
        "ProjectChangeReason" => ProjectChangeReason,
        "ProjectUpdateParams" => ProjectUpdateParams, "ProjectUpdateResult" => ProjectUpdateResult,
        "ProjectReorderParams" => ProjectReorderParams,
        "ProjectReorderResult" => ProjectReorderResult,
        "ProjectBrowseParams" => ProjectBrowseParams, "ProjectBrowseResult" => ProjectBrowseResult,
        "DirectoryEntry" => DirectoryEntry, "SessionTitleEvent" => SessionTitleEvent,
        "QuestionOption" => QuestionOption, "QuestionPrompt" => QuestionPrompt,
        "QuestionRequest" => QuestionRequest, "RateLimitEvent" => RateLimitEvent,
        "RateLimitInfo" => RateLimitInfo, "RateLimitStatus" => RateLimitStatus,
        "RateLimitUpdatedData" => RateLimitUpdatedData, "ReadyEvent" => ReadyEvent,
        "Reasoning" => Reasoning, "ReasoningItem" => ReasoningItem, "Request" => Request,
        "RequestBody" => RequestBody, "RequestId" => RequestId,
        "RequestOpenedData" => RequestOpenedData, "RequestOpenedEvent" => RequestOpenedEvent,
        "RequestResolvedData" => RequestResolvedData,
        "RequestRespondParams" => RequestRespondParams,
        "RequestRespondResult" => RequestRespondResult, "RequestStatus" => RequestStatus,
        "RequestWithdrawnEvent" => RequestWithdrawnEvent, "Resolution" => Resolution,
        "ResolvedBy" => ResolvedBy, "ResumeToken" => ResumeToken, "Rewind" => Rewind,
        "RpcId" => RpcId, "RpcNotification" => RpcNotification, "RpcRequest" => RpcRequest,
        "RpcResponse" => RpcResponse, "Scope" => Scope, "SelectionBlock" => SelectionBlock,
        "ServerCapabilities" => ServerCapabilities, "ServerId" => ServerId,
        "ServerIdentity" => ServerIdentity, "ServerInfoParams" => ServerInfoParams,
        "ServerInfoResult" => ServerInfoResult, "ServerSubscribeParams" => ServerSubscribeParams,
        "ServerSubscribeResult" => ServerSubscribeResult,
        "ServerUnsubscribeParams" => ServerUnsubscribeParams,
        "ServerUnsubscribeResult" => ServerUnsubscribeResult, "Session" => Session,
        "SessionChangedData" => SessionChangedData, "SessionConfig" => SessionConfig,
        "SessionCreateParams" => SessionCreateParams, "SessionCreateResult" => SessionCreateResult,
        "SessionCreatedData" => SessionCreatedData, "SessionDeleteParams" => SessionDeleteParams,
        "SessionDeleteResult" => SessionDeleteResult, "SessionDeletedData" => SessionDeletedData,
        "SessionForkParams" => SessionForkParams, "SessionForkResult" => SessionForkResult,
        "SessionGetParams" => SessionGetParams, "SessionGetResult" => SessionGetResult,
        "SessionId" => SessionId, "SessionItemsParams" => SessionItemsParams,
        "SessionItemParams" => SessionItemParams, "SessionItemResult" => SessionItemResult,
        "SessionItemsResult" => SessionItemsResult, "SessionListParams" => SessionListParams,
        "SessionListResult" => SessionListResult, "SessionPatch" => SessionPatch,
        "SessionReplay" => SessionReplay, "SessionSetConfigParams" => SessionSetConfigParams,
        "SessionSetConfigResult" => SessionSetConfigResult, "SessionSnapshot" => SessionSnapshot,
        "SessionStatus" => SessionStatus, "SessionSubscribeParams" => SessionSubscribeParams,
        "SessionSubscribeResult" => SessionSubscribeResult, "SessionSummary" => SessionSummary,
        "SessionUnsubscribeParams" => SessionUnsubscribeParams,
        "SessionUnsubscribeResult" => SessionUnsubscribeResult,
        "SessionUpdateParams" => SessionUpdateParams, "SessionUpdateResult" => SessionUpdateResult,
        "StopReason" => StopReason, "SubscribeWindow" => SubscribeWindow,
        "SyncLostData" => SyncLostData, "SystemPrompt" => SystemPrompt,
        "SlashCommand" => SlashCommand, "TurnsRewoundData" => TurnsRewoundData,
        "TelemetryLogEntry" => TelemetryLogEntry, "TelemetryLogParams" => TelemetryLogParams,
        "TelemetryLogResult" => TelemetryLogResult,
        "TelemetryPreviewParams" => TelemetryPreviewParams,
        "TelemetryPreviewResult" => TelemetryPreviewResult,
        "TelemetryResetIdParams" => TelemetryResetIdParams,
        "TelemetrySetParams" => TelemetrySetParams,
        "TelemetryStatusParams" => TelemetryStatusParams,
        "TelemetryStatusResult" => TelemetryStatusResult, "TextBlock" => TextBlock,
        "Timestamp" => Timestamp, "TokenId" => TokenId, "TokenInfo" => TokenInfo,
        "TokenUsage" => TokenUsage, "ToolCallItem" => ToolCallItem, "ToolContent" => ToolContent,
        "ToolDiff" => ToolDiff, "ToolInfo" => ToolInfo, "ToolKind" => ToolKind,
        "ToolLocation" => ToolLocation, "ToolTerminal" => ToolTerminal, "ToolText" => ToolText,
        "TransportInfo" => TransportInfo, "TransportKind" => TransportKind, "Turn" => Turn,
        "TurnCheckpoint" => TurnCheckpoint, "TurnCompletedData" => TurnCompletedData,
        "TurnCompletedEvent" => TurnCompletedEvent, "TurnId" => TurnId,
        "TurnInterruptParams" => TurnInterruptParams, "TurnInterruptResult" => TurnInterruptResult,
        "TurnStartParams" => TurnStartParams, "TurnStartResult" => TurnStartResult,
        "TurnStartedData" => TurnStartedData, "TurnStartedEvent" => TurnStartedEvent,
        "TurnStatus" => TurnStatus, "TurnSteerParams" => TurnSteerParams,
        "TurnSteerResult" => TurnSteerResult, "Usage" => Usage, "UsageDetail" => UsageDetail,
        "UsageEvent" => UsageEvent, "UsageFilter" => UsageFilter, "UsageGroup" => UsageGroup,
        "UsageGroupBy" => UsageGroupBy, "UsagePurpose" => UsagePurpose, "UsageRow" => UsageRow,
        "UsageSummaryParams" => UsageSummaryParams, "UsageSummaryResult" => UsageSummaryResult,
        "UsageTurnsParams" => UsageTurnsParams, "UsageTurnsResult" => UsageTurnsResult,
        "UsageUpdatedData" => UsageUpdatedData, "UserMessageItem" => UserMessageItem,
        "Workspace" => Workspace, "WorkspaceCapabilities" => WorkspaceCapabilities,
        "WorkspaceDiffParams" => WorkspaceDiffParams, "WorkspaceDiffResult" => WorkspaceDiffResult,
        "WorkspaceMode" => WorkspaceMode, "WorkspaceRevertParams" => WorkspaceRevertParams,
        "WorkspaceRevertResult" => WorkspaceRevertResult, "WorkspaceSpec" => WorkspaceSpec,
        "WorktreeWorkspace" => WorktreeWorkspace,
        "Machine" => Machine, "MachineId" => MachineId, "MachineTarget" => MachineTarget,
        "MachineStatus" => MachineStatus, "SshTarget" => SshTarget,
        "MachineListParams" => MachineListParams, "MachineListResult" => MachineListResult,
        "MachineAddParams" => MachineAddParams, "MachineAddResult" => MachineAddResult,
        "MachineRemoveParams" => MachineRemoveParams,
        "MachineRemoveResult" => MachineRemoveResult,
        "MachineConnectParams" => MachineConnectParams,
        "MachineConnectResult" => MachineConnectResult,
        "MachineChangedData" => MachineChangedData, "ProjectRemote" => ProjectRemote,
        "ProjectCapabilities" => ProjectCapabilities,
        "ProjectCreateParams" => ProjectCreateParams, "ProjectCreateResult" => ProjectCreateResult,
        "RepositoryKind" => RepositoryKind, "RepositoryVisibility" => RepositoryVisibility,
        "WorkspaceStatusParams" => WorkspaceStatusParams,
        "WorkspaceStatusResult" => WorkspaceStatusResult,
        "WorkspaceFile" => WorkspaceFile, "WorkspaceCommit" => WorkspaceCommit,
        "WorkspacePushParams" => WorkspacePushParams, "WorkspacePushResult" => WorkspacePushResult,
        "WorkspacePullRequestParams" => WorkspacePullRequestParams,
        "WorkspacePullRequestResult" => WorkspacePullRequestResult,
        "WorkspacePushedData" => WorkspacePushedData,
    }
}
