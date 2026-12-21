//! Evaluate a client script up to its next operation and replay saved outcomes on resume.
//!
//! The host saves every checkpoint before acknowledging it. It drives core and platform
//! operations by the stable action id, returning the same outcome if the id already ran.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};
use starlark::PrintHandler;
use starlark::any::ProvidesStaticType;
use starlark::collections::SmallMap;
use starlark::environment::{GlobalsBuilder, LibraryExtension, Module};
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::syntax::{AstModule, Dialect};
use starlark::values::Value;
use starlark::values::list::ListRef;
use web_time::{Duration, Instant};

use crate::client::{
    Command, Pointer, SCRIPT_API_VERSION, ScriptFunction, ScriptFunctionState, ScriptRequest,
    ScriptResult, Secret,
};
use crate::protocol::GENERAL_TOPIC;
use crate::ulid::Ulid;

const SOURCE_BYTES: usize = 64 * 1024;
const OUTPUT_BYTES: usize = 24 * 1024;
const HEAP_BYTES: usize = 32 * 1024 * 1024;
const ACTIONS: usize = 100;
const EVALUATION_TIME: Duration = Duration::from_secs(10);

#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    SearchMessages,
    SendText,
    UiGoto,
    ShareResult,
}

impl Operation {
    fn name(self) -> &'static str {
        match self {
            Self::SearchMessages => "keryx.search_messages",
            Self::SendText => "keryx.send",
            Self::UiGoto => "keryx.ui_goto",
            Self::ShareResult => "share_result",
        }
    }
}

#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    ReadOnly,
    #[default]
    Restricted,
    Auto,
}

#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grant {
    Always,
    Never,
}

/// The device's policy for this agent. The application determines its mode and available host
/// operations. A capability report and a running script consult the same decision logic.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    pub mode: Mode,
    pub grants: BTreeMap<Operation, Grant>,
    pub available: BTreeSet<Operation>,
    #[serde(default)]
    pub navigation_disabled: bool,
}

impl Policy {
    pub fn state(&self, operation: Operation) -> ScriptFunctionState {
        if self.mode == Mode::ReadOnly && operation == Operation::SendText
            || self.navigation_disabled && operation == Operation::UiGoto
            || self.grants.get(&operation) == Some(&Grant::Never)
        {
            return ScriptFunctionState::Denied;
        }
        if !self.available.contains(&operation) && operation != Operation::ShareResult {
            return ScriptFunctionState::Unavailable;
        }
        match self.grants.get(&operation) {
            Some(Grant::Always) => ScriptFunctionState::Allowed,
            _ => ScriptFunctionState::Asks,
        }
    }

    /// The signatures and docs travel to the agent in the discovery reply.
    pub fn functions(&self) -> Vec<ScriptFunction> {
        [
            (
                Operation::SearchMessages,
                "keryx.search_messages(query, *, task)",
                "Search the device's local message archive. Use a nonblank search query. Returns hit_list with chat, seq and the matching snippet, and more when older results exist.",
            ),
            (
                Operation::SendText,
                "keryx.send(chat, text, *, task, topic=None, thread=None, reply=None, mention_list=[])",
                "Send text to the given chat ID. Use a topic ID or \"general\" for topic, a message sequence for thread or reply, and account IDs for mentions. Returns {seq} after the server saves the message. Offline sends can wait for reconnect. The message carries an AI badge.",
            ),
            (
                Operation::UiGoto,
                "keryx.ui_goto(place, args=[], *, task)",
                "Open part of the app on this device. Use place \"chat\" with [chat_id], \"message\" with [chat_id, message_seq], or \"search\" with [] or [query]. Search here opens the screen. Use keryx.search_messages to get archive hits. Returns None after navigation succeeds.",
            ),
        ]
        .into_iter()
        .filter(|(operation, _, _)| self.available.contains(operation))
        .map(|(operation, signature, docs)| ScriptFunction {
            name: operation.name().to_string(),
            signature: signature.to_string(),
            docs: docs.to_string(),
            state: self.state(operation),
        })
        .collect()
    }
}

/// A page from the local archive, independent of the app's current search.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchPage {
    pub hit_list: Vec<SearchHit>,
    pub more: bool,
}

#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub chat: Ulid,
    pub seq: u64,
    pub snippet: Secret,
}

impl From<crate::client::Hit> for SearchHit {
    fn from(hit: crate::client::Hit) -> Self {
        let mut before: Vec<_> = hit.before.0.chars().rev().take(96).collect();
        before.reverse();
        let snippet = before
            .into_iter()
            .chain(hit.matched.0.chars().take(192))
            .chain(hit.after.0.chars().take(96))
            .collect();
        Self {
            chat: hit.chat,
            seq: hit.seq,
            snippet: Secret(snippet),
        }
    }
}

/// A script's description is shown beside the operation and its actual arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Action {
    pub task: Secret,
    pub arguments: Arguments,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Arguments {
    SearchMessages {
        query: Secret,
    },
    SendText {
        chat: Ulid,
        text: Secret,
        reply: Option<u64>,
        topic: Option<Ulid>,
        thread: Option<u64>,
        mentions: Vec<Ulid>,
    },
    UiGoto {
        #[serde(flatten)]
        destination: Destination,
    },
    ShareResult {
        text: Secret,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "place", rename_all = "snake_case")]
pub enum Destination {
    Chat { chat: Ulid },
    Message { chat: Ulid, seq: u64 },
    Search { query: Option<Secret> },
}

impl Arguments {
    pub fn operation(&self) -> Operation {
        match self {
            Self::SearchMessages { .. } => Operation::SearchMessages,
            Self::SendText { .. } => Operation::SendText,
            Self::UiGoto { .. } => Operation::UiGoto,
            Self::ShareResult { .. } => Operation::ShareResult,
        }
    }

    /// The platform can resolve IDs to display names while showing the exact action.
    pub fn description(&self) -> &'static str {
        match self {
            Self::SearchMessages { .. } => "Search messages on this device",
            Self::SendText { .. } => "Send a text message",
            Self::UiGoto { destination } => match destination {
                Destination::Chat { .. } => "Open a conversation",
                Destination::Message { .. } => "Open a message in its conversation",
                Destination::Search { .. } => "Open the app's Search screen",
            },
            Self::ShareResult { .. } => "Send the printed text to the agent",
        }
    }

    /// Writes use the existing core outbox, using the action id as the submission id.
    pub fn command(&self) -> Option<Command> {
        match self {
            Self::SearchMessages { query } => Some(Command::SearchMessages {
                text: query.clone(),
            }),
            Self::SendText {
                chat,
                text,
                reply,
                topic,
                thread,
                mentions,
            } => Some(Command::SendScriptText {
                chat: *chat,
                text: text.clone(),
                reply: reply.map(Pointer::Seq),
                topic: *topic,
                thread: *thread,
                mentions: mentions.clone(),
            }),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Yes,
    No,
    Always,
    Never,
}

/// A denied call returns (None, {"code": "denied"}). Platform errors use the same shape.
pub type Outcome = Result<Json, String>;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Completed {
    action: Action,
    outcome: Outcome,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
enum Phase {
    Replay,
    Approval(Action),
    Execute(Action),
    Done {
        status: String,
        output: Option<Secret>,
    },
}

/// Identifies a run on the device recorded by the server claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunKey {
    pub device: Ulid,
    pub chat: Ulid,
    pub request: u64,
}

impl RunKey {
    pub fn result_id(self) -> Ulid {
        // The result reserves the first position after all permitted host actions.
        self.action_id(ACTIONS)
    }

    fn action_id(self, action_number: usize) -> Ulid {
        let mut digest = Sha256::new();
        digest.update(b"keryx client script action");
        digest.update(self.device.bytes());
        digest.update(self.chat.bytes());
        digest.update(self.request.to_be_bytes());
        digest.update((action_number as u64).to_be_bytes());
        let hash = digest.finalize();
        let mut bytes = [0; 16];
        bytes.copy_from_slice(&hash[..16]);
        Ulid::from_bytes(bytes)
    }
}

/// Save the journal in the device's protected account store. Its contents include private
/// arguments and read results and are needed to reproduce the same evaluation across restarts.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Journal {
    key: RunKey,
    request: ScriptRequest,
    revision: u64,
    completed: Vec<Completed>,
    phase: Phase,
}

pub enum Progress {
    Save {
        revision: u64,
        journal: Box<Journal>,
    },
    Approve(Action),
    Run {
        id: Ulid,
        action: Action,
    },
    Finish {
        id: Ulid,
        result: ScriptResult,
    },
}

#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Completion {
    pub chat: Ulid,
    pub request: u64,
    pub status: String,
    pub result: u64,
    pub device: Ulid,
}

impl Journal {
    pub fn terminal_status(&self) -> Option<&str> {
        match &self.phase {
            Phase::Done { status, .. } => Some(status),
            _ => None,
        }
    }

    pub fn key(&self) -> RunKey {
        self.key
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }
}

pub struct Runner {
    journal: Journal,
    saving: bool,
}

impl Runner {
    /// Start after the client has checked the request and its saved server claim.
    pub fn new(key: RunKey, request: ScriptRequest) -> Self {
        Self {
            journal: Journal {
                key,
                request,
                revision: 1,
                completed: Vec::new(),
                phase: Phase::Replay,
            },
            saving: true,
        }
    }

    /// Continue with a journal read back from protected local storage.
    pub fn restored(journal: Journal) -> Self {
        Self {
            journal,
            saving: false,
        }
    }

    pub fn saved(&mut self, revision: u64) -> bool {
        if !self.saving || self.journal.revision != revision {
            return false;
        }
        self.saving = false;
        true
    }

    pub fn progress(&mut self, policy: &Policy) -> Progress {
        if !self.saving {
            match &self.journal.phase {
                Phase::Replay => {
                    let phase = match evaluate(&self.journal) {
                        Ok(Evaluation::Call(action)) => Phase::Approval(action),
                        Ok(Evaluation::Done(text)) if !text.0.is_empty() => Phase::Approval(Action {
                            task: self.journal.request.preview.clone(),
                            arguments: Arguments::ShareResult { text },
                        }),
                        Ok(Evaluation::Done(_)) => Phase::Done { status: "done".to_string(), output: None },
                        Err(error) => Phase::Done { status: error.to_string(), output: None },
                    };
                    self.change(phase);
                }
                Phase::Approval(action) => {
                    let action = action.clone();
                    match policy.state(action.arguments.operation()) {
                        ScriptFunctionState::Allowed => self.authorize(action),
                        ScriptFunctionState::Denied => self.refuse(action, "denied"),
                        ScriptFunctionState::Unavailable => self.refuse(action, "unavailable"),
                        ScriptFunctionState::Asks => return Progress::Approve(action),
                    }
                }
                Phase::Execute(action) => return Progress::Run {
                    id: self.journal.key.action_id(self.journal.completed.len()),
                    action: action.clone(),
                },
                Phase::Done { status, output } => return Progress::Finish {
                    id: self.journal.key.result_id(),
                    result: ScriptResult {
                        request: self.journal.key.request,
                        status: status.clone(),
                        output: output.as_ref().map(|text| json!(text)),
                        action_list: self.journal.completed.iter().map(|completed| json!({
                            "operation": completed.action.arguments.operation().name(),
                            "status": completed.outcome.as_ref().err().map_or("done", String::as_str),
                        })).collect(),
                    },
                },
            }
        }
        Progress::Save {
            revision: self.journal.revision,
            journal: Box::new(self.journal.clone()),
        }
    }

    /// Always and Never update this agent's policy. Save it with the returned journal.
    pub fn decide(&mut self, policy: &mut Policy, decision: Decision) -> bool {
        let Phase::Approval(action) = &self.journal.phase else {
            return false;
        };
        let operation = action.arguments.operation();
        if self.saving || policy.state(operation) != ScriptFunctionState::Asks {
            return false;
        }
        let action = action.clone();
        match decision {
            Decision::Always => {
                policy.grants.insert(operation, Grant::Always);
            }
            Decision::Never => {
                policy.grants.insert(operation, Grant::Never);
            }
            _ => {}
        }
        match decision {
            Decision::Yes | Decision::Always => self.authorize(action),
            Decision::No | Decision::Never => self.refuse(action, "denied"),
        }
        true
    }

    /// Supply the host outcome once it is known, including an outcome recovered from the outbox.
    pub fn completed(&mut self, id: Ulid, outcome: Outcome) -> bool {
        let Phase::Execute(action) = &self.journal.phase else {
            return false;
        };
        if self.saving || self.journal.key.action_id(self.journal.completed.len()) != id {
            return false;
        }
        self.journal.completed.push(Completed {
            action: action.clone(),
            outcome,
        });
        self.change(Phase::Replay);
        true
    }

    /// Stop at an operation boundary. A dispatched operation must first report its outcome.
    pub fn stop(&mut self) -> bool {
        if self.saving || matches!(&self.journal.phase, Phase::Execute(_) | Phase::Done { .. }) {
            return false;
        }
        self.change(Phase::Done {
            status: "stopped".to_string(),
            output: None,
        });
        true
    }

    fn change(&mut self, phase: Phase) {
        self.journal.phase = phase;
        self.journal.revision += 1;
        self.saving = true;
    }

    fn authorize(&mut self, action: Action) {
        match action.arguments {
            Arguments::ShareResult { text } => self.change(Phase::Done {
                status: "done".to_string(),
                output: Some(text),
            }),
            _ => self.change(Phase::Execute(action)),
        }
    }

    fn refuse(&mut self, action: Action, code: &str) {
        if action.arguments.operation() == Operation::ShareResult {
            self.change(Phase::Done {
                status: "output_denied".to_string(),
                output: None,
            });
        } else {
            self.journal.completed.push(Completed {
                action,
                outcome: Err(code.to_string()),
            });
            self.change(Phase::Replay);
        }
    }
}

#[derive(Debug, Clone, Copy, thiserror::Error)]
enum EvaluationError {
    #[error("unsupported")]
    Version,
    #[error("bad_script")]
    Source,
    #[error("script_timeout")]
    Timeout,
    #[error("script_memory_limit")]
    Memory,
    #[error("script_error")]
    Script,
    #[error("script_replay_mismatch")]
    Replay,
    #[error("script_action_limit")]
    Actions,
    #[error("script_output_limit")]
    Output,
    #[error("bad_argument")]
    Argument,
    #[error("bad_script_task")]
    Task,
    #[error("waiting_for_operation")]
    Paused,
}

enum Evaluation {
    Call(Action),
    Done(Secret),
}

#[derive(ProvidesStaticType)]
struct Context<'a> {
    completed: &'a [Completed],
    cursor: Cell<usize>,
    pending: RefCell<Option<Action>>,
    output: RefCell<Secret>,
    failure: Cell<Option<EvaluationError>>,
}

impl PrintHandler for Context<'_> {
    fn println(&self, text: &str) -> starlark::Result<()> {
        let mut output = self.output.borrow_mut();
        if text.len() >= OUTPUT_BYTES.saturating_sub(output.0.len()) {
            self.failure.set(Some(EvaluationError::Output));
            return Err(starlark::Error::new_other(EvaluationError::Output));
        }
        output.0.push_str(text);
        output.0.push('\n');
        Ok(())
    }
}

fn evaluate(journal: &Journal) -> Result<Evaluation, EvaluationError> {
    if journal.request.api_version != SCRIPT_API_VERSION {
        return Err(EvaluationError::Version);
    }
    let source = &journal.request.source.0;
    if source.is_empty() || source.len() > SOURCE_BYTES {
        return Err(EvaluationError::Source);
    }
    let deadline = Instant::now() + EVALUATION_TIME;
    let dialect = Dialect {
        enable_load: false,
        ..Dialect::Extended
    };
    let ast = AstModule::parse("client.star", source.clone(), &dialect)
        .map_err(|_| EvaluationError::Source)?;
    let mut globals = GlobalsBuilder::extended_by(&[LibraryExtension::Print]);
    globals.namespace("keryx", operations);
    let globals = globals.build();
    let context = Context {
        completed: &journal.completed,
        cursor: Cell::new(0),
        pending: RefCell::new(None),
        output: RefCell::new(Secret(String::new())),
        failure: Cell::new(None),
    };
    let ran = Module::with_temp_heap(|module| {
        let mut eval = Evaluator::new(&module);
        eval.extra = Some(&context);
        eval.set_print_handler(&context);
        eval.set_check_cancelled(Box::new(move || Instant::now() >= deadline));
        eval.set_max_heap_size(HEAP_BYTES)
            .map_err(|_| EvaluationError::Memory)?;
        let ran = eval
            .eval_module(ast, &globals)
            .map(|_| ())
            .map_err(|error| match error.kind() {
                starlark::ErrorKind::Other(error) | starlark::ErrorKind::Native(error) => error
                    .downcast_ref::<EvaluationError>()
                    .copied()
                    .unwrap_or(EvaluationError::Script),
                _ => EvaluationError::Script,
            });
        // Check the final allocation too, before returning a proposed operation or printed text.
        if eval.heap().peak_allocated_bytes() + eval.frozen_heap().allocated_bytes() > HEAP_BYTES {
            return Err(EvaluationError::Memory);
        }
        Ok(ran)
    })?;
    if let Some(error) = context.failure.take() {
        return Err(error);
    }
    if context.cursor.get() != journal.completed.len() {
        return Err(EvaluationError::Replay);
    }
    if let Some(action) = context.pending.into_inner() {
        return Ok(Evaluation::Call(action));
    }
    if Instant::now() >= deadline {
        return Err(EvaluationError::Timeout);
    }
    ran?;
    Ok(Evaluation::Done(context.output.into_inner()))
}

#[starlark_module]
fn operations(builder: &mut GlobalsBuilder) {
    fn search_messages<'v>(
        query: String,
        #[starlark(require = named)] task: Option<Value<'v>>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Value<'v>> {
        let task = task_description(eval, task)?;
        if query.trim().is_empty() {
            return Err(starlark::Error::new_other(EvaluationError::Argument));
        }
        call(
            eval,
            task,
            Arguments::SearchMessages {
                query: Secret(query),
            },
        )
    }

    fn send<'v>(
        chat: &str,
        text: String,
        #[starlark(require = named)] task: Option<Value<'v>>,
        #[starlark(kwargs)] options: SmallMap<String, Value<'v>>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Value<'v>> {
        let task = task_description(eval, task)?;
        let invalid = || starlark::Error::new_other(EvaluationError::Argument);
        if text.trim().is_empty() {
            return Err(invalid());
        }
        let (mut topic, mut thread, mut reply) = (None, None, None);
        let mut mentions = Vec::new();
        for (name, value) in options {
            match name.as_str() {
                "topic" if !value.is_none() => {
                    let name = value.unpack_str().ok_or_else(invalid)?;
                    topic = Some(if name == "general" {
                        GENERAL_TOPIC
                    } else {
                        chat_id(name)?
                    });
                }
                "thread" if !value.is_none() => thread = Some(sequence(value)?),
                "reply" if !value.is_none() => reply = Some(sequence(value)?),
                "topic" | "thread" | "reply" => {}
                "mention_list" => {
                    let Json::Array(list) = value.to_json_value().map_err(|_| invalid())? else {
                        return Err(invalid());
                    };
                    for person in list {
                        let id = person
                            .as_str()
                            .or_else(|| person.get("id").and_then(Json::as_str));
                        mentions.push(chat_id(id.ok_or_else(invalid)?)?);
                    }
                }
                _ => return Err(invalid()),
            }
        }
        call(
            eval,
            task,
            Arguments::SendText {
                chat: chat_id(chat)?,
                text: Secret(text),
                reply,
                topic,
                thread,
                mentions,
            },
        )
    }

    fn ui_goto<'v>(
        place: &str,
        args: Option<&ListRef<'v>>,
        #[starlark(require = named)] task: Option<Value<'v>>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Value<'v>> {
        let task = task_description(eval, task)?;
        let invalid = || starlark::Error::new_other(EvaluationError::Argument);
        let destination = match (place, args.map_or(&[][..], ListRef::content)) {
            ("chat", [chat]) => Destination::Chat {
                chat: chat_id(chat.unpack_str().ok_or_else(invalid)?)?,
            },
            ("message", [chat, seq]) => Destination::Message {
                chat: chat_id(chat.unpack_str().ok_or_else(invalid)?)?,
                seq: sequence(*seq)?,
            },
            ("search", []) => Destination::Search { query: None },
            ("search", [query]) => Destination::Search {
                query: Some(Secret(query.unpack_str().ok_or_else(invalid)?.to_string())),
            },
            _ => return Err(invalid()),
        };
        call(eval, task, Arguments::UiGoto { destination })
    }
}

fn chat_id(value: &str) -> starlark::Result<Ulid> {
    Ulid::parse(value)
        .ok()
        .filter(|id| *id != Ulid::ZERO)
        .ok_or_else(|| starlark::Error::new_other(EvaluationError::Argument))
}

fn sequence(value: Value<'_>) -> starlark::Result<u64> {
    value
        .to_json_value()
        .ok()
        .and_then(|value| value.as_u64())
        .filter(|sequence| *sequence > 0)
        .ok_or_else(|| starlark::Error::new_other(EvaluationError::Argument))
}

fn task_description(
    eval: &Evaluator<'_, '_, '_>,
    value: Option<Value<'_>>,
) -> starlark::Result<Secret> {
    let task = value.and_then(|value| value.unpack_str()).map(str::trim);
    if let Some(task) = task
        && task
            .split_whitespace()
            .filter(|word| word.chars().any(char::is_alphanumeric))
            .take(3)
            .count()
            == 3
    {
        return Ok(Secret(task.to_string()));
    }
    if let Some(context) = eval.extra.and_then(|extra| extra.downcast_ref::<Context>()) {
        context.failure.set(Some(EvaluationError::Task));
    }
    Err(starlark::Error::new_other(EvaluationError::Task))
}

fn call<'v>(
    eval: &mut Evaluator<'v, '_, '_>,
    task: Secret,
    arguments: Arguments,
) -> starlark::Result<Value<'v>> {
    let context = eval
        .extra
        .and_then(|extra| extra.downcast_ref::<Context>())
        .ok_or_else(|| starlark::Error::new_other(EvaluationError::Script))?;
    let cursor = context.cursor.get();
    let action = Action { task, arguments };
    if let Some(saved) = context.completed.get(cursor) {
        if saved.action != action {
            context.failure.set(Some(EvaluationError::Replay));
            return Err(starlark::Error::new_other(EvaluationError::Replay));
        }
        context.cursor.set(cursor + 1);
        let heap = eval.heap();
        let (value, error) = match &saved.outcome {
            Ok(value) => (value.clone(), Json::Null),
            Err(code) => (Json::Null, json!({"code": code})),
        };
        return Ok(heap.alloc((heap.alloc(value), heap.alloc(error))));
    }
    if cursor >= ACTIONS {
        context.failure.set(Some(EvaluationError::Actions));
        return Err(starlark::Error::new_other(EvaluationError::Actions));
    }
    context.pending.replace(Some(action));
    Err(starlark::Error::new_other(EvaluationError::Paused))
}
