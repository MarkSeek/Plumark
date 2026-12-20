//! Agent loop: injects knowledge-base context, calls the model, executes tools, reports
//! results back, and produces the final answer.

use crate::client::{ChatRequest, ChatResponse, LlmTransport, OutMessage, UreqTransport};
use crate::types::{AgentError, AgentEvent, AgentRequest, AgentResponse};
use crate::{knowledge, prompt, tools};
use pl_core::mock::ChatRole;

/// Maximum number of tool-call turns allowed in one task.
const MAX_TURNS: usize = 6;
/// Number of history messages included in the request.
const MAX_HISTORY: usize = 8;
/// Character budget for the injected context.
const CONTEXT_BUDGET: usize = 6000;
/// Maximum number of characters in a single tool result sent back to the model.
const TOOL_RESULT_LIMIT: usize = 8000;

fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let mut result: String = text.chars().take(limit).collect();
    result.push_str("\n… (result truncated because it is too long)");
    result
}

fn is_write_tool(name: &str) -> bool {
    matches!(name, "write_note" | "create_note" | "append_note")
}

/// Executes one task using a real HTTP transport.
pub fn run(request: AgentRequest) -> Result<AgentResponse, AgentError> {
    let transport = UreqTransport::new(request.config.clone());
    run_with(&transport, request)
}

/// Executes one task using a real transport and reports incremental events back to the interface.
pub fn run_stream(request: AgentRequest, emit: &dyn Fn(AgentEvent)) {
    let transport = UreqTransport::new(request.config.clone());
    match run_with_stream(&transport, request, emit) {
        Ok(response) => emit(AgentEvent::Done(response)),
        Err(error) => emit(AgentEvent::Failed(error)),
    }
}

/// Executes one task using an injected transport layer, to allow scripted responses in tests.
pub fn run_with(
    transport: &dyn LlmTransport,
    request: AgentRequest,
) -> Result<AgentResponse, AgentError> {
    run_with_stream(transport, request, &|_| {})
}

/// Same as `run_with`, but continuously reports streamed text and tool summaries to the caller.
pub fn run_with_stream(
    transport: &dyn LlmTransport,
    request: AgentRequest,
    emit: &dyn Fn(AgentEvent),
) -> Result<AgentResponse, AgentError> {
    let chunks = knowledge::collect(&request.vault_root);
    let context = knowledge::retrieve(&chunks, &request.question, CONTEXT_BUDGET);
    let mut messages = vec![OutMessage::System(prompt::system_prompt(
        request.mode,
        &context,
    ))];

    let start = request.history.len().saturating_sub(MAX_HISTORY);
    for message in &request.history[start..] {
        if message.text.trim().is_empty() {
            continue;
        }
        let out = match message.role {
            ChatRole::User => OutMessage::User(message.text.clone()),
            ChatRole::Assistant => OutMessage::Assistant(message.text.clone()),
        };
        messages.push(out);
    }
    messages.push(OutMessage::User(request.question.clone()));

    let schemas = tools::tool_schemas(request.mode);
    let mut tool_log = Vec::new();
    let mut wrote_files = false;
    let mut written_paths: Vec<String> = Vec::new();
    let mut streamed_text = String::new();

    for _ in 0..MAX_TURNS {
        let response: ChatResponse = transport.chat_stream(
            &ChatRequest {
                model: request.config.model.clone(),
                messages: messages.clone(),
                tools: schemas.clone(),
            },
            &mut |delta: &str| {
                streamed_text.push_str(delta);
                emit(AgentEvent::Delta(delta.to_owned()));
            },
        )?;
        if response.tool_calls.is_empty() {
            return Ok(AgentResponse {
                text: if streamed_text.is_empty() {
                    response.content.unwrap_or_default()
                } else {
                    streamed_text
                },
                tool_log,
                wrote_files,
                written_paths,
            });
        }
        messages.push(OutMessage::AssistantCalls {
            content: response.content.unwrap_or_default(),
            calls: response.tool_calls.clone(),
        });
        for call in response.tool_calls {
            match tools::execute_tool(
                &call.name,
                &call.arguments,
                &request.vault_root,
                request.mode,
            ) {
                Ok(result) => {
                    let summary: String = result
                        .content
                        .lines()
                        .next()
                        .unwrap_or("")
                        .chars()
                        .take(80)
                        .collect();
                    let line = format!("{} → {}", call.name, summary);
                    tool_log.push(line.clone());
                    emit(AgentEvent::Tool(line));
                    if is_write_tool(&call.name) {
                        wrote_files = true;
                        if let Ok(arguments) =
                            serde_json::from_str::<serde_json::Value>(&call.arguments)
                        {
                            if let Some(path) =
                                arguments.get("path").and_then(serde_json::Value::as_str)
                            {
                                written_paths.push(path.replace('\\', "/"));
                            }
                        }
                    }
                    messages.push(OutMessage::Tool {
                        call_id: call.id,
                        name: call.name,
                        content: truncate(&result.content, TOOL_RESULT_LIMIT),
                    });
                }
                Err(error) => {
                    let detail = error.message();
                    let line = format!("{} failed → {}", call.name, detail);
                    tool_log.push(line.clone());
                    emit(AgentEvent::Tool(line));
                    messages.push(OutMessage::Tool {
                        call_id: call.id,
                        name: call.name,
                        content: format!("Tool execution failed: {detail}"),
                    });
                }
            }
        }
    }
    Err(AgentError::Limit(
        "Tool call turn limit exceeded".to_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{AgentMode, LlmConfig, ToolCall};
    use std::path::PathBuf;
    use std::sync::Mutex;

    struct ScriptedTransport {
        replies: Mutex<Vec<ChatResponse>>,
        requests: Mutex<Vec<ChatRequest>>,
    }

    impl LlmTransport for ScriptedTransport {
        fn chat(&self, request: &ChatRequest) -> Result<ChatResponse, AgentError> {
            self.requests.lock().unwrap().push(request.clone());
            let mut replies = self.replies.lock().unwrap();
            if replies.is_empty() {
                return Err(AgentError::Protocol("Script exhausted".to_owned()));
            }
            Ok(replies.remove(0))
        }
    }

    fn request() -> AgentRequest {
        AgentRequest {
            mode: AgentMode::Agent,
            question: "Create a new to-do note".to_owned(),
            history: vec![pl_core::mock::ChatMessage {
                role: ChatRole::User,
                text: "Hello".to_owned(),
                state: pl_core::mock::ChatMessageState::Done,
                tool_log: Vec::new(),
            }],
            vault_root: PathBuf::new(),
            config: LlmConfig::default(),
        }
    }

    #[test]
    fn runs_full_tool_loop() {
        let root = std::env::temp_dir().join(format!("pl-agent-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let call = ToolCall {
            id: "call_1".to_owned(),
            name: "create_note".to_owned(),
            arguments: r##"{"path":"todo.md","content":"# To-do"}"##.to_owned(),
        };
        let transport = ScriptedTransport {
            replies: Mutex::new(vec![
                ChatResponse {
                    content: None,
                    tool_calls: vec![call],
                },
                ChatResponse {
                    content: Some("Note created".to_owned()),
                    tool_calls: Vec::new(),
                },
            ]),
            requests: Mutex::new(Vec::new()),
        };
        let mut req = request();
        req.vault_root = root.clone();
        let events = std::cell::RefCell::new(Vec::new());
        let response =
            run_with_stream(&transport, req, &|event| events.borrow_mut().push(event)).unwrap();
        let events = events.into_inner();
        assert_eq!(response.text, "Note created");
        assert!(response.wrote_files);
        assert_eq!(response.tool_log.len(), 1);
        assert!(events
            .iter()
            .any(|event| matches!(event, AgentEvent::Tool(_))));
        assert!(events.iter().any(|event| matches!(
            event,
            AgentEvent::Delta(text) if text == "Note created"
        )));
        let requests = transport.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(matches!(
            requests[1].messages.last(),
            Some(OutMessage::Tool { .. })
        ));
        drop(requests);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tool_turn_limit_is_enforced() {
        let call = ToolCall {
            id: "c".to_owned(),
            name: "list_notes".to_owned(),
            arguments: "{}".to_owned(),
        };
        let replies = (0..MAX_TURNS)
            .map(|_| ChatResponse {
                content: None,
                tool_calls: vec![call.clone()],
            })
            .collect();
        let transport = ScriptedTransport {
            replies: Mutex::new(replies),
            requests: Mutex::new(Vec::new()),
        };
        let root = std::env::temp_dir().join(format!("pl-agent-limit-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let mut req = request();
        req.vault_root = root.clone();
        assert!(matches!(
            run_with(&transport, req),
            Err(AgentError::Limit(_))
        ));
        let _ = std::fs::remove_dir_all(&root);
    }
}
