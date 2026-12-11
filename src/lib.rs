//! Context Tools — prompt/context runtime debugger.
//!
//! Public API surface. The runtime is intentionally split into small modules
//! so the MVP can ship a vertical slice (yaml → assembler → trace) before
//! the LLM/tool execution layer.

pub mod types;
pub mod parser;
pub mod trace;
pub mod assembler;
pub mod llm;
pub mod executor;
pub mod tool_loop;
pub mod tokenize;
pub mod store;
pub mod multi_turn;
pub mod compare;
pub mod usage;

pub use types::{Design, Position, Slot, SlotKind, Strategy, ToolSpec};
pub use trace::{
    AssembledSlot, CompareEvent, CompareSide, SlotSource, Step, StepDetails, StepKind, Trace,
    TraceEvent, Turn,
};
pub use compare::{run_compare, CompareArm, CompareArmSpec, DiffSummary};
pub use assembler::{assemble, CharEstimator, TokenEstimator};
pub use parser::load_design;

pub use llm::{
    messages_from_assembled, tools_from_slot, assistant_with_tool_calls, tool_result_message,
    ChatRequest, ChatResponse, Choice, LlmAdapter, Message, OpenAiAdapter, ResponseMessage, Role,
    Tool, ToolCall, ToolCallFunction, ToolFunction, Usage,
};

pub use executor::{
    AuthHeader, AuthResolver, HttpExecutor, HttpRequest, MockExecutor, ToolExecutor, ToolInvocation,
    ToolResult,
};

pub use tool_loop::{LoopResult, ToolLoop, DEFAULT_MAX_STEPS};
pub use tokenize::{Encoding, TiktokenEstimator};
pub use store::{default_db_path, ConversationSummary, RunRecord, Store, TurnRecord};
pub use multi_turn::MultiTurnSession;

pub use usage::{
    AgentSource, DimensionUsage, ImportStats, MCodeRuntimeDb, SessionRecord, SessionUsage,
    SelfRuns, TokenTotals, UsageDimension, UsageRecord, UsageSource,
};