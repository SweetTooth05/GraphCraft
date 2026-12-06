//! OpenAI-compatible `/chat/completions` provider.
//!
//! This covers OpenAI itself plus DeepSeek, OpenRouter, Groq, Mistral,
//! Together, xAI, Ollama, LM Studio and any custom compatible server.

use crate::http::{Payload, payload, post_json};
use crate::provider::Provider;
use crate::sse::read_events;
use crate::{
    AgentError, ChatMessage, ChatRequest, ChatResponse, Delta, ProviderConfig, ToolCall, Usage,
};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// The shared OpenAI-compatible provider.
pub(crate) struct OpenAiProvider;

impl Provider for OpenAiProvider {
    fn chat(
        &mut self,
        cfg: &ProviderConfig,
        key: Option<&str>,
        req: ChatRequest,
        on: &mut dyn FnMut(Delta),
    ) -> Result<ChatResponse, AgentError> {
        let body = build_request(cfg, &req);
        let headers = request_headers(cfg, key);
        let url = endpoint(cfg);
        let response = post_json(&url, &headers, &body, key)?;
        match payload(response, key)? {
            Payload::Json(value) => parse_json_response(&value, on),
            Payload::Sse(reader) => {
                let mut stream = OpenAiStream::default();
                read_events(reader, &mut |_event, data| {
                    if data.trim() == "[DONE]" {
                        return Ok(true);
                    }
                    stream.handle_data(data, on)?;
                    Ok(false)
                })?;
                Ok(stream.finish(on))
            }
        }
    }
}

fn endpoint(cfg: &ProviderConfig) -> String {
    format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'))
}

fn request_headers(cfg: &ProviderConfig, key: Option<&str>) -> Vec<(String, String)> {
    let mut headers = vec![
        ("accept".to_string(), "text/event-stream".to_string()),
        ("content-type".to_string(), "application/json".to_string()),
    ];
    if let Some(key) = key.filter(|k| crate::nonempty(k)) {
        headers.push(("authorization".to_string(), format!("Bearer {key}")));
        // OpenRouter recommends these for attribution but ignores them if absent.
        if cfg.base_url.contains("openrouter.ai") {
            headers.push((
                "http-referer".to_string(),
                "https://graphcraft.local".to_string(),
            ));
            headers.push(("x-title".to_string(), "GraphCraft".to_string()));
        }
    }
    for (name, value) in &cfg.headers {
        headers.retain(|(existing, _)| !existing.eq_ignore_ascii_case(name));
        headers.push((name.clone(), value.clone()));
    }
    headers
}

fn build_request(cfg: &ProviderConfig, req: &ChatRequest) -> Value {
    let mut messages: Vec<Value> = Vec::new();
    if !req.system.trim().is_empty() {
        messages.push(json!({ "role": "system", "content": req.system }));
    }
    for message in &req.messages {
        messages.push(encode_message(message));
    }

    let mut body = Map::new();
    body.insert("model".into(), json!(cfg.model));
    body.insert("messages".into(), Value::Array(messages));
    body.insert("temperature".into(), json!(req.temperature));
    body.insert("max_tokens".into(), json!(req.max_tokens.max(1)));
    body.insert("stream".into(), json!(true));
    if !is_local(&cfg.base_url) {
        body.insert("stream_options".into(), json!({ "include_usage": true }));
    }
    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "type": "function",
                    "function": {
                        "name": tool.name,
                        "description": tool.description,
                        "parameters": schema(&tool.parameters),
                    }
                })
            })
            .collect();
        body.insert("tools".into(), Value::Array(tools));
    }
    Value::Object(body)
}

fn schema(parameters: &Value) -> Value {
    if parameters.is_object() {
        parameters.clone()
    } else {
        crate::empty_object()
    }
}

fn is_local(base_url: &str) -> bool {
    let base = base_url.to_ascii_lowercase();
    base.contains("localhost")
        || base.contains("127.0.0.1")
        || base.contains("0.0.0.0")
        || base.contains("[::1]")
}

fn encode_message(message: &ChatMessage) -> Value {
    match message.role.as_str() {
        "system" => json!({ "role": "system", "content": message.content }),
        "tool" => json!({
            "role": "tool",
            "tool_call_id": message.tool_call_id.clone().unwrap_or_default(),
            "content": message.content,
        }),
        "assistant" => {
            if message.tool_calls.is_empty() {
                json!({ "role": "assistant", "content": message.content })
            } else {
                let calls: Vec<Value> = message
                    .tool_calls
                    .iter()
                    .map(|call| {
                        json!({
                            "id": call.id,
                            "type": "function",
                            "function": {
                                "name": call.name,
                                "arguments": arguments_string(&call.arguments),
                            }
                        })
                    })
                    .collect();
                json!({
                    "role": "assistant",
                    "content": if message.content.is_empty() { Value::Null } else { json!(message.content) },
                    "tool_calls": calls,
                })
            }
        }
        _ => {
            let mut value = json!({ "role": "user", "content": message.content });
            if let Some(name) = &message.name {
                value["name"] = json!(name);
            }
            value
        }
    }
}

fn arguments_string(arguments: &Value) -> String {
    serde_json::to_string(arguments).unwrap_or_else(|_| "{}".into())
}

fn parse_arguments(raw: &str) -> Value {
    let raw = raw.trim();
    if raw.is_empty() {
        return json!({});
    }
    match serde_json::from_str::<Value>(raw) {
        Ok(value) if value.is_object() => value,
        Ok(value) => json!({ "value": value }),
        Err(_) => json!({ "__raw": raw }),
    }
}

#[derive(Default)]
struct ToolCallBuffer {
    id: String,
    name: String,
    arguments: String,
}

impl ToolCallBuffer {
    fn into_call(self, index: usize) -> ToolCall {
        let id = if self.id.is_empty() {
            format!("call_{index}")
        } else {
            self.id
        };
        ToolCall {
            id,
            name: self.name,
            arguments: parse_arguments(&self.arguments),
        }
    }
}

/// Accumulator for OpenAI stream chunks.
#[derive(Default)]
pub(crate) struct OpenAiStream {
    text: String,
    thinking: String,
    tools: BTreeMap<usize, ToolCallBuffer>,
    calls: Vec<ToolCall>,
    usage: Usage,
    usage_reported: bool,
    finish: String,
}

impl OpenAiStream {
    /// Consume one `data:` payload. `finish` must be called when the stream ends.
    pub(crate) fn handle_data(
        &mut self,
        data: &str,
        on: &mut dyn FnMut(Delta),
    ) -> Result<(), AgentError> {
        let value: Value = serde_json::from_str(data)
            .map_err(|e| AgentError::Provider(format!("invalid OpenAI stream JSON: {e}")))?;
        if let Some(error) = value.get("error") {
            return Err(AgentError::Provider(error_text(error)));
        }

        if let Some(usage) = value.get("usage").filter(|u| !u.is_null()) {
            self.usage = parse_usage(usage);
            if !self.usage_reported {
                self.usage_reported = true;
                on(Delta::Usage(self.usage));
            }
        }

        let Some(choice) = value
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|choices| choices.first())
        else {
            return Ok(());
        };

        if let Some(delta) = choice.get("delta") {
            if let Some(text) = delta.get("content").and_then(text_of) {
                self.text.push_str(&text);
                on(Delta::Text(text));
            }
            if let Some(thinking) = delta.get("reasoning_content").and_then(text_of) {
                self.thinking.push_str(&thinking);
                on(Delta::Thinking(thinking));
            } else if let Some(thinking) = delta.get("reasoning").and_then(text_of) {
                self.thinking.push_str(&thinking);
                on(Delta::Thinking(thinking));
            }
            if let Some(tool_calls) = delta.get("tool_calls").and_then(Value::as_array) {
                for (position, fragment) in tool_calls.iter().enumerate() {
                    let index = fragment
                        .get("index")
                        .and_then(Value::as_u64)
                        .map(|i| i as usize)
                        .unwrap_or(position);
                    let buffer = self.tools.entry(index).or_default();
                    if let Some(id) = fragment.get("id").and_then(Value::as_str) {
                        buffer.id.push_str(id);
                    }
                    if let Some(function) = fragment.get("function") {
                        if let Some(name) = function.get("name").and_then(Value::as_str) {
                            buffer.name.push_str(name);
                        }
                        if let Some(arguments) = function.get("arguments") {
                            match arguments {
                                Value::String(text) => buffer.arguments.push_str(text),
                                Value::Null => {}
                                other => {
                                    buffer.arguments.push_str(&arguments_string(other));
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            self.finish = reason.to_string();
        }
        Ok(())
    }

    /// Emit reassembled tool calls and return the final response.
    pub(crate) fn finish(mut self, on: &mut dyn FnMut(Delta)) -> ChatResponse {
        for (index, buffer) in std::mem::take(&mut self.tools) {
            let call = buffer.into_call(index);
            on(Delta::ToolCall(call.clone()));
            self.calls.push(call);
        }
        if !self.usage_reported
            && (self.usage.prompt_tokens > 0 || self.usage.completion_tokens > 0)
        {
            self.usage_reported = true;
            on(Delta::Usage(self.usage));
        }
        if self.finish.is_empty() {
            self.finish = if self.calls.is_empty() {
                "stop".into()
            } else {
                "tool_calls".into()
            };
        }
        ChatResponse {
            text: self.text,
            tool_calls: self.calls,
            usage: self.usage,
            finish: self.finish,
        }
    }
}

fn text_of(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Array(parts) => {
            let text: String = parts
                .iter()
                .filter_map(|part| {
                    part.get("text")
                        .and_then(Value::as_str)
                        .or_else(|| part.as_str())
                })
                .collect();
            if text.is_empty() { None } else { Some(text) }
        }
        _ => None,
    }
}

fn parse_usage(value: &Value) -> Usage {
    Usage {
        prompt_tokens: value
            .get("prompt_tokens")
            .and_then(Value::as_u64)
            .or_else(|| value.get("input_tokens").and_then(Value::as_u64))
            .unwrap_or(0),
        completion_tokens: value
            .get("completion_tokens")
            .and_then(Value::as_u64)
            .or_else(|| value.get("output_tokens").and_then(Value::as_u64))
            .unwrap_or(0),
    }
}

fn parse_json_response(
    value: &Value,
    on: &mut dyn FnMut(Delta),
) -> Result<ChatResponse, AgentError> {
    if let Some(error) = value.get("error") {
        return Err(AgentError::Provider(error_text(error)));
    }
    let choice = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first());
    let mut response = ChatResponse::default();
    if let Some(usage) = value.get("usage").filter(|u| !u.is_null()) {
        response.usage = parse_usage(usage);
        if response.usage.prompt_tokens > 0 || response.usage.completion_tokens > 0 {
            on(Delta::Usage(response.usage));
        }
    }
    let Some(choice) = choice else {
        return Err(AgentError::Provider("response contained no choices".into()));
    };
    if let Some(message) = choice.get("message") {
        if let Some(text) = message.get("content").and_then(text_of) {
            response.text.push_str(&text);
            on(Delta::Text(text));
        }
        if let Some(thinking) = message
            .get("reasoning_content")
            .or_else(|| message.get("reasoning"))
            .and_then(text_of)
        {
            on(Delta::Thinking(thinking));
        }
        if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
            for (index, call) in calls.iter().enumerate() {
                let id = call
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("call_{index}"));
                let name = call
                    .get("function")
                    .and_then(|f| f.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let arguments = call
                    .get("function")
                    .and_then(|f| f.get("arguments"))
                    .map(|a| match a {
                        Value::String(text) => parse_arguments(text),
                        other if other.is_object() => other.clone(),
                        _ => json!({}),
                    })
                    .unwrap_or_else(|| json!({}));
                response.tool_calls.push(ToolCall {
                    id,
                    name,
                    arguments,
                });
            }
        }
    }
    response.finish = choice
        .get("finish_reason")
        .and_then(Value::as_str)
        .unwrap_or(if response.tool_calls.is_empty() {
            "stop"
        } else {
            "tool_calls"
        })
        .to_string();
    for call in &response.tool_calls {
        on(Delta::ToolCall(call.clone()));
    }
    Ok(response)
}

pub(crate) fn error_text(error: &Value) -> String {
    if let Some(message) = error.get("message").and_then(Value::as_str) {
        return message.to_string();
    }
    if let Some(text) = error.as_str() {
        return text.to_string();
    }
    crate::error::truncate(&error.to_string(), 2000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Preset, ProviderKind};

    fn config() -> ProviderConfig {
        ProviderConfig::from_preset(&Preset {
            id: "test",
            label: "test",
            kind: ProviderKind::OpenAi,
            base_url: "https://example.test/v1",
            default_model: "m",
            env_var: "TEST_KEY",
            needs_key: false,
            notes: "",
        })
    }

    #[test]
    fn stream_reassembles_text_thinking_and_usage() {
        let mut stream = OpenAiStream::default();
        let mut events = Vec::new();
        stream
            .handle_data(
                r#"{"choices":[{"delta":{"content":"Hello "}}]}"#,
                &mut |d| events.push(d),
            )
            .unwrap();
        stream
            .handle_data(
                r#"{"choices":[{"delta":{"content":"world","reasoning_content":"plan"},"finish_reason":"stop"}],"usage":{"prompt_tokens":7,"completion_tokens":2}}"#,
                &mut |d| events.push(d),
            )
            .unwrap();
        let response = stream.finish(&mut |d| events.push(d));
        assert_eq!(response.text, "Hello world");
        assert_eq!(
            response.usage,
            Usage {
                prompt_tokens: 7,
                completion_tokens: 2
            }
        );
        assert_eq!(response.finish, "stop");
        assert!(
            events
                .iter()
                .any(|d| matches!(d, Delta::Thinking(t) if t == "plan"))
        );
        assert_eq!(
            events
                .iter()
                .filter(|d| matches!(d, Delta::Text(_)))
                .count(),
            2
        );
        assert_eq!(
            events
                .iter()
                .filter(|d| matches!(d, Delta::Usage(_)))
                .count(),
            1
        );
    }

    #[test]
    fn stream_reassembles_tool_call_fragments_by_index() {
        let mut stream = OpenAiStream::default();
        let mut events = Vec::new();
        let chunks = [
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_a","function":{"name":"get_","arguments":"{\"city\":"}}]}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":1,"id":"call_b","function":{"name":"other","arguments":"{\"n\":1}"}}]}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"bc","function":{"name":"weather","arguments":"\"Paris\"}"}}]}}]}"#,
            r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#,
        ];
        for chunk in chunks {
            stream.handle_data(chunk, &mut |d| events.push(d)).unwrap();
        }
        let response = stream.finish(&mut |d| events.push(d));
        assert_eq!(response.tool_calls.len(), 2);
        assert_eq!(response.tool_calls[0].id, "call_abc");
        assert_eq!(response.tool_calls[0].name, "get_weather");
        assert_eq!(response.tool_calls[0].arguments, json!({ "city": "Paris" }));
        assert_eq!(response.tool_calls[1].name, "other");
        assert_eq!(response.tool_calls[1].arguments, json!({ "n": 1 }));
        assert_eq!(response.finish, "tool_calls");
        assert_eq!(
            events
                .iter()
                .filter(|d| matches!(d, Delta::ToolCall(_)))
                .count(),
            2
        );
    }

    #[test]
    fn non_streaming_response_is_accepted() {
        let value = json!({
            "choices": [{
                "message": {
                    "content": "hi",
                    "tool_calls": [{
                        "id": "abc",
                        "function": { "name": "f", "arguments": "{\"x\":2}" }
                    }]
                },
                "finish_reason": "tool_calls"
            }],
            "usage": { "prompt_tokens": 3, "completion_tokens": 4 }
        });
        let mut events = Vec::new();
        let response = parse_json_response(&value, &mut |d| events.push(d)).unwrap();
        assert_eq!(response.text, "hi");
        assert_eq!(response.tool_calls[0].arguments, json!({ "x": 2 }));
        assert_eq!(response.usage.completion_tokens, 4);
        assert!(!events.is_empty());
    }

    #[test]
    fn request_encodes_tool_history_without_leaking_key() {
        let cfg = config();
        let req = ChatRequest {
            system: "be brief".into(),
            messages: vec![
                ChatMessage::user("hi"),
                ChatMessage::assistant(
                    "",
                    vec![ToolCall {
                        id: "c1".into(),
                        name: "f".into(),
                        arguments: json!({ "x": 1 }),
                    }],
                ),
                ChatMessage {
                    role: "tool".into(),
                    content: "{\"ok\":true}".into(),
                    tool_calls: vec![],
                    tool_call_id: Some("c1".into()),
                    name: Some("f".into()),
                },
            ],
            tools: vec![crate::ToolDef {
                name: "f".into(),
                description: "d".into(),
                parameters: json!({ "type": "object" }),
            }],
            temperature: 0.0,
            max_tokens: 16,
        };
        let body = build_request(&cfg, &req);
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][1]["content"], "hi");
        assert_eq!(body["messages"][2]["content"], Value::Null);
        assert_eq!(
            body["messages"][2]["tool_calls"][0]["function"]["arguments"],
            "{\"x\":1}"
        );
        assert_eq!(body["messages"][3]["tool_call_id"], "c1");
        assert_eq!(body["tools"][0]["function"]["name"], "f");
        let headers = request_headers(&cfg, Some("sk-never-print"));
        assert!(
            headers
                .iter()
                .any(|(name, value)| name == "authorization" && value == "Bearer sk-never-print")
        );
    }
}
