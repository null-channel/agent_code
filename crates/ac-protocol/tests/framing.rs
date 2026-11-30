//! Line framing and the JSON-RPC envelope.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use ac_protocol::SessionId;
use ac_protocol::error::{ErrorCode, ErrorObject};
use ac_protocol::framing::{FrameError, MAX_MESSAGE_BYTES, decode_line, encode_line};
use ac_protocol::jsonrpc::{Message, MessageError, RpcId, RpcNotification, RpcResponse};
use ac_protocol::methods::{self, SessionGet, SessionGetParams};
use serde_json::json;

#[test]
fn embedded_newlines_survive() {
    let n = RpcNotification::new(
        "event",
        Some(json!({"text": "line one\nline two\r\n\tend"})),
    );
    let line = encode_line(&Message::from(n.clone())).unwrap();
    assert_eq!(line.iter().filter(|b| **b == b'\n').count(), 1);
    assert_eq!(line.last(), Some(&b'\n'));
    let back = decode_line(&line).unwrap();
    assert_eq!(back, Message::Notification(n));
}

#[test]
fn decode_accepts_crlf_and_missing_terminator() {
    let raw = br#"{"jsonrpc":"2.0","method":"ping"}"#;
    assert!(decode_line(raw).is_ok());
    let mut crlf = raw.to_vec();
    crlf.extend_from_slice(b"\r\n");
    assert!(decode_line(&crlf).is_ok());
}

#[test]
fn oversize_is_a_typed_error() {
    let big = "x".repeat(MAX_MESSAGE_BYTES);
    let n = RpcNotification::new("event", Some(json!({ "text": big })));
    assert!(matches!(
        encode_line(&n),
        Err(FrameError::TooLarge {
            max: MAX_MESSAGE_BYTES,
            ..
        })
    ));
    let mut line = vec![b' '; MAX_MESSAGE_BYTES + 1];
    line.push(b'\n');
    assert!(matches!(
        decode_line(&line),
        Err(FrameError::TooLarge { .. })
    ));
}

#[test]
fn malformed_lines_are_typed_errors() {
    assert!(matches!(
        decode_line(b"{not json}\n"),
        Err(FrameError::Json(_))
    ));
    assert!(matches!(decode_line(b"\n"), Err(FrameError::Empty)));
    assert!(matches!(
        decode_line(b"{}\n{}\n"),
        Err(FrameError::EmbeddedNewline)
    ));
    assert!(matches!(
        decode_line(b"\xff\xfe\n"),
        Err(FrameError::InvalidUtf8)
    ));
    assert!(matches!(
        decode_line(b"[1,2]\n"),
        Err(FrameError::Message(MessageError::NotAnObject))
    ));
    assert!(matches!(
        decode_line(br#"{"jsonrpc":"2.0"}"#),
        Err(FrameError::Message(MessageError::Unrecognised))
    ));
    assert!(matches!(
        decode_line(br#"{"jsonrpc":"1.0","method":"x"}"#),
        Err(FrameError::Message(MessageError::Invalid(_)))
    ));
}

#[test]
fn message_classification() {
    let m = Message::from_value(json!({"jsonrpc":"2.0","id":"a","method":"ping"})).unwrap();
    assert!(matches!(m, Message::Request(ref r) if r.id == RpcId::String("a".into())));
    let m = Message::from_value(json!({"jsonrpc":"2.0","method":"event","id":null})).unwrap();
    assert!(matches!(m, Message::Notification(_)));
    let m = Message::from_value(json!({"jsonrpc":"2.0","id":7,"result":null})).unwrap();
    let Message::Response(r) = m else { panic!() };
    assert_eq!(r.outcome, Ok(serde_json::Value::Null));
    assert_eq!(
        serde_json::to_value(&r).unwrap(),
        json!({"jsonrpc":"2.0","id":7,"result":null})
    );
}

#[test]
fn error_response_shape() {
    let r = RpcResponse::error(Some(RpcId::Number(3)), ErrorObject::unsupported("steer"));
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["error"]["code"], -32005);
    assert_eq!(v["error"]["data"]["capability"], "steer");
    assert!(v.get("result").is_none());
    let parse_error = RpcResponse::error(None, ErrorObject::new(ErrorCode::PARSE_ERROR, "bad"));
    let v = serde_json::to_value(&parse_error).unwrap();
    assert_eq!(v["id"], serde_json::Value::Null);
    let back: RpcResponse = serde_json::from_value(v).unwrap();
    assert_eq!(back, parse_error);
}

#[test]
fn typed_request_helper() {
    let params = SessionGetParams {
        session_id: SessionId::parse("ses_1").unwrap(),
    };
    let req = methods::request::<SessionGet>(RpcId::Number(1), &params).unwrap();
    assert_eq!(req.method, "session/get");
    let line = encode_line(&req).unwrap();
    let Message::Request(back) = decode_line(&line).unwrap() else {
        panic!()
    };
    let call = methods::ClientCall::parse(&back.method, back.params).unwrap();
    assert_eq!(call, methods::ClientCall::SessionGet(params));
}

#[test]
fn absent_params_mean_empty_object() {
    let call = methods::ClientCall::parse("ping", None).unwrap();
    assert_eq!(call.method(), "ping");
    let err = methods::ClientCall::parse("session/get", None).unwrap_err();
    assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
    let err = methods::ClientCall::parse("nope/nope", None).unwrap_err();
    assert_eq!(err.code, ErrorCode::METHOD_NOT_FOUND);
}
