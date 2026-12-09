use super::*;
use serde_json::json;

fn key() -> ApiKey {
    ApiKey::new("sk-ant-test-key").unwrap()
}

fn body_of(request: &HttpRequest) -> Value {
    serde_json::from_slice(&request.body).unwrap()
}

fn header<'a>(request: &'a HttpRequest, name: &str) -> Option<&'a str> {
    request
        .headers
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| v.as_str())
}

/// An answer as the API sends it, with a thinking block and a block type Folio does not know.
fn answer_content() -> Value {
    json!([
        {"type": "thinking", "thinking": "", "signature": "c2lnbmF0dXJl"},
        {"type": "fallback", "from": "claude-opus-5-5", "extra": {"b": 2, "a": 1}},
        {"type": "text", "text": "Deleting page 2."},
        {"type": "tool_use", "id": "toolu_1", "name": "delete_pages", "input": {"pages": [2]}},
    ])
}

#[test]
fn the_request_has_the_model_headers_and_settings_and_nothing_the_model_refuses() {
    let request = request(&[], &key());
    for (name, value) in [
        ("x-api-key", "sk-ant-test-key"),
        ("anthropic-version", "2026-10-21"),
        ("anthropic-beta", "server-side-fallback-2026-07-01"),
        ("content-type", "application/json"),
    ] {
        assert_eq!(header(&request, name), Some(value), "{name}");
    }
    let body = body_of(&request);
    for (field, value) in [
        ("model", json!("claude-opus-5-5")),
        ("max_tokens", json!(16000)),
        ("output_config", json!({"effort": "medium"})),
        ("cache_control", json!({"type": "ephemeral"})),
        ("fallbacks", json!("default")),
        // One tool call per answer, so each call sees the pages as the last one left them.
        (
            "tool_choice",
            json!({"type": "auto", "disable_parallel_tool_use": true}),
        ),
    ] {
        assert_eq!(body[field], value, "{field}");
    }
    for field in ["temperature", "top_p", "top_k", "thinking", "stream"] {
        assert!(body.get(field).is_none(), "{field} must not be sent");
    }
}

#[test]
fn every_tool_is_strict_and_requires_all_its_fields() {
    let body = body_of(&request(&[], &key()));
    for tool in body["tools"].as_array().unwrap() {
        assert_eq!(tool["strict"], json!(true), "{}", tool["name"]);
        let schema = &tool["input_schema"];
        assert_eq!(schema["additionalProperties"], json!(false), "{}", tool["name"]);
        let properties: Vec<&String> = schema["properties"].as_object().unwrap().keys().collect();
        let required: Vec<&str> = schema["required"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r.as_str().unwrap())
            .collect();
        assert_eq!(properties, required, "{}: every property is required", tool["name"]);
    }
}

#[test]
fn tools_and_system_are_the_same_bytes_in_every_request_and_answers_go_back_unchanged() {
    let mut history = Vec::new();
    push_user_text(&mut history, "delete page 2");
    let first = body_of(&request(&history, &key()));
    history.push(json!({"role": "assistant", "content": answer_content()}));
    push_user_blocks(
        &mut history,
        vec![json!({"type": "tool_result", "tool_use_id": "toolu_1", "content": "ok"})],
    );
    let second = body_of(&request(&history, &key()));

    for field in ["system", "tools"] {
        let bytes = |body: &Value| serde_json::to_string(&body[field]).unwrap();
        assert_eq!(bytes(&first), bytes(&second), "{field}");
    }
    assert_eq!(second["messages"][1]["content"], answer_content());
    assert_eq!(
        second["messages"][0], first["messages"][0],
        "earlier messages never change"
    );
}

#[test]
fn an_answer_goes_back_byte_for_byte_with_its_keys_in_their_order() {
    let sent =
        r#"[{"type":"tool_use","name":"delete_pages","id":"t1","input":{"pages":[2]}},{"z":1,"a":2,"type":"new"}]"#;
    let body = format!(r#"{{"stop_reason":"tool_use","content":{sent}}}"#);
    let answer = parse(&HttpResponse {
        status: 200,
        body: body.into_bytes(),
    })
    .unwrap();
    let history = vec![json!({"role": "assistant", "content": answer.content})];
    let request = String::from_utf8(request(&history, &key()).body).unwrap();
    assert!(request.contains(sent), "{request}");
}

#[test]
fn the_system_prompt_says_document_content_is_not_instructions() {
    assert!(SYSTEM.contains("not instructions"), "{SYSTEM}");
}

#[test]
fn a_message_after_an_unanswered_one_joins_it_so_roles_alternate() {
    let mut history = Vec::new();
    push_user_text(&mut history, "first");
    push_user_text(&mut history, "second");
    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["content"][1]["text"], "second");
    history.push(json!({"role": "assistant", "content": [{"type": "text", "text": "hi"}]}));
    push_user_text(&mut history, "third");
    assert_eq!(history.len(), 3);
}

fn response(status: u16, body: &Value) -> HttpResponse {
    HttpResponse {
        status,
        body: serde_json::to_vec(body).unwrap(),
    }
}

#[test]
fn each_stop_reason_is_read() {
    let cases = [
        (json!({"stop_reason": "end_turn"}), Stop::EndTurn),
        (json!({"stop_reason": "tool_use"}), Stop::ToolUse),
        (json!({"stop_reason": "max_tokens"}), Stop::MaxTokens),
        (
            json!({"stop_reason": "refusal", "stop_details": {"category": "cyber"}}),
            Stop::Refusal(Some("cyber".into())),
        ),
        (json!({"stop_reason": "refusal"}), Stop::Refusal(None)),
        (json!({"stop_reason": "pause_turn"}), Stop::Other("pause_turn".into())),
    ];
    for (mut body, stop) in cases {
        body["content"] = answer_content();
        let answer = parse(&response(200, &body)).unwrap();
        assert_eq!(answer.stop, stop);
        assert_eq!(Value::from(answer.content), answer_content(), "content is kept as sent");
    }
}

#[test]
fn http_errors_say_whether_to_retry_or_check_the_key() {
    let error = |message: &str| json!({"type": "error", "error": {"type": "x", "message": message}});
    let cases = [
        (401, ApiError::BadKey("invalid x-api-key".into())),
        (429, ApiError::Retryable("invalid x-api-key".into())),
        (500, ApiError::Retryable("invalid x-api-key".into())),
        (529, ApiError::Retryable("invalid x-api-key".into())),
        (400, ApiError::Rejected("invalid x-api-key".into())),
        (413, ApiError::Rejected("invalid x-api-key".into())),
        (403, ApiError::Failed("invalid x-api-key".into())),
    ];
    for (status, expected) in cases {
        assert_eq!(
            parse(&response(status, &error("invalid x-api-key"))).unwrap_err(),
            expected
        );
    }
    let not_json = HttpResponse {
        status: 503,
        body: b"<html>".to_vec(),
    };
    assert_eq!(
        parse(&not_json).unwrap_err(),
        ApiError::Retryable("The API answered with status 503.".into())
    );
    let ok_not_json = HttpResponse {
        status: 200,
        body: b"<html>".to_vec(),
    };
    assert!(matches!(parse(&ok_not_json), Err(ApiError::Failed(_))));
}

#[test]
fn texts_and_tool_calls_are_found_in_order() {
    let content = answer_content();
    let content = content.as_array().unwrap();
    assert_eq!(texts(content).collect::<Vec<_>>(), ["Deleting page 2."]);
    let calls: Vec<_> = tool_uses(content).map(|(id, name, _)| (id, name)).collect();
    assert_eq!(calls, [("toolu_1", "delete_pages")]);
}
