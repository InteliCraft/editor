//! The Debug Adapter Protocol messages Intelicraft uses, as serde types.
//!
//! <https://microsoft.github.io/debug-adapter-protocol/specification>
//!
//! Every struct tolerates missing optional members and ignores members it
//! does not know, since adapters differ in what they send. A request is a
//! marker type implementing [`Request`], which names the command and ties
//! its arguments to its response body:
//!
//! ```
//! use dap::types::{Request, StackTrace};
//! assert_eq!(StackTrace::COMMAND, "stackTrace");
//! ```

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

/// A request: its command name, arguments and response body.
pub trait Request {
    const COMMAND: &'static str;
    type Arguments: Serialize + Send + 'static;
    type Response: DeserializeOwned + Send + 'static;
}

/// A response body with nothing in it. Adapters send `null`, `{}` or no
/// body at all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Empty;

impl<'de> Deserialize<'de> for Empty {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        serde::de::IgnoredAny::deserialize(deserializer).map(|_| Empty)
    }
}

macro_rules! requests {
    ($($(#[$meta:meta])* $name:ident = $command:literal ($arguments:ty) -> $response:ty;)*) => {
        $(
            $(#[$meta])*
            #[derive(Clone, Copy, Debug)]
            pub enum $name {}

            impl Request for $name {
                const COMMAND: &'static str = $command;
                type Arguments = $arguments;
                type Response = $response;
            }
        )*
    };
}

requests! {
    /// The first request of a session; the response is the adapter's capabilities.
    Initialize = "initialize" (InitializeArguments) -> Capabilities;
    /// Start the debuggee. The arguments are the adapter's own.
    Launch = "launch" (Value) -> Empty;
    /// Attach to a running debuggee. The arguments are the adapter's own.
    Attach = "attach" (Value) -> Empty;
    /// The breakpoints are sent; the debuggee may run.
    ConfigurationDone = "configurationDone" (Option<Value>) -> Empty;
    Disconnect = "disconnect" (DisconnectArguments) -> Empty;
    Terminate = "terminate" (TerminateArguments) -> Empty;
    /// Replaces the breakpoints of one source.
    SetBreakpoints = "setBreakpoints" (SetBreakpointsArguments) -> SetBreakpointsResponse;
    SetFunctionBreakpoints = "setFunctionBreakpoints" (SetFunctionBreakpointsArguments) -> SetBreakpointsResponse;
    SetExceptionBreakpoints = "setExceptionBreakpoints" (SetExceptionBreakpointsArguments) -> Empty;
    Continue = "continue" (ContinueArguments) -> ContinueResponse;
    Next = "next" (StepArguments) -> Empty;
    StepIn = "stepIn" (StepArguments) -> Empty;
    StepOut = "stepOut" (StepArguments) -> Empty;
    Pause = "pause" (PauseArguments) -> Empty;
    Threads = "threads" (Option<Value>) -> ThreadsResponse;
    StackTrace = "stackTrace" (StackTraceArguments) -> StackTraceResponse;
    Scopes = "scopes" (ScopesArguments) -> ScopesResponse;
    Variables = "variables" (VariablesArguments) -> VariablesResponse;
    Evaluate = "evaluate" (EvaluateArguments) -> EvaluateResponse;
    SetVariable = "setVariable" (SetVariableArguments) -> SetVariableResponse;
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// What the client tells the adapter about itself.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeArguments {
    #[serde(rename = "clientID")]
    pub client_id: String,
    pub client_name: String,
    #[serde(rename = "adapterID")]
    pub adapter_id: String,
    pub locale: String,
    pub lines_start_at1: bool,
    pub columns_start_at1: bool,
    pub path_format: String,
    pub supports_variable_type: bool,
    pub supports_run_in_terminal_request: bool,
    pub supports_start_debugging_request: bool,
}

impl InitializeArguments {
    /// Intelicraft's arguments for the adapter `adapter_id`: one-based lines
    /// and columns, paths, variable types, and both reverse requests.
    pub fn new(adapter_id: impl Into<String>) -> Self {
        Self {
            client_id: "intelicraft".into(),
            client_name: "Intelicraft".into(),
            adapter_id: adapter_id.into(),
            locale: "en".into(),
            lines_start_at1: true,
            columns_start_at1: true,
            path_format: "path".into(),
            supports_variable_type: true,
            supports_run_in_terminal_request: true,
            supports_start_debugging_request: true,
        }
    }
}

/// What the adapter supports. Members this client does not read are kept
/// in `other`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Capabilities {
    pub supports_configuration_done_request: bool,
    pub supports_function_breakpoints: bool,
    pub supports_conditional_breakpoints: bool,
    pub supports_hit_conditional_breakpoints: bool,
    pub supports_log_points: bool,
    pub supports_evaluate_for_hovers: bool,
    pub supports_set_variable: bool,
    pub supports_terminate_request: bool,
    pub supports_restart_request: bool,
    pub supports_step_in_targets_request: bool,
    pub supports_stepping_granularity: bool,
    pub support_terminate_debuggee: bool,
    pub supports_delayed_stack_trace_loading: bool,
    pub exception_breakpoint_filters: Vec<ExceptionBreakpointsFilter>,
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

impl Capabilities {
    /// Overlays the members `update` (a `capabilities` event body) names.
    pub fn merge(&mut self, update: &Value) {
        let Ok(Value::Object(mut current)) = serde_json::to_value(&*self) else {
            return;
        };
        if let Value::Object(update) = update {
            for (key, value) in update {
                current.insert(key.clone(), value.clone());
            }
        }
        if let Ok(merged) = serde_json::from_value(Value::Object(current)) {
            *self = merged;
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ExceptionBreakpointsFilter {
    pub filter: String,
    pub label: String,
    pub default: bool,
}

/// A source file, by path or by adapter reference.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Source {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_reference: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub presentation_hint: Option<String>,
}

impl Source {
    /// The source at `path`, named after its file name.
    pub fn path(path: impl AsRef<std::path::Path>) -> Self {
        let path = path.as_ref();
        Self {
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
            path: Some(path.to_string_lossy().into_owned()),
            ..Self::default()
        }
    }
}

/// A line breakpoint as the client asks for it. Lines are one-based.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SourceBreakpoint {
    pub line: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hit_condition: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_message: Option<String>,
}

impl SourceBreakpoint {
    pub fn line(line: u32) -> Self {
        Self {
            line,
            ..Self::default()
        }
    }
}

/// A breakpoint as the adapter set it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Breakpoint {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    pub verified: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SetBreakpointsArguments {
    pub source: Source,
    pub breakpoints: Vec<SourceBreakpoint>,
    #[serde(skip_serializing_if = "is_false")]
    pub source_modified: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SetBreakpointsResponse {
    pub breakpoints: Vec<Breakpoint>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FunctionBreakpoint {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SetFunctionBreakpointsArguments {
    pub breakpoints: Vec<FunctionBreakpoint>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SetExceptionBreakpointsArguments {
    pub filters: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DisconnectArguments {
    #[serde(skip_serializing_if = "is_false")]
    pub restart: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminate_debuggee: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminateArguments {
    #[serde(skip_serializing_if = "is_false")]
    pub restart: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ContinueArguments {
    pub thread_id: i64,
    #[serde(skip_serializing_if = "is_false")]
    pub single_thread: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ContinueResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub all_threads_continued: Option<bool>,
}

/// The arguments of `next`, `stepIn` and `stepOut`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StepArguments {
    pub thread_id: i64,
    #[serde(skip_serializing_if = "is_false")]
    pub single_thread: bool,
    /// `statement`, `line` or `instruction`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub granularity: Option<String>,
}

impl StepArguments {
    pub fn thread(thread_id: i64) -> Self {
        Self {
            thread_id,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PauseArguments {
    pub thread_id: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Thread {
    pub id: i64,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadsResponse {
    pub threads: Vec<Thread>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StackTraceArguments {
    pub thread_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_frame: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub levels: Option<u32>,
}

/// A frame of a stopped thread. Lines and columns are one-based.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StackFrame {
    pub id: i64,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    pub line: u32,
    pub column: u32,
    /// `normal`, `label` or `subtle`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub presentation_hint: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StackTraceResponse {
    pub stack_frames: Vec<StackFrame>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_frames: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScopesArguments {
    pub frame_id: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Scope {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub presentation_hint: Option<String>,
    pub variables_reference: i64,
    pub expensive: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScopesResponse {
    pub scopes: Vec<Scope>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VariablesArguments {
    pub variables_reference: i64,
    /// `indexed` or `named`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
}

/// A variable or a child of one. A non-zero `variables_reference` means it
/// has children, fetched with [`Variables`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Variable {
    pub name: String,
    pub value: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub type_name: Option<String>,
    pub variables_reference: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub named_variables: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indexed_variables: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evaluate_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_reference: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VariablesResponse {
    pub variables: Vec<Variable>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EvaluateArguments {
    pub expression: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_id: Option<i64>,
    /// `watch`, `repl`, `hover`, `clipboard` or `variables`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EvaluateResponse {
    pub result: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub type_name: Option<String>,
    pub variables_reference: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SetVariableArguments {
    pub variables_reference: i64,
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SetVariableResponse {
    pub value: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub type_name: Option<String>,
    pub variables_reference: i64,
}

// Events.

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StoppedEvent {
    /// `step`, `breakpoint`, `exception`, `pause`, `entry`, and others.
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<i64>,
    pub all_threads_stopped: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hit_breakpoint_ids: Vec<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ContinuedEvent {
    pub thread_id: i64,
    pub all_threads_continued: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ExitedEvent {
    pub exit_code: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminatedEvent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restart: Option<Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OutputEvent {
    /// `console`, `important`, `stdout`, `stderr` or `telemetry`; `console`
    /// when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    pub output: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    pub variables_reference: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BreakpointEvent {
    /// `changed`, `new` or `removed`.
    pub reason: String,
    pub breakpoint: Breakpoint,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ThreadEvent {
    /// `started` or `exited`.
    pub reason: String,
    pub thread_id: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModuleEvent {
    /// `new`, `changed` or `removed`.
    pub reason: String,
    pub module: Value,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProcessEvent {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_process_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_method: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CapabilitiesEvent {
    pub capabilities: Value,
}

/// An event the adapter sent.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Event {
    /// The adapter takes breakpoints now.
    Initialized,
    Stopped(StoppedEvent),
    Continued(ContinuedEvent),
    Exited(ExitedEvent),
    Terminated(TerminatedEvent),
    Output(OutputEvent),
    Breakpoint(BreakpointEvent),
    Thread(ThreadEvent),
    Module(ModuleEvent),
    Process(ProcessEvent),
    Capabilities(CapabilitiesEvent),
    /// An event this client has no type for.
    Other {
        event: String,
        body: Value,
    },
}

impl Event {
    /// The typed event for the wire name `event` and its body. A body that
    /// does not fit its type becomes [`Event::Other`].
    pub fn parse(event: &str, body: Value) -> Self {
        fn typed<T: DeserializeOwned>(
            event: &str,
            body: Value,
            wrap: impl FnOnce(T) -> Event,
        ) -> Event {
            let source = if body.is_null() {
                Value::Object(Map::new())
            } else {
                body.clone()
            };
            match serde_json::from_value(source) {
                Ok(parsed) => wrap(parsed),
                Err(_) => Event::Other {
                    event: event.to_owned(),
                    body,
                },
            }
        }
        match event {
            "initialized" => Self::Initialized,
            "stopped" => typed(event, body, Self::Stopped),
            "continued" => typed(event, body, Self::Continued),
            "exited" => typed(event, body, Self::Exited),
            "terminated" => typed(event, body, Self::Terminated),
            "output" => typed(event, body, Self::Output),
            "breakpoint" => typed(event, body, Self::Breakpoint),
            "thread" => typed(event, body, Self::Thread),
            "module" => typed(event, body, Self::Module),
            "process" => typed(event, body, Self::Process),
            "capabilities" => typed(event, body, Self::Capabilities),
            _ => Self::Other {
                event: event.to_owned(),
                body,
            },
        }
    }

    /// The wire name and body.
    pub fn to_wire(&self) -> (String, Value) {
        fn body<T: Serialize>(value: &T) -> Value {
            serde_json::to_value(value).unwrap_or(Value::Null)
        }
        match self {
            Self::Initialized => ("initialized".into(), Value::Null),
            Self::Stopped(event) => ("stopped".into(), body(event)),
            Self::Continued(event) => ("continued".into(), body(event)),
            Self::Exited(event) => ("exited".into(), body(event)),
            Self::Terminated(event) => ("terminated".into(), body(event)),
            Self::Output(event) => ("output".into(), body(event)),
            Self::Breakpoint(event) => ("breakpoint".into(), body(event)),
            Self::Thread(event) => ("thread".into(), body(event)),
            Self::Module(event) => ("module".into(), body(event)),
            Self::Process(event) => ("process".into(), body(event)),
            Self::Capabilities(event) => ("capabilities".into(), body(event)),
            Self::Other { event, body } => (event.clone(), body.clone()),
        }
    }
}

// Reverse requests: the adapter asks the client.

/// `startDebugging`: start a child session on the same adapter with this
/// configuration. js-debug debugs every target in a child session.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StartDebuggingArguments {
    pub configuration: Map<String, Value>,
    /// `launch` or `attach`.
    pub request: String,
}

/// `runInTerminal`: run the debuggee's command line for the adapter.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunInTerminalArguments {
    /// `integrated` or `external`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub cwd: String,
    pub args: Vec<String>,
    /// Variables to set; `null` removes one.
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub env: Map<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RunInTerminalResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process_id: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shell_process_id: Option<u32>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(wire: Value) -> T {
        let parsed: T = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(&parsed).unwrap(), wire);
        parsed
    }

    #[test]
    fn initialize_arguments_use_the_protocols_spelling() {
        let wire = serde_json::to_value(InitializeArguments::new("lldb")).unwrap();
        assert_eq!(wire["clientID"], "intelicraft");
        assert_eq!(wire["adapterID"], "lldb");
        assert_eq!(wire["linesStartAt1"], true);
        assert_eq!(wire["supportsStartDebuggingRequest"], true);
        assert_eq!(wire["supportsRunInTerminalRequest"], true);
    }

    #[test]
    fn requests_and_responses_round_trip() {
        let arguments: SetBreakpointsArguments = round_trip(json!({
            "source": { "name": "main.rs", "path": "/p/src/main.rs" },
            "breakpoints": [{ "line": 4 }, { "line": 9, "condition": "x > 1", "logMessage": "x={x}" }],
        }));
        assert_eq!(arguments.breakpoints[1].condition.as_deref(), Some("x > 1"));
        assert_eq!(arguments.source, Source::path("/p/src/main.rs"));

        let frames: StackTraceResponse = round_trip(json!({
            "stackFrames": [{
                "id": 1001, "name": "demo::main", "line": 4, "column": 5,
                "source": { "name": "main.rs", "path": "/p/src/main.rs" },
            }],
            "totalFrames": 12,
        }));
        assert_eq!(frames.stack_frames[0].line, 4);

        let variables: VariablesResponse = round_trip(json!({
            "variables": [{
                "name": "items", "value": "(3) vec![1, 2, 3]",
                "type": "alloc::vec::Vec<i32, alloc::alloc::Global>",
                "variablesReference": 7, "evaluateName": "items",
            }],
        }));
        assert_eq!(variables.variables[0].variables_reference, 7);

        let step = serde_json::to_value(StepArguments::thread(3)).unwrap();
        assert_eq!(step, json!({ "threadId": 3 }));
    }

    #[test]
    fn missing_and_unknown_members_are_tolerated() {
        let capabilities: Capabilities = serde_json::from_value(json!({
            "supportsConfigurationDoneRequest": true,
            "supportsSomethingNew": true,
        }))
        .unwrap();
        assert!(capabilities.supports_configuration_done_request);
        assert!(!capabilities.supports_set_variable);
        assert_eq!(capabilities.other["supportsSomethingNew"], true);

        let breakpoint: Breakpoint = serde_json::from_value(json!({ "verified": true })).unwrap();
        assert!(breakpoint.verified && breakpoint.id.is_none());
        let _: Empty = serde_json::from_value(Value::Null).unwrap();
        let _: Empty = serde_json::from_value(json!({ "anything": 1 })).unwrap();
    }

    #[test]
    fn capabilities_events_merge() {
        let mut capabilities = Capabilities::default();
        capabilities.merge(&json!({ "supportsSetVariable": true, "extra": 1 }));
        assert!(capabilities.supports_set_variable);
        assert_eq!(capabilities.other["extra"], 1);
    }

    #[test]
    fn events_parse_and_round_trip() {
        let stopped = Event::parse(
            "stopped",
            json!({ "reason": "breakpoint", "threadId": 7, "allThreadsStopped": true, "hitBreakpointIds": [1] }),
        );
        let Event::Stopped(body) = &stopped else {
            panic!("{stopped:?}");
        };
        assert_eq!(
            (body.reason.as_str(), body.thread_id),
            ("breakpoint", Some(7))
        );
        let (name, wire) = stopped.to_wire();
        assert_eq!(Event::parse(&name, wire), stopped);

        assert_eq!(Event::parse("initialized", Value::Null), Event::Initialized);
        assert_eq!(
            Event::parse("exited", json!({ "exitCode": 3 })),
            Event::Exited(ExitedEvent { exit_code: 3 })
        );
        assert_eq!(
            Event::parse("terminated", Value::Null),
            Event::Terminated(TerminatedEvent::default())
        );
        assert!(matches!(
            Event::parse("output", json!({ "category": "stdout", "output": "hi\n" })),
            Event::Output(OutputEvent { output, .. }) if output == "hi\n"
        ));
        assert!(matches!(
            Event::parse("loadedSource", json!({})),
            Event::Other { event, .. } if event == "loadedSource"
        ));
        // A body of the wrong shape is kept rather than dropped.
        assert!(matches!(
            Event::parse("exited", json!({ "exitCode": "no" })),
            Event::Other { .. }
        ));
    }

    #[test]
    fn reverse_requests_round_trip() {
        let start: StartDebuggingArguments = round_trip(json!({
            "configuration": { "type": "pwa-node", "__pendingTargetId": "abc" },
            "request": "launch",
        }));
        assert_eq!(start.configuration["__pendingTargetId"], "abc");
        let run: RunInTerminalArguments = round_trip(json!({
            "kind": "integrated", "cwd": "/p", "args": ["node", "a.js"],
            "env": { "A": "1", "B": null },
        }));
        assert_eq!(run.args, ["node", "a.js"]);
        assert_eq!(
            serde_json::to_value(RunInTerminalResponse {
                process_id: Some(9),
                shell_process_id: None
            })
            .unwrap(),
            json!({ "processId": 9 })
        );
    }
}
