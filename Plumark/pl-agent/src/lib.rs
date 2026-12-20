//! pl-agent — Local Agent runtime based on the OpenAI-compatible protocol
//!
//! Uses vault files as a knowledge base, supporting Q&A mode (read-only) and Agent mode
//! (which can modify files through Function Calling).

pub mod client;
pub mod knowledge;
pub mod prompt;
pub mod runtime;
pub mod tools;
pub mod types;

pub use client::{ChatRequest, ChatResponse, LlmTransport, OutMessage, UreqTransport};
pub use knowledge::{collect, retrieve, Chunk};
pub use prompt::system_prompt;
pub use runtime::{run, run_stream, run_with, run_with_stream};
pub use tools::{execute_tool, safe_path, tool_schemas};
pub use types::{
    AgentError, AgentEvent, AgentMode, AgentRequest, AgentResponse, LlmConfig, ToolCall, ToolResult,
};
