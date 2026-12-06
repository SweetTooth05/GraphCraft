//! The tool-calling loop.

use crate::error::truncate;
use crate::provider::{Provider, effective_key, provider_for};
use crate::{AgentError, ChatMessage, ChatRequest, ProviderConfig, ToolCall, ToolDef, Usage};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Events emitted by [`run`]. The studio serializes these with a `type` tag.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentEvent {
    /// A chunk of assistant text.
    Token {
        /// The text chunk.
        text: String,
    },
    /// A chunk of model reasoning.
    Thinking {
        /// The reasoning chunk.
        text: String,
    },
    /// A tool call is about to execute.
    ToolStart {
        /// Tool name.
        name: String,
        /// Parsed arguments.
        args: Value,
    },
    /// A tool call finished.
    ToolEnd {
        /// Tool name.
        name: String,
        /// Whether the executor returned success.
        ok: bool,
        /// Short, UTF-8 safe preview of the JSON result.
        preview: String,
    },
    /// The loop finished.
    Done {
        /// Final assistant text.
        text: String,
        /// Accumulated usage across every model round.
        usage: Usage,
    },
    /// The loop stopped with an error.
    Error {
        /// Error message (keys are never included).
        message: String,
    },
}

/// The result of one [`run`] call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentTurn {
    /// Final assistant text, synthesised if the provider returned none.
    pub text: String,
    /// Full transcript: system, history, prompt, assistant and tool messages.
    pub messages: Vec<ChatMessage>,
    /// Usage summed across all model rounds.
    pub usage: Usage,
    /// Number of tool calls actually executed.
    pub tool_calls: usize,
}

/// Executes a named tool with parsed JSON arguments.
pub trait ToolExecutor {
    /// Run a tool. Errors are reported as JSON tool results, not fatal errors.
    fn execute(
        &mut self,
        name: &str,
        args: &serde_json::Value,
    ) -> Result<serde_json::Value, String>;
}

/// Run a tool-calling loop until the model stops asking for tools or the step
/// budget is exhausted.
///
/// Each round sends the system prompt, the accumulated conversation and the
/// tool definitions to the provider. Assistant text is streamed through
/// [`AgentEvent::Token`], tool calls emit start/end events and feed their JSON
/// results back in the provider's native shape. `max_steps` is clamped to
/// `1..=32`; hitting the limit ends with a clear final text instead of an
/// error.
#[allow(clippy::too_many_arguments)]
pub fn run(
    cfg: &ProviderConfig,
    key: Option<&str>,
    system: &str,
    history: &[ChatMessage],
    prompt: &str,
    tools: &[ToolDef],
    exec: &mut dyn ToolExecutor,
    max_steps: usize,
    temperature: f32,
    on: &mut dyn FnMut(AgentEvent),
) -> Result<AgentTurn, AgentError> {
    let key = effective_key(cfg, key);
    let mut provider = provider_for(cfg.kind);
    run_with(
        provider.as_mut(),
        cfg,
        key.as_deref(),
        system,
        history,
        prompt,
        tools,
        exec,
        max_steps,
        temperature,
        on,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_with(
    provider: &mut dyn Provider,
    cfg: &ProviderConfig,
    key: Option<&str>,
    system: &str,
    history: &[ChatMessage],
    prompt: &str,
    tools: &[ToolDef],
    exec: &mut dyn ToolExecutor,
    max_steps: usize,
    temperature: f32,
    on: &mut dyn FnMut(AgentEvent),
) -> Result<AgentTurn, AgentError> {
    let steps = max_steps.clamp(1, 32);

    let mut convo: Vec<ChatMessage> = history.to_vec();
    if !prompt.is_empty() {
        convo.push(ChatMessage::user(prompt));
    }
    let mut transcript: Vec<ChatMessage> = Vec::with_capacity(convo.len() + 8);
    if !system.is_empty() {
        transcript.push(ChatMessage::system(system));
    }
    transcript.extend(convo.iter().cloned());

    let mut usage = Usage::default();
    let mut executed = 0usize;
    let mut previews: Vec<(String, String)> = Vec::new();
    let mut final_text = String::new();

    for step in 0..steps {
        let request = ChatRequest {
            system: system.to_string(),
            messages: convo.clone(),
            tools: tools.to_vec(),
            temperature,
            max_tokens: 1024,
        };
        let response = {
            let emit = &mut *on;
            let result = provider.chat(cfg, key, request, &mut |delta| match delta {
                crate::Delta::Text(text) => emit(AgentEvent::Token { text }),
                crate::Delta::Thinking(text) => emit(AgentEvent::Thinking { text }),
                // Tool calls and usage are taken from the assembled response so
                // they are emitted exactly once.
                crate::Delta::ToolCall(_) | crate::Delta::Usage(_) => {}
            });
            match result {
                Ok(response) => response,
                Err(error) => {
                    let error = error.scrub(key);
                    on(AgentEvent::Error {
                        message: error.to_string(),
                    });
                    return Err(error);
                }
            }
        };

        usage = usage.added(response.usage);

        let assistant = ChatMessage::assistant(response.text.clone(), response.tool_calls.clone());
        convo.push(assistant.clone());
        transcript.push(assistant);

        if response.tool_calls.is_empty() {
            final_text = if response.text.trim().is_empty() {
                summarise(&previews)
            } else {
                response.text
            };
            break;
        }

        if step + 1 >= steps {
            final_text = step_limit_text(steps, &response.tool_calls);
            break;
        }

        for call in &response.tool_calls {
            executed += 1;
            on(AgentEvent::ToolStart {
                name: call.name.clone(),
                args: call.arguments.clone(),
            });

            let (content, ok) = match exec.execute(&call.name, &call.arguments) {
                Ok(value) => (value.to_string(), true),
                Err(message) => (json!({ "ok": false, "error": message }).to_string(), false),
            };
            let preview = truncate(&content, 240);
            on(AgentEvent::ToolEnd {
                name: call.name.clone(),
                ok,
                preview: preview.clone(),
            });
            previews.push((call.name.clone(), preview));

            let tool = ChatMessage {
                role: "tool".into(),
                content,
                tool_calls: Vec::new(),
                tool_call_id: Some(call.id.clone()),
                name: Some(call.name.clone()),
            };
            convo.push(tool.clone());
            transcript.push(tool);
        }
    }

    if final_text.trim().is_empty() {
        final_text = summarise(&previews);
    }

    on(AgentEvent::Done {
        text: final_text.clone(),
        usage,
    });
    Ok(AgentTurn {
        text: final_text,
        messages: transcript,
        usage,
        tool_calls: executed,
    })
}

fn summarise(previews: &[(String, String)]) -> String {
    if previews.is_empty() {
        return "The model returned no text and no tools were called.".to_string();
    }
    let mut text = String::from("The model returned no final text. Tool results:");
    for (name, preview) in previews.iter().rev().take(8).rev() {
        text.push_str("\n- ");
        text.push_str(name);
        text.push_str(": ");
        text.push_str(preview);
    }
    text
}

fn step_limit_text(steps: usize, calls: &[ToolCall]) -> String {
    let names: Vec<&str> = calls.iter().map(|call| call.name.as_str()).collect();
    format!(
        "Stopped after {steps} step(s) without a final answer: the model kept requesting tools ({}). Increase max_steps to continue.",
        names.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::Provider;
    use crate::{ChatResponse, Delta, Preset, ProviderKind};
    use serde_json::Value;

    struct Scripted {
        responses: Vec<ChatResponse>,
        seen: usize,
    }

    impl Provider for Scripted {
        fn chat(
            &mut self,
            _cfg: &ProviderConfig,
            _key: Option<&str>,
            _req: ChatRequest,
            on: &mut dyn FnMut(Delta),
        ) -> Result<ChatResponse, AgentError> {
            let response = self.responses.get(self.seen).cloned().unwrap_or_default();
            self.seen += 1;
            if !response.text.is_empty() {
                on(Delta::Text(response.text.clone()));
            }
            for call in &response.tool_calls {
                on(Delta::ToolCall(call.clone()));
            }
            Ok(response)
        }
    }

    struct Recorder {
        calls: Vec<(String, Value)>,
        fail: bool,
    }

    impl ToolExecutor for Recorder {
        fn execute(&mut self, name: &str, args: &Value) -> Result<Value, String> {
            self.calls.push((name.to_string(), args.clone()));
            if self.fail {
                Err("tool exploded".into())
            } else {
                Ok(json!({ "sum": 3 }))
            }
        }
    }

    fn cfg() -> ProviderConfig {
        ProviderConfig::from_preset(&Preset {
            id: "fake",
            label: "Fake",
            kind: ProviderKind::OpenAi,
            base_url: "http://localhost:1/v1",
            default_model: "fake-model",
            env_var: "GRAPHCRAFT_AGENT_TEST_RUN_KEY",
            needs_key: false,
            notes: "",
        })
    }

    fn call_response() -> ChatResponse {
        ChatResponse {
            text: String::new(),
            tool_calls: vec![ToolCall {
                id: "call_1".into(),
                name: "add".into(),
                arguments: json!({ "a": 1, "b": 2 }),
            }],
            usage: Usage {
                prompt_tokens: 10,
                completion_tokens: 5,
            },
            finish: "tool_calls".into(),
        }
    }

    fn text_response(text: &str) -> ChatResponse {
        ChatResponse {
            text: text.into(),
            tool_calls: Vec::new(),
            usage: Usage {
                prompt_tokens: 20,
                completion_tokens: 6,
            },
            finish: "stop".into(),
        }
    }

    fn run_scripted(
        provider: &mut dyn Provider,
        exec: &mut dyn ToolExecutor,
        steps: usize,
        events: &mut Vec<AgentEvent>,
    ) -> Result<AgentTurn, AgentError> {
        let system = "be helpful";
        run_with(
            provider,
            &cfg(),
            None,
            system,
            &[ChatMessage::user("earlier")],
            "what is 1+2?",
            &[ToolDef {
                name: "add".into(),
                description: "adds".into(),
                parameters: json!({ "type": "object" }),
            }],
            exec,
            steps,
            0.0,
            &mut |event| events.push(event),
        )
    }

    #[test]
    fn fake_provider_executes_a_tool_and_returns_final_text() {
        let mut provider = Scripted {
            responses: vec![call_response(), text_response("The sum is 3.")],
            seen: 0,
        };
        let mut exec = Recorder {
            calls: Vec::new(),
            fail: false,
        };
        let mut events = Vec::new();
        let turn = run_scripted(&mut provider, &mut exec, 5, &mut events).unwrap();

        assert_eq!(provider.seen, 2);
        assert_eq!(turn.text, "The sum is 3.");
        assert_eq!(turn.tool_calls, 1);
        assert_eq!(
            turn.usage,
            Usage {
                prompt_tokens: 30,
                completion_tokens: 11
            }
        );
        assert_eq!(exec.calls.len(), 1);
        assert_eq!(exec.calls[0].0, "add");
        assert_eq!(exec.calls[0].1, json!({ "a": 1, "b": 2 }));

        assert!(events.iter().any(|e| matches!(
            e,
            AgentEvent::ToolStart { name, .. } if name == "add"
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            AgentEvent::ToolEnd { name, ok: true, .. } if name == "add"
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            AgentEvent::Done { text, .. } if text == "The sum is 3."
        )));

        let tool_message = turn.messages.iter().find(|m| m.role == "tool").unwrap();
        assert_eq!(tool_message.tool_call_id.as_deref(), Some("call_1"));
        assert_eq!(tool_message.name.as_deref(), Some("add"));
        assert!(tool_message.content.contains("\"sum\":3"));
        assert_eq!(turn.messages[0].role, "system");
        assert_eq!(turn.messages[1].content, "earlier");
        assert_eq!(turn.messages[2].content, "what is 1+2?");
    }

    #[test]
    fn max_steps_guard_returns_a_clear_final_text() {
        let mut provider = Scripted {
            responses: vec![call_response(), call_response(), call_response()],
            seen: 0,
        };
        let mut exec = Recorder {
            calls: Vec::new(),
            fail: false,
        };
        let mut events = Vec::new();
        let turn = run_scripted(&mut provider, &mut exec, 2, &mut events).unwrap();

        assert_eq!(provider.seen, 2, "the loop must stop at max_steps");
        assert_eq!(
            turn.tool_calls, 1,
            "tools are not run on the final allowed step"
        );
        assert!(turn.text.contains("Stopped after 2"), "{}", turn.text);
        assert!(turn.text.contains("add"), "{}", turn.text);
        assert!(events.iter().any(|e| matches!(e, AgentEvent::Done { .. })));
    }

    #[test]
    fn tool_error_becomes_a_json_result_and_is_not_fatal() {
        let mut provider = Scripted {
            responses: vec![call_response(), text_response("Recovered.")],
            seen: 0,
        };
        let mut exec = Recorder {
            calls: Vec::new(),
            fail: true,
        };
        let mut events = Vec::new();
        let turn = run_scripted(&mut provider, &mut exec, 4, &mut events).unwrap();

        assert_eq!(turn.text, "Recovered.");
        let tool_message = turn.messages.iter().find(|m| m.role == "tool").unwrap();
        assert!(
            tool_message.content.contains("\"ok\":false"),
            "{}",
            tool_message.content
        );
        assert!(tool_message.content.contains("tool exploded"));
        assert!(
            events
                .iter()
                .any(|e| matches!(e, AgentEvent::ToolEnd { ok: false, .. }))
        );
    }

    #[test]
    fn empty_final_text_is_synthesised_from_tool_results() {
        let mut provider = Scripted {
            responses: vec![call_response(), ChatResponse::default()],
            seen: 0,
        };
        let mut exec = Recorder {
            calls: Vec::new(),
            fail: false,
        };
        let mut events = Vec::new();
        let turn = run_scripted(&mut provider, &mut exec, 4, &mut events).unwrap();
        assert!(turn.text.contains("Tool results"), "{}", turn.text);
        assert!(turn.text.contains("add"), "{}", turn.text);
    }

    #[test]
    fn max_steps_zero_is_clamped_to_one() {
        let mut provider = Scripted {
            responses: vec![call_response()],
            seen: 0,
        };
        let mut exec = Recorder {
            calls: Vec::new(),
            fail: false,
        };
        let mut events = Vec::new();
        let turn = run_scripted(&mut provider, &mut exec, 0, &mut events).unwrap();
        assert_eq!(provider.seen, 1);
        assert_eq!(turn.tool_calls, 0);
        assert!(turn.text.contains("Stopped after 1"), "{}", turn.text);
    }
}
