//! Anthropic Messages API provider (`/v1/messages`).

use crate::http::{Payload, payload, post_json};
use crate::provider::Provider;
use crate::sse::read_events;
use crate::{
    AgentError, ChatMessage, ChatRequest, ChatResponse, Delta, ProviderConfig, ToolCall, Usage,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const ANTHROPIC_VERSION: &str = "2023-06-01";

/// Anthropic Claude over the native Messages API.
pub(crate) struct AnthropicProvider;

impl Provider for AnthropicProvider {
    fn chat(
        &mut self,
        cfg: &ProviderConfig,
        key: Option<&str>,
        req: ChatRequest,
        on: &mut dyn FnMut(Delta),
    ) -> Result<ChatResponse, AgentError> {
        let body = build_request(cfg, &req);
        let headers = request_headers(cfg, key);
        let response = post_json(&endpoint(cfg), &headers, &body, key)?;
        match payload(response, key)? {
            Payload::Json(value) => parse_json_response(&value, on),
            Payload::Sse(reader) => {
                let mut stream = AnthropicStream::default();
                read_events(reader, &mut |event, data| {
                    stream.handle_event(event, data, on)
                })?;
                Ok(stream.finish(on))
            }
        }
    }
}

fn endpoint(cfg: &ProviderConfig) -> String {
    let base = cfg.base_url.trim_end_matches('/');
    if base.ends_with("/v1") {
        format!("{base}/messages")
    } else {
        format!("{base}/v1/messages")
    }
}

fn request_headers(cfg: &ProviderConfig, key: Option<&str>) -> Vec<(String, String)> {
    let mut headers = vec![
        ("accept".to_string(), "text/event-stream".to_string()),
        ("content-type".to_string(), "application/json".to_string()),
        (
            "anthropic-version".to_string(),
            ANTHROPIC_VERSION.to_string(),
        ),
    ];
    if let Some(key) = key.filter(|k| crate::nonempty(k)) {
        headers.push(("x-api-key".to_string(), key.to_string()));
    }
    for (name, value) in &cfg.headers {
        headers.retain(|(existing, _)| !existing.eq_ignore_ascii_case(name));
        headers.push((name.clone(), value.clone()));
    }
    headers
}

fn build_request(cfg: &ProviderConfig, req: &ChatRequest) -> Value {
    let mut system = req.system.trim().to_string();
    let messages = encode_messages(&req.messages, &mut system);

    let mut body = json!({
        "model": cfg.model,
        "messages": messages,
        "max_tokens": req.max_tokens.max(1),
        "temperature": req.temperature.clamp(0.0, 1.0),
        "stream": true,
    });
    if !system.is_empty() {
        body["system"] = json!(system);
    }
    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "input_schema": schema(&tool.parameters),
                })
            })
            .collect();
        body["tools"] = Value::Array(tools);
    }
    body
}

fn schema(parameters: &Value) -> Value {
    if parameters.is_object() {
        parameters.clone()
    } else {
        crate::empty_object()
    }
}

/// Encode the shared conversation as Anthropic content blocks.
///
/// System messages in history are folded into the top-level `system` string,
/// assistant tool calls become `tool_use` blocks and `role: tool` messages
/// become a user turn of `tool_result` blocks (consecutive results are merged).
fn encode_messages(messages: &[ChatMessage], system: &mut String) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut results: Vec<Value> = Vec::new();
    let mut tool_index = 0usize;

    for message in messages {
        match message.role.as_str() {
            "system" => {
                if !message.content.trim().is_empty() {
                    if !system.is_empty() {
                        system.push_str("\n\n");
                    }
                    system.push_str(&message.content);
                }
            }
            "tool" => {
                let id = message
                    .tool_call_id
                    .clone()
                    .filter(|id| !id.is_empty())
                    .unwrap_or_else(|| format!("toolu_{tool_index}"));
                tool_index += 1;
                results.push(json!({
                    "type": "tool_result",
                    "tool_use_id": id,
                    "content": message.content,
                }));
            }
            "assistant" => {
                flush_results(&mut out, &mut results);
                let mut blocks: Vec<Value> = Vec::new();
                if !message.content.is_empty() {
                    blocks.push(json!({ "type": "text", "text": message.content }));
                }
                for call in &message.tool_calls {
                    let id = if call.id.is_empty() {
                        format!("toolu_{tool_index}")
                    } else {
                        call.id.clone()
                    };
                    tool_index += 1;
                    blocks.push(json!({
                        "type": "tool_use",
                        "id": id,
                        "name": call.name,
                        "input": input_object(&call.arguments),
                    }));
                }
                if blocks.is_empty() {
                    blocks.push(json!({ "type": "text", "text": "" }));
                }
                out.push(json!({ "role": "assistant", "content": blocks }));
            }
            _ => {
                flush_results(&mut out, &mut results);
                out.push(json!({ "role": "user", "content": message.content }));
            }
        }
    }
    flush_results(&mut out, &mut results);
    out
}

fn flush_results(out: &mut Vec<Value>, results: &mut Vec<Value>) {
    if results.is_empty() {
        return;
    }
    let blocks = std::mem::take(results);
    out.push(json!({ "role": "user", "content": blocks }));
}

fn input_object(value: &Value) -> Value {
    if value.is_object() {
        value.clone()
    } else {
        json!({ "value": value })
    }
}

#[derive(Default)]
struct ToolCallBuffer {
    id: String,
    name: String,
    json: String,
}

impl ToolCallBuffer {
    fn into_call(self, index: usize) -> ToolCall {
        let id = if self.id.is_empty() {
            format!("toolu_{index}")
        } else {
            self.id
        };
        ToolCall {
            id,
            name: self.name,
            arguments: parse_arguments(&self.json),
        }
    }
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

/// Accumulator for Anthropic's typed SSE events.
#[derive(Default)]
pub(crate) struct AnthropicStream {
    text: String,
    tools: BTreeMap<usize, ToolCallBuffer>,
    calls: Vec<ToolCall>,
    usage: Usage,
    usage_reported: bool,
    finish: String,
}

impl AnthropicStream {
    /// Handle one SSE event. Returns `true` when `message_stop` was seen.
    pub(crate) fn handle_event(
        &mut self,
        event: Option<&str>,
        data: &str,
        on: &mut dyn FnMut(Delta),
    ) -> Result<bool, AgentError> {
        let value: Value = serde_json::from_str(data)
            .map_err(|e| AgentError::Provider(format!("invalid Anthropic stream JSON: {e}")))?;
        let event_type = event
            .map(str::to_string)
            .or_else(|| {
                value
                    .get("type")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_default();

        match event_type.as_str() {
            "error" => {
                let error = value.get("error").unwrap_or(&value);
                return Err(AgentError::Provider(error_text(error)));
            }
            "message_start" => {
                if let Some(usage) = value.pointer("/message/usage") {
                    merge_usage(&mut self.usage, usage);
                }
            }
            "content_block_start" => {
                let index = index_of(&value);
                if let Some(block) = value.get("content_block") {
                    match block.get("type").and_then(Value::as_str) {
                        Some("tool_use") => {
                            let mut buffer = ToolCallBuffer {
                                id: block
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                                    .to_string(),
                                name: block
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                                    .to_string(),
                                json: String::new(),
                            };
                            if let Some(input) = block.get("input")
                                && input.as_object().is_some_and(|object| !object.is_empty())
                            {
                                buffer.json = input.to_string();
                            }
                            self.tools.insert(index, buffer);
                        }
                        Some("text") => {
                            if let Some(text) = block.get("text").and_then(Value::as_str)
                                && !text.is_empty()
                            {
                                self.text.push_str(text);
                                on(Delta::Text(text.to_string()));
                            }
                        }
                        _ => {}
                    }
                }
            }
            "content_block_delta" => {
                let index = index_of(&value);
                if let Some(delta) = value.get("delta") {
                    match delta.get("type").and_then(Value::as_str) {
                        Some("text_delta") => {
                            if let Some(text) = delta.get("text").and_then(Value::as_str) {
                                self.text.push_str(text);
                                on(Delta::Text(text.to_string()));
                            }
                        }
                        Some("thinking_delta") => {
                            if let Some(text) = delta.get("thinking").and_then(Value::as_str) {
                                on(Delta::Thinking(text.to_string()));
                            }
                        }
                        Some("input_json_delta") => {
                            if let Some(partial) = delta.get("partial_json").and_then(Value::as_str)
                                && let Some(buffer) = self.tools.get_mut(&index)
                            {
                                buffer.json.push_str(partial);
                            }
                        }
                        _ => {}
                    }
                }
            }
            "content_block_stop" => {
                let index = index_of(&value);
                self.finish_tool(index, on);
            }
            "message_delta" => {
                if let Some(reason) = value.pointer("/delta/stop_reason").and_then(Value::as_str) {
                    self.finish = reason.to_string();
                }
                if let Some(usage) = value.get("usage") {
                    merge_usage(&mut self.usage, usage);
                    self.emit_usage(on);
                }
            }
            "message_stop" => {
                self.finish_all(on);
                self.emit_usage(on);
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
    }

    fn finish_tool(&mut self, index: usize, on: &mut dyn FnMut(Delta)) {
        if let Some(buffer) = self.tools.remove(&index) {
            let call = buffer.into_call(index);
            on(Delta::ToolCall(call.clone()));
            self.calls.push(call);
        }
    }

    fn finish_all(&mut self, on: &mut dyn FnMut(Delta)) {
        // Drain buffers that were not closed by a content_block_stop event.
        for (index, buffer) in std::mem::take(&mut self.tools) {
            let call = buffer.into_call(index);
            on(Delta::ToolCall(call.clone()));
            self.calls.push(call);
        }
    }

    fn emit_usage(&mut self, on: &mut dyn FnMut(Delta)) {
        if !self.usage_reported
            && (self.usage.prompt_tokens > 0 || self.usage.completion_tokens > 0)
        {
            self.usage_reported = true;
            on(Delta::Usage(self.usage));
        }
    }

    /// Finish the stream, including any unclosed tool blocks.
    pub(crate) fn finish(mut self, on: &mut dyn FnMut(Delta)) -> ChatResponse {
        self.finish_all(on);
        self.emit_usage(on);
        if self.finish.is_empty() {
            self.finish = if self.calls.is_empty() {
                "end_turn".into()
            } else {
                "tool_use".into()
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

fn index_of(value: &Value) -> usize {
    value
        .get("index")
        .and_then(Value::as_u64)
        .map(|index| index as usize)
        .unwrap_or(0)
}

fn merge_usage(target: &mut Usage, value: &Value) {
    if let Some(input) = value
        .get("input_tokens")
        .or_else(|| value.get("prompt_tokens"))
        .and_then(Value::as_u64)
    {
        target.prompt_tokens = input;
    }
    if let Some(output) = value
        .get("output_tokens")
        .or_else(|| value.get("completion_tokens"))
        .and_then(Value::as_u64)
    {
        target.completion_tokens = output;
    }
}

fn parse_json_response(
    value: &Value,
    on: &mut dyn FnMut(Delta),
) -> Result<ChatResponse, AgentError> {
    if let Some(error) = value.get("error") {
        return Err(AgentError::Provider(error_text(error)));
    }
    let mut response = ChatResponse::default();
    if let Some(content) = value.get("content").and_then(Value::as_array) {
        for (index, block) in content.iter().enumerate() {
            match block.get("type").and_then(Value::as_str) {
                Some("text") => {
                    if let Some(text) = block.get("text").and_then(Value::as_str) {
                        response.text.push_str(text);
                        on(Delta::Text(text.to_string()));
                    }
                }
                Some("thinking") => {
                    if let Some(text) = block.get("thinking").and_then(Value::as_str) {
                        on(Delta::Thinking(text.to_string()));
                    }
                }
                Some("tool_use") => {
                    let id = block
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("toolu_{index}"));
                    let name = block
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let arguments = block
                        .get("input")
                        .map(input_object)
                        .unwrap_or_else(|| json!({}));
                    let call = ToolCall {
                        id,
                        name,
                        arguments,
                    };
                    on(Delta::ToolCall(call.clone()));
                    response.tool_calls.push(call);
                }
                _ => {}
            }
        }
    }
    if let Some(usage) = value.get("usage") {
        merge_usage(&mut response.usage, usage);
        if response.usage.prompt_tokens > 0 || response.usage.completion_tokens > 0 {
            on(Delta::Usage(response.usage));
        }
    }
    response.finish = value
        .get("stop_reason")
        .and_then(Value::as_str)
        .unwrap_or(if response.tool_calls.is_empty() {
            "end_turn"
        } else {
            "tool_use"
        })
        .to_string();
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
            id: "anthropic",
            label: "Anthropic",
            kind: ProviderKind::Anthropic,
            base_url: "https://api.anthropic.com",
            default_model: "claude",
            env_var: "ANTHROPIC_API_KEY",
            needs_key: true,
            notes: "",
        })
    }

    #[test]
    fn stream_handles_text_tool_use_and_usage() {
        let mut stream = AnthropicStream::default();
        let mut events = Vec::new();
        let sequence = [
            (
                "message_start",
                r#"{"type":"message_start","message":{"usage":{"input_tokens":10}}}"#,
            ),
            (
                "content_block_start",
                r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
            ),
            (
                "content_block_delta",
                r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hi "}}"#,
            ),
            (
                "content_block_stop",
                r#"{"type":"content_block_stop","index":0}"#,
            ),
            (
                "content_block_start",
                r#"{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_1","name":"lookup","input":{}}}"#,
            ),
            (
                "content_block_delta",
                r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"q\":"}}"#,
            ),
            (
                "content_block_delta",
                r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"\"cats\"}"}}"#,
            ),
            (
                "content_block_stop",
                r#"{"type":"content_block_stop","index":1}"#,
            ),
            (
                "message_delta",
                r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":5}}"#,
            ),
            ("message_stop", r#"{"type":"message_stop"}"#),
        ];
        for (event, data) in sequence {
            let stopped = stream
                .handle_event(Some(event), data, &mut |d| events.push(d))
                .unwrap();
            assert_eq!(stopped, event == "message_stop");
        }
        let response = stream.finish(&mut |d| events.push(d));
        assert_eq!(response.text, "Hi ");
        assert_eq!(response.tool_calls.len(), 1);
        assert_eq!(response.tool_calls[0].id, "toolu_1");
        assert_eq!(response.tool_calls[0].name, "lookup");
        assert_eq!(response.tool_calls[0].arguments, json!({ "q": "cats" }));
        assert_eq!(
            response.usage,
            Usage {
                prompt_tokens: 10,
                completion_tokens: 5
            }
        );
        assert_eq!(response.finish, "tool_use");
        assert_eq!(
            events
                .iter()
                .filter(|d| matches!(d, Delta::Usage(_)))
                .count(),
            1
        );
        assert_eq!(
            events
                .iter()
                .filter(|d| matches!(d, Delta::ToolCall(_)))
                .count(),
            1
        );
    }

    #[test]
    fn request_maps_tool_results_and_system_separately() {
        let cfg = config();
        let req = ChatRequest {
            system: "base system".into(),
            messages: vec![
                ChatMessage::system("extra system"),
                ChatMessage::user("hello"),
                ChatMessage::assistant(
                    "using a tool",
                    vec![ToolCall {
                        id: "toolu_a".into(),
                        name: "f".into(),
                        arguments: json!({ "x": 1 }),
                    }],
                ),
                ChatMessage {
                    role: "tool".into(),
                    content: "{\"ok\":true}".into(),
                    tool_calls: vec![],
                    tool_call_id: Some("toolu_a".into()),
                    name: Some("f".into()),
                },
            ],
            tools: vec![crate::ToolDef {
                name: "f".into(),
                description: "d".into(),
                parameters: json!({ "type": "object" }),
            }],
            temperature: 0.3,
            max_tokens: 64,
        };
        let body = build_request(&cfg, &req);
        assert_eq!(body["system"], "base system\n\nextra system");
        assert_eq!(body["messages"][0]["role"], "user");
        assert_eq!(body["messages"][1]["role"], "assistant");
        assert_eq!(body["messages"][1]["content"][1]["type"], "tool_use");
        assert_eq!(body["messages"][2]["role"], "user");
        assert_eq!(body["messages"][2]["content"][0]["type"], "tool_result");
        assert_eq!(body["messages"][2]["content"][0]["tool_use_id"], "toolu_a");
        assert_eq!(body["tools"][0]["input_schema"]["type"], "object");
        assert!(!body.to_string().contains("api_key"));
    }

    #[test]
    fn non_streaming_content_blocks_are_parsed() {
        let value = json!({
            "content": [
                {"type":"text","text":"answer"},
                {"type":"tool_use","id":"toolu_9","name":"f","input":{"a":1}}
            ],
            "stop_reason": "tool_use",
            "usage": {"input_tokens": 2, "output_tokens": 3}
        });
        let mut events = Vec::new();
        let response = parse_json_response(&value, &mut |d| events.push(d)).unwrap();
        assert_eq!(response.text, "answer");
        assert_eq!(response.tool_calls[0].arguments, json!({ "a": 1 }));
        assert_eq!(response.usage.prompt_tokens, 2);
        assert_eq!(response.finish, "tool_use");
        assert!(events.iter().any(|d| matches!(d, Delta::ToolCall(_))));
    }
}
