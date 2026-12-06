//! Google Gemini provider (`generateContent` / `streamGenerateContent`).

use crate::http::{Payload, payload, post_json};
use crate::provider::Provider;
use crate::sse::read_events;
use crate::{
    AgentError, ChatMessage, ChatRequest, ChatResponse, Delta, ProviderConfig, ToolCall, Usage,
};
use serde_json::{Map, Value, json};

/// Gemini through the Generative Language API.
pub(crate) struct GeminiProvider;

impl Provider for GeminiProvider {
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
            Payload::Json(value) => {
                let mut stream = GeminiStream::default();
                stream.ingest(&value, on)?;
                Ok(stream.finish(on))
            }
            Payload::Sse(reader) => {
                let mut stream = GeminiStream::default();
                read_events(reader, &mut |_event, data| {
                    if data.trim() == "[DONE]" {
                        return Ok(true);
                    }
                    stream.ingest_data(data, on)
                })?;
                Ok(stream.finish(on))
            }
        }
    }
}

fn endpoint(cfg: &ProviderConfig) -> String {
    let base = cfg.base_url.trim_end_matches('/');
    let base = base.strip_suffix("/models").unwrap_or(base);
    let model = cfg.model.trim();
    let model = model.strip_prefix("models/").unwrap_or(model);
    format!("{base}/models/{model}:streamGenerateContent?alt=sse")
}

fn request_headers(cfg: &ProviderConfig, key: Option<&str>) -> Vec<(String, String)> {
    let mut headers = vec![
        ("accept".to_string(), "text/event-stream".to_string()),
        ("content-type".to_string(), "application/json".to_string()),
    ];
    if let Some(key) = key.filter(|k| crate::nonempty(k)) {
        headers.push(("x-goog-api-key".to_string(), key.to_string()));
    }
    for (name, value) in &cfg.headers {
        headers.retain(|(existing, _)| !existing.eq_ignore_ascii_case(name));
        headers.push((name.clone(), value.clone()));
    }
    headers
}

fn build_request(_cfg: &ProviderConfig, req: &ChatRequest) -> Value {
    let mut system = req.system.trim().to_string();
    let contents = encode_contents(&req.messages, &mut system);

    let mut body = Map::new();
    body.insert("contents".into(), Value::Array(contents));
    if !system.is_empty() {
        body.insert(
            "systemInstruction".into(),
            json!({ "parts": [{ "text": system }] }),
        );
    }
    if !req.tools.is_empty() {
        let declarations: Vec<Value> = req
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": gemini_schema(&tool.parameters),
                })
            })
            .collect();
        body.insert(
            "tools".into(),
            json!([{ "functionDeclarations": declarations }]),
        );
    }
    body.insert(
        "generationConfig".into(),
        json!({
            "temperature": req.temperature,
            "maxOutputTokens": req.max_tokens.max(1),
        }),
    );
    Value::Object(body)
}

/// Encode history for Gemini: `user`/`model` turns, `functionCall` parts and
/// `functionResponse` parts for tool results.
fn encode_contents(messages: &[ChatMessage], system: &mut String) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut responses: Vec<Value> = Vec::new();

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
                let name = message
                    .name
                    .clone()
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| "tool".into());
                let response = match serde_json::from_str::<Value>(&message.content) {
                    Ok(value) if value.is_object() => value,
                    Ok(value) => json!({ "content": value }),
                    Err(_) => json!({ "content": message.content }),
                };
                responses.push(json!({
                    "functionResponse": {
                        "name": name,
                        "response": response,
                    }
                }));
            }
            "assistant" => {
                flush_responses(&mut out, &mut responses);
                let mut parts: Vec<Value> = Vec::new();
                if !message.content.is_empty() {
                    parts.push(json!({ "text": message.content }));
                }
                for call in &message.tool_calls {
                    parts.push(json!({
                        "functionCall": {
                            "name": call.name,
                            "args": if call.arguments.is_object() {
                                call.arguments.clone()
                            } else {
                                json!({ "value": call.arguments })
                            },
                        }
                    }));
                }
                if parts.is_empty() {
                    parts.push(json!({ "text": "" }));
                }
                out.push(json!({ "role": "model", "parts": parts }));
            }
            _ => {
                flush_responses(&mut out, &mut responses);
                out.push(json!({
                    "role": "user",
                    "parts": [{ "text": message.content }],
                }));
            }
        }
    }
    flush_responses(&mut out, &mut responses);
    out
}

fn flush_responses(out: &mut Vec<Value>, responses: &mut Vec<Value>) {
    if responses.is_empty() {
        return;
    }
    let parts = std::mem::take(responses);
    out.push(json!({ "role": "user", "parts": parts }));
}

/// Strip JSON Schema keywords Gemini's declaration subset rejects.
fn gemini_schema(value: &Value) -> Value {
    match value {
        Value::Object(object) => {
            let mut out = Map::new();
            for (key, value) in object {
                if matches!(
                    key.as_str(),
                    "additionalProperties" | "$schema" | "$id" | "default"
                ) {
                    continue;
                }
                out.insert(key.clone(), gemini_schema(value));
            }
            Value::Object(out)
        }
        Value::Array(values) => Value::Array(values.iter().map(gemini_schema).collect()),
        other => other.clone(),
    }
}

/// Accumulator for Gemini chunks. A non-streaming response is fed through the
/// same `ingest` path, so both wire formats behave identically.
#[derive(Default)]
pub(crate) struct GeminiStream {
    text: String,
    calls: Vec<ToolCall>,
    usage: Usage,
    usage_reported: bool,
    finish: String,
    next_call: usize,
}

impl GeminiStream {
    pub(crate) fn ingest_data(
        &mut self,
        data: &str,
        on: &mut dyn FnMut(Delta),
    ) -> Result<bool, AgentError> {
        let value: Value = serde_json::from_str(data)
            .map_err(|e| AgentError::Provider(format!("invalid Gemini stream JSON: {e}")))?;
        self.ingest(&value, on)?;
        Ok(false)
    }

    pub(crate) fn ingest(
        &mut self,
        value: &Value,
        on: &mut dyn FnMut(Delta),
    ) -> Result<(), AgentError> {
        if let Some(error) = value.get("error") {
            return Err(AgentError::Provider(error_text(error)));
        }
        if let Some(block) = value
            .pointer("/promptFeedback/blockReason")
            .and_then(Value::as_str)
        {
            return Err(AgentError::Provider(format!(
                "Gemini blocked the prompt: {block}"
            )));
        }
        if let Some(chunks) = value.as_array() {
            for chunk in chunks {
                self.ingest(chunk, on)?;
            }
            return Ok(());
        }

        if let Some(candidates) = value.get("candidates").and_then(Value::as_array) {
            for candidate in candidates {
                if let Some(parts) = candidate
                    .pointer("/content/parts")
                    .and_then(Value::as_array)
                {
                    for part in parts {
                        if let Some(text) = part.get("text").and_then(Value::as_str) {
                            if text.is_empty() {
                                continue;
                            }
                            if part.get("thought").and_then(Value::as_bool) == Some(true) {
                                on(Delta::Thinking(text.to_string()));
                            } else {
                                self.text.push_str(text);
                                on(Delta::Text(text.to_string()));
                            }
                        }
                        if let Some(function) = part.get("functionCall") {
                            let name = function
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string();
                            let arguments = function
                                .get("args")
                                .filter(|args| args.is_object())
                                .cloned()
                                .unwrap_or_else(|| json!({}));
                            let id = format!("call_{}", self.next_call);
                            self.next_call += 1;
                            let call = ToolCall {
                                id,
                                name,
                                arguments,
                            };
                            on(Delta::ToolCall(call.clone()));
                            self.calls.push(call);
                        }
                    }
                }
                if let Some(reason) = candidate.get("finishReason").and_then(Value::as_str) {
                    self.finish = reason.to_ascii_lowercase();
                }
            }
        }

        if let Some(usage) = value.get("usageMetadata") {
            self.usage = parse_usage(usage);
            if !self.usage_reported
                && (self.usage.prompt_tokens > 0 || self.usage.completion_tokens > 0)
            {
                self.usage_reported = true;
                on(Delta::Usage(self.usage));
            }
        }
        Ok(())
    }

    pub(crate) fn finish(mut self, on: &mut dyn FnMut(Delta)) -> ChatResponse {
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

fn parse_usage(value: &Value) -> Usage {
    Usage {
        prompt_tokens: value
            .get("promptTokenCount")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        completion_tokens: value
            .get("candidatesTokenCount")
            .and_then(Value::as_u64)
            .unwrap_or(0),
    }
}

fn error_text(error: &Value) -> String {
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
            id: "google",
            label: "Google",
            kind: ProviderKind::Gemini,
            base_url: "https://generativelanguage.googleapis.com/v1beta",
            default_model: "gemini-2.0-flash",
            env_var: "GEMINI_API_KEY",
            needs_key: true,
            notes: "",
        })
    }

    #[test]
    fn stream_parses_text_thinking_function_call_and_usage() {
        let mut stream = GeminiStream::default();
        let mut events = Vec::new();
        let chunks = [
            r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"thinking","thought":true},{"text":"Hello"}]}}]}"#,
            r#"{"candidates":[{"content":{"parts":[{"functionCall":{"name":"lookup","args":{"q":"cats"}}}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":9,"candidatesTokenCount":4}}"#,
        ];
        for chunk in chunks {
            stream.ingest_data(chunk, &mut |d| events.push(d)).unwrap();
        }
        let response = stream.finish(&mut |d| events.push(d));
        assert_eq!(response.text, "Hello");
        assert_eq!(response.tool_calls.len(), 1);
        assert_eq!(response.tool_calls[0].id, "call_0");
        assert_eq!(response.tool_calls[0].name, "lookup");
        assert_eq!(response.tool_calls[0].arguments, json!({ "q": "cats" }));
        assert_eq!(
            response.usage,
            Usage {
                prompt_tokens: 9,
                completion_tokens: 4
            }
        );
        assert_eq!(response.finish, "stop");
        assert!(
            events
                .iter()
                .any(|d| matches!(d, Delta::Thinking(t) if t == "thinking"))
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
    fn request_maps_roles_and_function_declarations() {
        let cfg = config();
        let req = ChatRequest {
            system: "system".into(),
            messages: vec![
                ChatMessage::user("hello"),
                ChatMessage::assistant(
                    "calling",
                    vec![ToolCall {
                        id: "call_0".into(),
                        name: "lookup".into(),
                        arguments: json!({ "q": "cats" }),
                    }],
                ),
                ChatMessage {
                    role: "tool".into(),
                    content: "{\"items\":2}".into(),
                    tool_calls: vec![],
                    tool_call_id: Some("call_0".into()),
                    name: Some("lookup".into()),
                },
            ],
            tools: vec![crate::ToolDef {
                name: "lookup".into(),
                description: "d".into(),
                parameters: json!({
                    "type": "object",
                    "properties": { "q": { "type": "string" } },
                    "additionalProperties": true
                }),
            }],
            temperature: 0.0,
            max_tokens: 10,
        };
        let body = build_request(&cfg, &req);
        assert_eq!(body["systemInstruction"]["parts"][0]["text"], "system");
        assert_eq!(body["contents"][0]["role"], "user");
        assert_eq!(body["contents"][1]["role"], "model");
        assert_eq!(
            body["contents"][1]["parts"][1]["functionCall"]["name"],
            "lookup"
        );
        assert_eq!(body["contents"][2]["role"], "user");
        assert_eq!(
            body["contents"][2]["parts"][0]["functionResponse"]["name"],
            "lookup"
        );
        assert_eq!(
            body["contents"][2]["parts"][0]["functionResponse"]["response"]["items"],
            2
        );
        assert_eq!(
            body["tools"][0]["functionDeclarations"][0]["name"],
            "lookup"
        );
        assert!(
            body["tools"][0]["functionDeclarations"][0]["parameters"]
                .get("additionalProperties")
                .is_none()
        );
        assert_eq!(body["generationConfig"]["maxOutputTokens"], 10);
    }

    #[test]
    fn endpoint_handles_models_prefix_and_v1beta_base() {
        let mut cfg = config();
        cfg.model = "models/gemini-2.0-flash".into();
        assert_eq!(
            endpoint(&cfg),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.0-flash:streamGenerateContent?alt=sse"
        );
    }
}
