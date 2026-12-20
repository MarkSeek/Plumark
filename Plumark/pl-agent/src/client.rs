//! OpenAI-compatible Chat Completions client: HTTP transport and response parsing.

use crate::types::{AgentError, LlmConfig, ToolCall};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::time::Duration;

/// A message sent to the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutMessage {
    System(String),
    User(String),
    Assistant(String),
    /// An assistant message carrying tool call requests.
    AssistantCalls {
        content: String,
        calls: Vec<ToolCall>,
    },
    /// A tool execution result reported back.
    Tool {
        call_id: String,
        name: String,
        content: String,
    },
}

/// The complete parameters of a single model request.
#[derive(Debug, Clone)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<OutMessage>,
    pub tools: Vec<Value>,
}

/// A single reply from the model: at least one of text or tool calls is present.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatResponse {
    pub content: Option<String>,
    pub tool_calls: Vec<ToolCall>,
}

/// A replaceable transport layer, allowing scripted responses to be injected in tests.
pub trait LlmTransport: Send {
    fn chat(&self, request: &ChatRequest) -> Result<ChatResponse, AgentError>;

    /// A streaming request; by default it degrades to a one-shot request, reporting the
    /// full text as a single chunk.
    fn chat_stream(
        &self,
        request: &ChatRequest,
        on_delta: &mut dyn FnMut(&str),
    ) -> Result<ChatResponse, AgentError> {
        let response = self.chat(request)?;
        if let Some(content) = &response.content {
            on_delta(content);
        }
        Ok(response)
    }
}

/// A blocking HTTP implementation using `ureq`; must be called from a background thread.
pub struct UreqTransport {
    config: LlmConfig,
}

impl UreqTransport {
    pub fn new(config: LlmConfig) -> Self {
        Self { config }
    }

    fn endpoint(&self) -> Result<String, AgentError> {
        let base = self.config.base_url.trim();
        if base.is_empty() {
            return Err(AgentError::Config(
                "Model API endpoint is not set".to_owned(),
            ));
        }
        if self.config.api_key.trim().is_empty() {
            return Err(AgentError::Config("API Key is not set".to_owned()));
        }
        if self.config.model.trim().is_empty() {
            return Err(AgentError::Config("Model name is not set".to_owned()));
        }
        let base = base.trim_end_matches('/');
        Ok(if base.ends_with("/chat/completions") {
            base.to_owned()
        } else {
            format!("{base}/chat/completions")
        })
    }

    fn prepare(&self, request: &ChatRequest, stream: bool) -> Result<(String, String), AgentError> {
        let endpoint = self.endpoint()?;
        let mut body = json!({
            "model": request.model,
            "messages": request.messages.iter().map(message_json).collect::<Vec<_>>(),
            "temperature": 0.2,
        });
        if stream {
            body["stream"] = json!(true);
        }
        if !request.tools.is_empty() {
            body["tools"] = json!(request.tools);
            body["tool_choice"] = json!("auto");
        }
        Ok((endpoint, body.to_string()))
    }

    fn agent(&self) -> ureq::Agent {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(self.config.timeout_secs.max(1))))
            .build()
            .into()
    }
}

impl LlmTransport for UreqTransport {
    fn chat(&self, request: &ChatRequest) -> Result<ChatResponse, AgentError> {
        let (endpoint, body) = self.prepare(request, false)?;
        let mut response = self
            .agent()
            .post(&endpoint)
            .header("Content-Type", "application/json")
            .header(
                "Authorization",
                format!("Bearer {}", self.config.api_key.trim()),
            )
            .send(body)
            .map_err(|error| AgentError::Http(error.to_string()))?;
        let bytes = response
            .body_mut()
            .read_to_vec()
            .map_err(|error| AgentError::Http(error.to_string()))?;
        parse_response(&bytes)
    }

    fn chat_stream(
        &self,
        request: &ChatRequest,
        on_delta: &mut dyn FnMut(&str),
    ) -> Result<ChatResponse, AgentError> {
        let (endpoint, body) = self.prepare(request, true)?;
        let mut response = self
            .agent()
            .post(&endpoint)
            .header("Content-Type", "application/json")
            .header(
                "Authorization",
                format!("Bearer {}", self.config.api_key.trim()),
            )
            .send(body)
            .map_err(|error| AgentError::Http(error.to_string()))?;
        let mut reader = BufReader::new(response.body_mut().as_reader());
        parse_stream_response(&mut reader, on_delta)
    }
}

/// Converts the internal message type into an OpenAI message object.
fn message_json(message: &OutMessage) -> Value {
    match message {
        OutMessage::System(text) => json!({"role": "system", "content": text}),
        OutMessage::User(text) => json!({"role": "user", "content": text}),
        OutMessage::Assistant(text) => json!({"role": "assistant", "content": text}),
        OutMessage::AssistantCalls { content, calls } => json!({
            "role": "assistant",
            "content": content,
            "tool_calls": calls.iter().map(|call| json!({
                "id": call.id,
                "type": "function",
                "function": {
                    "name": call.name,
                    "arguments": call.arguments,
                },
            })).collect::<Vec<_>>(),
        }),
        OutMessage::Tool {
            call_id,
            name,
            content,
        } => json!({
            "role": "tool",
            "tool_call_id": call_id,
            "name": name,
            "content": content,
        }),
    }
}

/// Parses an OpenAI-compatible SSE stream, calling back with text chunk by chunk and
/// accumulating tool calls.
fn parse_stream_response(
    reader: &mut dyn BufRead,
    on_delta: &mut dyn FnMut(&str),
) -> Result<ChatResponse, AgentError> {
    let mut content = String::new();
    let mut calls: Vec<ToolCall> = Vec::new();
    let mut raw = String::new();
    let mut saw_data = false;
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader
            .read_line(&mut line)
            .map_err(|error| AgentError::Http(error.to_string()))?;
        if read == 0 {
            break;
        }
        raw.push_str(&line);
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with(':') {
            continue;
        }
        let Some(data) = trimmed.strip_prefix("data:") else {
            continue;
        };
        let data = data.trim();
        if data == "[DONE]" {
            break;
        }
        saw_data = true;
        let value: Value =
            serde_json::from_str(data).map_err(|error| AgentError::Protocol(error.to_string()))?;
        if let Some(error) = value.get("error") {
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Unknown error");
            return Err(AgentError::Api {
                status: 400,
                body: message.to_owned(),
            });
        }
        let Some(choice) = value
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|choices| choices.first())
        else {
            continue;
        };
        let delta = choice.get("delta").or_else(|| choice.get("message"));
        if let Some(text) = delta
            .and_then(|value| value.get("content"))
            .and_then(Value::as_str)
        {
            if !text.is_empty() {
                content.push_str(text);
                on_delta(text);
            }
        }
        if let Some(tool_calls) = delta
            .and_then(|value| value.get("tool_calls"))
            .and_then(Value::as_array)
        {
            for call in tool_calls {
                let index = call.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                while calls.len() <= index {
                    calls.push(ToolCall {
                        id: String::new(),
                        name: String::new(),
                        arguments: String::new(),
                    });
                }
                if let Some(id) = call.get("id").and_then(Value::as_str) {
                    if !id.is_empty() {
                        calls[index].id = id.to_owned();
                    }
                }
                let function = call.get("function");
                if let Some(name) = function
                    .and_then(|value| value.get("name"))
                    .and_then(Value::as_str)
                {
                    if !name.is_empty() {
                        calls[index].name = name.to_owned();
                    }
                }
                if let Some(arguments) = function
                    .and_then(|value| value.get("arguments"))
                    .and_then(Value::as_str)
                {
                    calls[index].arguments.push_str(arguments);
                }
            }
        }
    }
    // Some services ignore the stream parameter; in that case parse it as a normal JSON response.
    if !saw_data {
        let response = parse_response(raw.as_bytes())?;
        if let Some(text) = &response.content {
            on_delta(text);
        }
        return Ok(response);
    }
    calls.retain(|call| !call.name.is_empty());
    if content.is_empty() && calls.is_empty() {
        return Err(AgentError::Protocol(
            "Streaming response contained neither text nor tool calls".to_owned(),
        ));
    }
    Ok(ChatResponse {
        content: if content.is_empty() {
            None
        } else {
            Some(content)
        },
        tool_calls: calls,
    })
}

/// Parses the JSON returned by the API, handling both `content` being null and responses
/// that contain only tool calls.
pub fn parse_response(bytes: &[u8]) -> Result<ChatResponse, AgentError> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|error| AgentError::Protocol(error.to_string()))?;
    if let Some(error) = value.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Unknown error");
        return Err(AgentError::Api {
            status: 400,
            body: message.to_owned(),
        });
    }
    let message = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
        .and_then(|choice| choice.get("message"))
        .ok_or_else(|| {
            AgentError::Protocol("Response contains no choices[0].message".to_owned())
        })?;
    let content = message
        .get("content")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .filter(|text| !text.is_empty());
    let mut tool_calls = Vec::new();
    if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
        for call in calls {
            let function = call.get("function");
            let id = call
                .get("id")
                .and_then(Value::as_str)
                .or_else(|| function.and_then(|f| f.get("id")).and_then(Value::as_str))
                .unwrap_or_default()
                .to_owned();
            let name = function
                .and_then(|f| f.get("name"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let arguments = function
                .and_then(|f| f.get("arguments"))
                .and_then(Value::as_str)
                .unwrap_or("{}")
                .to_owned();
            if !name.is_empty() {
                tool_calls.push(ToolCall {
                    id,
                    name,
                    arguments,
                });
            }
        }
    }
    if content.is_none() && tool_calls.is_empty() {
        return Err(AgentError::Protocol(
            "Response contained neither text nor tool calls".to_owned(),
        ));
    }
    Ok(ChatResponse {
        content,
        tool_calls,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_stream_deltas_and_tool_calls() {
        let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\n\n\
data: {\"choices\":[{\"delta\":{\"content\":\", world\"}}]}\n\n\
data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"read_note\",\"arguments\":\"{\\\"path\\\":\\\"\"}}]}}]}\n\n\
data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"a.md\\\"}\"}}]}}]}\n\n\
data: [DONE]\n\n";
        let mut deltas = Vec::new();
        let response = parse_stream_response(&mut std::io::Cursor::new(sse), &mut |text| {
            deltas.push(text.to_owned())
        })
        .unwrap();
        assert_eq!(deltas, vec!["Hello", ", world"]);
        assert_eq!(response.content.as_deref(), Some("Hello, world"));
        assert_eq!(response.tool_calls.len(), 1);
        assert_eq!(response.tool_calls[0].id, "c1");
        assert_eq!(response.tool_calls[0].name, "read_note");
        assert!(response.tool_calls[0].arguments.contains("a.md"));
    }

    #[test]
    fn stream_fallback_parses_plain_json() {
        let body = "{\"choices\":[{\"message\":{\"content\":\"Whole response\"}}]}";
        let mut deltas = Vec::new();
        let response = parse_stream_response(&mut std::io::Cursor::new(body), &mut |text| {
            deltas.push(text.to_owned())
        })
        .unwrap();
        assert_eq!(response.content.as_deref(), Some("Whole response"));
        assert_eq!(deltas, vec!["Whole response"]);
    }

    #[test]
    fn parses_text_response() {
        let bytes = br#"{"choices":[{"message":{"role":"assistant","content":"\u0048\u0065\u006c\u006c\u006f"}}]}"#;
        let response = parse_response(bytes).unwrap();
        assert_eq!(response.content.as_deref(), Some("Hello"));
        assert!(response.tool_calls.is_empty());
    }

    #[test]
    fn parses_tool_call_response() {
        let bytes = br#"{
            "choices":[{"message":{"content":null,"tool_calls":[{
                "id":"call_1","type":"function",
                "function":{"name":"read_note","arguments":"{\"path\":\"a.md\"}"}
            }]}}]
        }"#;
        let response = parse_response(bytes).unwrap();
        assert_eq!(response.content, None);
        assert_eq!(response.tool_calls.len(), 1);
        assert_eq!(response.tool_calls[0].id, "call_1");
        assert_eq!(response.tool_calls[0].name, "read_note");
        assert!(response.tool_calls[0].arguments.contains("a.md"));
    }

    #[test]
    fn maps_api_error_and_invalid_payload() {
        let error = parse_response(br#"{"error":{"message":"bad key"}}"#).unwrap_err();
        assert!(matches!(error, AgentError::Api { status: 400, .. }));
        let error = parse_response(b"not json").unwrap_err();
        assert!(matches!(error, AgentError::Protocol(_)));
    }

    #[test]
    fn endpoint_validates_config_and_normalizes_path() {
        let config = LlmConfig {
            base_url: "https://api.deepseek.com/v1/".to_owned(),
            api_key: "key".to_owned(),
            model: "deepseek-chat".to_owned(),
            timeout_secs: 10,
        };
        let transport = UreqTransport::new(config);
        assert_eq!(
            transport.endpoint().unwrap(),
            "https://api.deepseek.com/v1/chat/completions"
        );
        let config = LlmConfig::default();
        assert!(matches!(
            UreqTransport::new(config).endpoint(),
            Err(AgentError::Config(_))
        ));
    }

    #[test]
    fn message_json_includes_tool_calls_and_results() {
        let call = ToolCall {
            id: "id".to_owned(),
            name: "read_note".to_owned(),
            arguments: "{}".to_owned(),
        };
        let value = message_json(&OutMessage::AssistantCalls {
            content: String::new(),
            calls: vec![call],
        });
        assert_eq!(value["tool_calls"][0]["function"]["name"], "read_note");
        let value = message_json(&OutMessage::Tool {
            call_id: "id".to_owned(),
            name: "read_note".to_owned(),
            content: "Body text".to_owned(),
        });
        assert_eq!(value["role"], "tool");
        assert_eq!(value["content"], "Body text");
    }
}
