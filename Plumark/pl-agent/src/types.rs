//! Data types shared by the Agent runtime.

use pl_core::mock::ChatMessage;
use std::path::PathBuf;

/// Working mode of the Chat panel, deciding whether the model is allowed to modify files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentMode {
    /// Q&A: provides only read-only tools and never writes to disk.
    Qa,
    /// Agent: in addition to read-only tools, also provides file-writing tools.
    Agent,
}

impl AgentMode {
    /// Text shown in the interface.
    pub fn label(self) -> &'static str {
        match self {
            Self::Qa => "Q&A",
            Self::Agent => "Agent",
        }
    }
}

/// Configuration needed to connect to the LLM, written by the settings panel to `config/llm.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmConfig {
    /// Root URL of an OpenAI-compatible service, for example `https://api.deepseek.com/v1`.
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub timeout_secs: u64,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            base_url: String::new(),
            api_key: String::new(),
            model: "gpt-4o-mini".to_owned(),
            timeout_secs: 60,
        }
    }
}

/// A single tool call returned by the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// The serialized string of a JSON object.
    pub arguments: String,
}

/// The execution result of a single tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolResult {
    pub call_id: String,
    pub content: String,
}

/// A snapshot of all inputs needed for a background thread to run one agent task.
#[derive(Debug, Clone)]
pub struct AgentRequest {
    pub mode: AgentMode,
    pub question: String,
    /// Messages completed previously, excluding this turn's pending assistant message.
    pub history: Vec<ChatMessage>,
    pub vault_root: PathBuf,
    pub config: LlmConfig,
}

/// The final product of the agent loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentResponse {
    pub text: String,
    /// Concise tool execution summaries, for display in the interface.
    pub tool_log: Vec<String>,
    /// Whether a write tool was executed; the app uses this to refresh the file tree.
    pub wrote_files: bool,
    /// Relative paths written successfully, for the app to refresh the currently open document.
    pub written_paths: Vec<String>,
}

/// Events streamed continuously from the background task back to the interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentEvent {
    /// A chunk of text streamed from the model.
    Delta(String),
    /// A tool execution summary.
    Tool(String),
    /// The task finished successfully, carrying the final answer.
    Done(AgentResponse),
    /// The task failed.
    Failed(AgentError),
}

/// A failure reason that can be shown to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentError {
    Config(String),
    Http(String),
    Api { status: u16, body: String },
    Protocol(String),
    Tool(String),
    Limit(String),
    Io(String),
}

impl AgentError {
    /// A single-line, user-facing explanation.
    pub fn message(&self) -> String {
        match self {
            Self::Config(text) => format!("Configuration error: {text}"),
            Self::Http(text) => format!("Network request failed: {text}"),
            Self::Api { status, body } => format!("Model API returned {status}: {body}"),
            Self::Protocol(text) => format!("Could not parse model response: {text}"),
            Self::Tool(text) => format!("Tool execution failed: {text}"),
            Self::Limit(text) => format!("Aborted: {text}"),
            Self::Io(text) => format!("File operation failed: {text}"),
        }
    }
}

impl std::fmt::Display for AgentError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message())
    }
}

impl std::error::Error for AgentError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_labels_and_default_config() {
        assert_eq!(AgentMode::Qa.label(), "Q&A");
        assert_eq!(AgentMode::Agent.label(), "Agent");
        let config = LlmConfig::default();
        assert!(config.base_url.is_empty());
        assert!(config.api_key.is_empty());
        assert_eq!(config.model, "gpt-4o-mini");
    }

    #[test]
    fn error_message_is_user_facing() {
        assert!(AgentError::Config("Missing API Key".to_owned())
            .message()
            .contains("Missing API Key"));
    }
}
