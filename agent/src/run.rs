//! The one loop: wakes, rules, context, compaction, limits, checkpoints and the run log. It starts
//! everything else, so `agent.toml`'s settings, which every part reads, live here.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64ct::{Base64, Encoding};
use keryx_core::client::{Command, Event, Pointer, Secret as Hidden, ShownProfile, fold_name};
use keryx_core::ulid::Ulid;
use minijinja::value::Serde;
use minijinja::{Environment, UndefinedBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tanzim::parser::{Parse, toml::Toml};
use tokio::sync::{mpsc, oneshot};

use crate::connect::{Ask, lock, new_id, now, time_text};
use crate::index::Index;
use crate::llm::{self, Llm, Reply, ToolCall};
use crate::script::{self, Env, Mode, WakeFailure, duration_text};
use crate::store::{
    EventKind, EventRow, LoopScope, NewEvent, OutgoingRow, OutgoingState, OutputRow, RunRow,
    RunState, StepRow,
};

/// `agent.toml`, as `main.rs` read and checked it.
#[derive(Deserialize)]
pub struct Settings {
    /// The keryx server, `http://` or `https://`.
    pub url: String,
    /// The agent account's token, from its owner's app.
    pub token: String,
    /// The account's words. Never logged, never sent.
    pub words: String,
    /// Where `agent.db`, `index/`, `tmp/` and `chats/` live.
    pub directory: PathBuf,
    /// An IANA name: schedules' zone when they name none, and the system prompt's local time.
    #[serde(default = "utc")]
    pub timezone: String,
    /// Other names people use for this agent, available to its system prompt.
    #[serde(default)]
    pub nickname_list: Vec<String>,
    pub llm: LlmSettings,
    #[serde(default)]
    pub prompt: PromptSettings,
    #[serde(skip)]
    system_templates: Environment<'static>,
    #[serde(default)]
    pub context: ContextSettings,
    #[serde(default)]
    pub context_limits: ContextLimits,
    #[serde(default)]
    pub search: SearchSettings,
    #[serde(default)]
    pub memory: MemorySettings,
    pub skills: Option<SkillSettings>,
    #[serde(default)]
    pub voice: crate::speech::Settings,
    #[serde(default)]
    pub limits: Limits,
    pub http: Option<HttpSettings>,
    /// `[secrets]`: each a value and the hosts it may go to.
    #[serde(default)]
    pub secrets: BTreeMap<String, Secret>,
    /// `[[wake]]`, in order: the first that matches decides.
    #[serde(default)]
    pub wake: Vec<WakeRule>,
}

fn utc() -> String {
    "UTC".to_string()
}

/// `[llm]`.
#[derive(Deserialize)]
pub struct LlmSettings {
    /// Only `chat_completions` for now.
    #[serde(default = "chat_completions")]
    pub protocol: String,
    pub url: String,
    pub key: String,
    pub model: String,
    /// The longest wait between failed calls.
    #[serde(default = "five_minutes")]
    pub backoff_max: Duration,
}

fn chat_completions() -> String {
    "chat_completions".to_string()
}

fn five_minutes() -> Duration {
    Duration::from_secs(5 * 60)
}

/// `[prompt]`. Unset texts use the built-in defaults.
#[derive(Default, Deserialize)]
pub struct PromptSettings {
    pub system: Option<String>,
    pub compact: Option<String>,
    pub limit: Option<String>,
    #[serde(default)]
    pub hints: Vec<String>,
    pub safety: Option<Vec<String>>,
    #[serde(default)]
    pub send_final: bool,
}

/// `[context]`.
#[derive(Deserialize)]
#[serde(default)]
pub struct ContextSettings {
    /// Input bytes before compaction.
    pub max: u64,
    /// Earlier messages per chat, topic and thread group.
    pub around: u64,
    /// Total JSON bytes of those messages.
    pub around_bytes: u64,
    pub reuse_on_wake: ReuseOnWake,
}

impl Default for ContextSettings {
    fn default() -> Self {
        let background = ContextBudget::default();
        Self {
            max: 256 * 1024,
            around: background.count,
            around_bytes: background.bytes,
            reuse_on_wake: ReuseOnWake::default(),
        }
    }
}

/// `[context.reuse_on_wake]`. Either missing or zero value keeps a fresh loop per wake.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct ReuseOnWake {
    pub calls: u64,
    pub within: Duration,
}

impl ReuseOnWake {
    pub(crate) fn enabled(&self) -> bool {
        self.calls > 0 && !self.within.is_zero()
    }

    fn oldest(&self, stamp: i64) -> i64 {
        if !self.enabled() {
            return i64::MAX;
        }
        let within = i64::try_from(self.within.as_millis()).unwrap_or(i64::MAX);
        stamp.saturating_sub(within)
    }
}

/// `[context_limits]`. Scheduled runs and wake scripts have independent limits.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct ContextLimits {
    pub schedule: ContextBudget,
    pub wake_script: ContextBudget,
}

/// Limits on background messages and their JSON bytes.
#[derive(Clone, Copy, Deserialize)]
#[serde(default)]
pub struct ContextBudget {
    pub count: u64,
    pub bytes: u64,
}

impl Default for ContextBudget {
    fn default() -> Self {
        Self {
            count: 10,
            bytes: 16 * 1024,
        }
    }
}

/// `[search]`. `plain` on keeps messages' plaintext in the index.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct SearchSettings {
    pub plain: bool,
}

/// `[memory]`.
#[derive(Deserialize)]
#[serde(default)]
pub struct MemorySettings {
    /// The most common words per memory in the system template. 0 gives counts only.
    pub hint_words: u64,
}

impl Default for MemorySettings {
    fn default() -> Self {
        Self { hint_words: 10 }
    }
}

/// `[skills]`.
#[derive(Deserialize)]
pub struct SkillSettings {
    pub directory: PathBuf,
    #[serde(default)]
    pub writable: bool,
}

/// `[limits]`.
#[derive(Deserialize)]
#[serde(default)]
pub struct Limits {
    pub script_time: Duration,
    pub script_output: u64,
    /// Per wake.
    pub tool_calls: u64,
    pub wake_script: Duration,
    pub http_time: Duration,
    pub http_body: u64,
    /// Every memory's notes together.
    pub memory_notes: u64,
    pub memory_note: u64,
    /// `agent.db`, `index/`, `tmp/` and `chats/` together.
    pub storage: u64,
    /// The share of `storage` past which a `storage` event wakes the loop.
    pub storage_warn: f64,
    /// Unset keeps run logs until removed.
    pub runs_keep: Option<Duration>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            script_time: Duration::from_secs(30),
            script_output: 64 * 1024,
            tool_calls: 50,
            wake_script: Duration::from_secs(1),
            http_time: Duration::from_secs(30),
            http_body: 10 * 1024 * 1024,
            memory_notes: 10_000,
            memory_note: 16 * 1024,
            storage: 10 * 1024 * 1024 * 1024,
            storage_warn: 0.8,
            runs_keep: None,
        }
    }
}

/// `[http]`. `allow` unset means any host; a list, even an empty one, means only those.
#[derive(Deserialize)]
pub struct HttpSettings {
    pub allow: Option<Vec<String>>,
}

/// One of `[secrets]`.
#[derive(Deserialize)]
pub struct Secret {
    pub value: String,
    pub hosts: Vec<String>,
}

/// One `[[wake]]` rule. An empty list is a condition not set.
#[derive(Deserialize)]
pub struct WakeRule {
    #[serde(default)]
    pub chat: Vec<String>,
    #[serde(default)]
    pub chat_type: Vec<String>,
    #[serde(default)]
    pub folder: Vec<String>,
    #[serde(default)]
    pub topic: Vec<String>,
    /// True: only in threads. False: only main lists.
    pub thread: Option<bool>,
    #[serde(default)]
    pub sender: Vec<String>,
    #[serde(default)]
    pub content_kind: Vec<String>,
    #[serde(default)]
    pub event: Vec<String>,
    pub mentions_me: Option<bool>,
    pub replies_to_me: Option<bool>,
    /// Let this rule wake on ordinary messages that do not address the agent.
    #[serde(default)]
    pub allow_unaddressed: bool,
    /// A Starlark file defining `wake(event)`.
    pub script: Option<PathBuf>,
    /// Send an encrypted message to the owner for each script failure.
    #[serde(default)]
    pub report_failure: bool,
    /// `wake` or `ignore`.
    pub action: String,
    /// Overrides `[prompt]` for this rule.
    pub prompt: Option<PromptOverride>,
    /// Overrides `[context]` for this rule.
    pub context: Option<ContextOverride>,
}

/// `[wake.prompt]`.
#[derive(Deserialize)]
pub struct PromptOverride {
    pub system: Option<String>,
    pub compact: Option<String>,
    pub limit: Option<String>,
    pub send_final: Option<bool>,
}

/// `[wake.context]`.
#[derive(Deserialize)]
pub struct ContextOverride {
    pub max: Option<u64>,
    pub around: Option<u64>,
    pub around_bytes: Option<u64>,
}

// =================================================================================================
// The loop
// =================================================================================================

/// The draft of the built-in compaction prompt, for the author's approval before it is kept.
pub const COMPACT_PROMPT: &str = "\
This wake has grown past what the model can take in. Write a summary that lets you carry on from here \
with nothing else: what woke you and who asked for what, what you have done so far with every id, seq, \
username and time your scripts returned, what failed and why, and what is left to do. Write only the \
summary.";

/// The draft of the built-in limit prompt, for the author's approval before it is kept.
pub const LIMIT_PROMPT: &str = "\
You have used every tool call this wake allows. You have one last starlark call: leave things in a \
clear state. Tell the people waiting on you where you stopped and that they can tell you to continue, \
and keep in memory or a schedule what the next wake needs. The wake ends after that call.";

const DEFAULT_SYSTEM_KEY: &str = "built-in system prompt";
const SYSTEM_KEY: &str = "prompt.system";
const SAFETY_KEY: &str = "prompt.safety";

/// The data a system template may see. Identity fields can be null until the server supplies them.
#[derive(Serialize)]
struct PromptContext<'a> {
    me: Value,
    owner: Value,
    nickname_list: &'a [String],
    secret_name_list: Vec<&'a str>,
    now_utc: String,
    now_local: String,
    timezone: &'a str,
    memory_list: Vec<PromptMemory>,
    reuse_on_wake: bool,
    stt_configured: bool,
    tts_configured: bool,
    stt_measure: Option<crate::speech::Speed>,
    tts_measure: Option<crate::speech::Speed>,
    hints: &'a [String],
    safety: &'a [String],
}

#[derive(Serialize)]
struct PromptMemory {
    chat: Option<String>,
    chat_name: Option<String>,
    note_count: usize,
    word_list: Vec<String>,
}

fn wake_system_key(index: usize) -> String {
    format!("wake #{} prompt.system", index + 1)
}

fn prompt_person(person: Value) -> Value {
    if person.is_null() {
        return json!({"id": null, "username": null, "display_name": null});
    }
    person
}

impl Settings {
    /// Compiles every source and exercises it with empty and populated optional fields at startup.
    pub fn prepare_system_prompts(&mut self) -> Vec<String> {
        let mut templates = Environment::new();
        templates.set_undefined_behavior(UndefinedBehavior::Strict);
        let source = tanzim::source::file("built-in agent.toml").into();
        let defaults = match Toml::new().parse(&source, include_bytes!("agent.toml"), &[]) {
            Ok(defaults) => defaults,
            Err(error) => return vec![format!("{DEFAULT_SYSTEM_KEY}: {error}")],
        };
        let Some(default_system) = defaults
            .get_path(SYSTEM_KEY)
            .and_then(|system| system.value().as_string())
        else {
            return vec![format!(
                "{DEFAULT_SYSTEM_KEY}: missing {SYSTEM_KEY} in built-in agent.toml"
            )];
        };
        if self.prompt.safety.is_none() {
            let Some(rules) = defaults
                .get_path(SAFETY_KEY)
                .and_then(|safety| safety.value().as_list())
                .and_then(|items| {
                    items
                        .iter()
                        .map(|item| item.value().as_string().cloned())
                        .collect::<Option<Vec<_>>>()
                })
            else {
                return vec![format!(
                    "{SAFETY_KEY}: expected a list of texts in built-in agent.toml"
                )];
            };
            self.prompt.safety = Some(rules);
        }
        let mut sources = vec![(DEFAULT_SYSTEM_KEY.to_string(), default_system.as_str())];
        if let Some(source) = &self.prompt.system {
            sources.push((SYSTEM_KEY.to_string(), source));
        }
        for (index, rule) in self.wake.iter().enumerate() {
            if let Some(source) = rule
                .prompt
                .as_ref()
                .and_then(|prompt| prompt.system.as_deref())
            {
                sources.push((wake_system_key(index), source));
            }
        }
        let chat = "01JC0000000000000000000000";
        let stamp = now();
        let now_utc = time_text(stamp);
        let now_local = local_text(stamp, &self.timezone);
        let mut samples = Vec::new();
        use crate::speech::Speed::{Fast, Normal, Slow};
        for (populated, stt_measure, tts_measure) in [
            (false, None, None),
            (true, Some(Slow), Some(Slow)),
            (true, Some(Fast), Some(Normal)),
            (true, Some(Normal), Some(Fast)),
            (true, Some(Fast), None),
            (true, None, Some(Fast)),
        ] {
            let mut memory_list = vec![PromptMemory {
                chat: None,
                chat_name: None,
                note_count: if populated { 1 } else { 0 },
                word_list: Vec::new(),
            }];
            if populated {
                let mut word_list = vec!["release".to_string(), "plan".to_string()];
                word_list.truncate(usize::try_from(self.memory.hint_words).unwrap_or(usize::MAX));
                memory_list.push(PromptMemory {
                    chat: Some(chat.to_string()),
                    chat_name: Some("Team".to_string()),
                    note_count: 2,
                    word_list,
                });
            }
            let owner = match populated {
                true => {
                    json!({"id": "01JC0000000000000000000001", "username": "owner", "display_name": "Owner"})
                }
                false => Value::Null,
            };
            samples.push(minijinja::Value::from(Serde(PromptContext {
                me: json!({"id": "01JC0000000000000000000002", "username": "helper_agent", "display_name": populated.then_some("Helper Agent")}),
                owner: prompt_person(owner),
                nickname_list: &self.nickname_list,
                secret_name_list: self.secrets.keys().map(String::as_str).collect(),
                now_utc: now_utc.clone(),
                now_local: now_local.clone(),
                timezone: &self.timezone,
                memory_list,
                reuse_on_wake: self.context.reuse_on_wake.enabled(),
                stt_configured: stt_measure.is_some(),
                tts_configured: tts_measure.is_some(),
                stt_measure,
                tts_measure,
                hints: &self.prompt.hints,
                safety: self.prompt.safety.as_deref().unwrap_or_default(),
            })));
        }
        let mut problems = Vec::new();
        for (name, source) in sources {
            if let Err(error) = templates.add_template_owned(name.clone(), source.to_string()) {
                problems.push(format!("{name}: {error}"));
                continue;
            }
            let template = match templates.get_template(&name) {
                Ok(template) => template,
                Err(error) => {
                    problems.push(format!("{name}: {error}"));
                    continue;
                }
            };
            let mut unknown = Vec::new();
            let mut dynamic = Vec::new();
            for variable in template.undeclared_variables(false) {
                if source != default_system
                    && self.context.reuse_on_wake.enabled()
                    && matches!(variable.as_str(), "now_utc" | "now_local" | "memory_list")
                {
                    dynamic.push(variable);
                    continue;
                }
                let known = samples[0]
                    .get_attr(&variable)
                    .is_ok_and(|value| !value.is_undefined())
                    || templates.globals().any(|(global, _)| global == variable);
                if !known {
                    unknown.push(variable);
                }
            }
            if !dynamic.is_empty() {
                dynamic.sort();
                problems.push(format!(
                    "{name}: with context.reuse_on_wake enabled, these variables are in the wake events: {}",
                    dynamic.join(", ")
                ));
                continue;
            }
            if !unknown.is_empty() {
                unknown.sort();
                problems.push(format!(
                    "{name}: unknown template variables: {}",
                    unknown.join(", ")
                ));
                continue;
            }
            for sample in &samples {
                if let Err(error) = template.render(sample.clone()) {
                    problems.push(format!("{name}: {error}"));
                    break;
                }
            }
        }
        self.system_templates = templates;
        problems
    }
}

/// What a compaction's summary is introduced with.
const COMPACTED: &str = "This wake so far, compacted:\n\n";

/// How often storage is measured and the owner looked for.
const EVERY_MINUTE: i64 = 60_000;

/// How often old runs are removed, besides at startup.
const DAY: i64 = 86_400_000;

/// How long the loop waits for a profile from the server.
const ASK_TIME: Duration = Duration::from_secs(20);

/// Trouble's causes, by rank: the first one set is the presence text sent.
const STORAGE_FULL: u8 = 0;
const LLM_FAILING: u8 = 1;
const STUCK: u8 = 2;
const STORAGE_WARN: u8 = 3;

/// The agent's trouble, sent as its presence text to its owner.
struct Trouble {
    asks: mpsc::UnboundedSender<Ask>,
    causes: BTreeMap<u8, String>,
    sent: Option<String>,
}

impl Trouble {
    fn set(&mut self, rank: u8, text: Option<String>) {
        match text {
            Some(text) => {
                self.causes.insert(rank, text);
            }
            None => {
                self.causes.remove(&rank);
            }
        }
        let first = self.causes.values().next().cloned();
        if first != self.sent {
            match &first {
                Some(text) => tracing::warn!(
                    code = text.split(':').next().unwrap_or_default(),
                    "having trouble"
                ),
                None => tracing::info!("trouble cleared"),
            }
            self.sent = first.clone();
            let _ = self.asks.send(Ask::Trouble { text: first });
        }
    }
}

/// Waiting events sorted by the rules.
#[derive(Default)]
struct Sorted {
    /// Those that wake the loop.
    woken: Vec<EventRow>,
    /// The rule the oldest woken event matched, whose overrides the run takes.
    rule: Option<usize>,
    /// Those shown with the next wake but waking nothing: writes' results and events deferred
    /// with no time.
    riding: Vec<EventRow>,
    /// The conversation whose loop gets this wake, when reuse is enabled.
    scope: Option<LoopScope>,
}

/// One run as it goes.
struct Wake {
    run: Ulid,
    scope: Option<LoopScope>,
    rule: Option<usize>,
    system: Value,
    messages: Vec<Value>,
    /// Which message holds which step's tool output, oldest first, so compaction can trim them.
    tool_steps: VecDeque<(usize, u64)>,
    /// Messages already in the input, by chat and seq, never sent twice until a compaction.
    shown: HashSet<(Ulid, u64)>,
    /// The events each group holds, for `inbox.defer`.
    groups: HashMap<String, Vec<Ulid>>,
    next_group: u64,
    /// Tool calls run.
    calls: u64,
    step: u64,
    /// The first message that woke it: `send_final` replies to it, and notes name it as their source.
    trigger: Option<Value>,
    /// `llm.attach`'s images for the next input.
    attach: Vec<PathBuf>,
    /// The tool calls run when the limit prompt went in: one more ends the wake.
    limit_at: Option<u64>,
    /// Compaction failed once already, so the wake is ending through the limit prompt.
    squeezed: bool,
    /// The events the next step shows when opening or reopening the loop.
    first: Option<Vec<EventRow>>,
}

impl Wake {
    fn new(run: Ulid, scope: Option<LoopScope>) -> Self {
        Self {
            run,
            scope,
            rule: None,
            system: Value::Null,
            messages: Vec::new(),
            tool_steps: VecDeque::new(),
            shown: HashSet::new(),
            groups: HashMap::new(),
            next_group: 0,
            calls: 0,
            step: 0,
            trigger: None,
            attach: Vec::new(),
            limit_at: None,
            squeezed: false,
            first: None,
        }
    }

    /// Where a note made in this run comes from: the trigger's chat, sender and seq.
    fn source(&self) -> Option<(Ulid, Option<Ulid>, Option<u64>)> {
        let trigger = self.trigger.as_ref()?;
        let chat = Ulid::parse(trigger["chat"].as_str()?).ok()?;
        let sender = trigger["sender"]
            .as_str()
            .and_then(|text| Ulid::parse(text).ok());
        Some((chat, sender, trigger["seq"].as_u64()))
    }
}

/// The loop's own state.
struct Agent {
    env: Arc<Env>,
    llm: Llm,
    trouble: Mutex<Trouble>,
    /// When this process started: a schedule due before it was late because the agent was down.
    started: i64,
    /// Schedules that came due while a run went on, and waited for it.
    waited: HashSet<Ulid>,
    storage_at: i64,
    trimmed_at: i64,
    warned: bool,
    full: bool,
    names_at: Option<i64>,
}

/// Runs the loop on the calling thread until the process stops or a system prompt fails to render.
pub fn run(env: Arc<Env>) -> anyhow::Result<()> {
    let settings = env.settings.clone();
    let llm = Llm::new(
        &settings.llm.url,
        &settings.llm.key,
        &settings.llm.model,
        settings.llm.backoff_max,
    );
    let trouble = Trouble {
        asks: env.shared.asks.clone(),
        causes: BTreeMap::new(),
        sent: None,
    };
    let mut agent = Agent {
        env,
        llm,
        trouble: Mutex::new(trouble),
        started: now(),
        waited: HashSet::new(),
        storage_at: 0,
        trimmed_at: 0,
        warned: false,
        full: false,
        names_at: None,
    };
    agent.remove_old_runs(now());
    let running = lock(&agent.env.shared.store).running();
    match running {
        Ok(Some(run)) => agent.observing(|agent| agent.resume(run)),
        Ok(None) => {}
        Err(error) => tracing::error!(error = %error, "could not read the run log"),
    }
    loop {
        agent.housekeeping();
        agent.fire_due(None);
        let sorted = agent.sort_waiting(None);
        if sorted.woken.is_empty() {
            agent.sleep();
        } else {
            agent.observing(|agent| agent.wake(sorted))?;
        }
    }
}

/// The input's size, as the provider receives it.
fn size(messages: &[Value]) -> u64 {
    let text = serde_json::to_string(messages).unwrap_or_default();
    u64::try_from(text.len()).unwrap_or(u64::MAX)
}

fn user(text: String) -> Value {
    json!({"role": "user", "content": text})
}

/// A size as the presence text shows it, such as `8.3 GiB`.
fn size_text(bytes: u64) -> String {
    for (unit, size) in [("GiB", 1u64 << 30), ("MiB", 1 << 20), ("KiB", 1 << 10)] {
        if bytes >= size {
            return format!("{:.1} {unit}", bytes as f64 / size as f64);
        }
    }
    format!("{bytes} B")
}

/// The time in a zone, for the system template.
fn local_text(stamp: i64, zone: &str) -> String {
    let Ok(tz) = jiff::tz::TimeZone::get(zone) else {
        return String::new();
    };
    match jiff::Timestamp::from_millisecond(stamp) {
        Ok(time) => time.to_zoned(tz).strftime("%Y-%m-%d %H:%M, %A").to_string(),
        Err(_) => String::new(),
    }
}

fn listed(list: &[String], value: Option<&str>) -> bool {
    list.is_empty() || value.is_some_and(|value| list.iter().any(|item| item == value))
}

fn event_scope(row: &EventRow) -> Option<LoopScope> {
    let chat = row.chat?;
    let main = matches!(row.kind, EventKind::Invitation | EventKind::JoinRequest);
    Some(LoopScope {
        chat,
        topic: if main { None } else { row.topic },
        thread: if main { None } else { row.thread_seq },
    })
}

/// Who an event is from, by username.
fn sender_of(body: &Value) -> Option<&str> {
    for value in [
        &body["message"]["sender"],
        &body["sender"],
        &body["by"],
        &body["inviter"],
    ] {
        if let Some(name) = value["username"].as_str() {
            return Some(name);
        }
    }
    None
}

/// Whether an event is about a stored message of its chat, whose seq it carries.
fn about_message(kind: EventKind) -> bool {
    matches!(
        kind,
        EventKind::Message
            | EventKind::Reaction
            | EventKind::Answer
            | EventKind::Ack
            | EventKind::Edit
            | EventKind::Delete
            | EventKind::Added
            | EventKind::Removed
    )
}

/// An event as the model reads it: its body with its id, without the chat fields its group carries
/// when `bare`.
fn event_json(row: &EventRow, bare: bool) -> Value {
    let mut body = row.body.clone();
    if let Some(object) = body.as_object_mut() {
        if bare {
            object.remove("chat");
            object.remove("chat_type");
            object.remove("chat_name");
        }
        object.insert("id".to_string(), json!(row.id.to_string()));
    }
    body
}

/// The first message that woke a run.
fn trigger_of(events: &[EventRow]) -> Option<Value> {
    for row in events {
        let message = matches!(
            row.kind,
            EventKind::Message | EventKind::Reaction | EventKind::Answer | EventKind::Ack
        );
        if let (true, Some(chat), Some(seq)) = (message, row.chat, row.seq) {
            return Some(json!({
                "chat": chat.to_string(),
                "seq": seq,
                "topic": row.topic.map(|topic| topic.to_string()),
                "thread": row.thread_seq,
                "sender": row.body["message"]["sender"]["id"],
            }));
        }
    }
    None
}

/// A step's tool output, from its saved prints and actions.
fn tool_text(outputs: &[OutputRow], cut: bool, trimmed: bool) -> String {
    let mut prints = String::new();
    let mut actions = String::new();
    for output in outputs {
        if output.action {
            actions.push_str(&output.body);
            actions.push('\n');
        } else {
            prints.push_str(&output.body);
            if !output.body.ends_with('\n') {
                prints.push('\n');
            }
        }
    }
    let mut text = String::new();
    if cut {
        text.push_str(
            "A restart cut this script short. What it printed and did until then follows; it was \
             not run again.\n",
        );
    }
    if trimmed {
        text.push_str("Its printed output was removed to fit the context; its actions are kept.\n");
    } else {
        text.push_str("output:\n");
        if prints.is_empty() {
            text.push_str("(nothing printed)\n");
        } else {
            text.push_str(&prints);
        }
    }
    text.push_str("actions:\n");
    if actions.is_empty() {
        text.push_str("(none)\n");
    } else {
        text.push_str(&actions);
    }
    text
}

/// Events made into a step's input.
struct Input {
    text: String,
    ids: Vec<Ulid>,
    /// Messages newly shown, by chat and seq.
    shown: Vec<(Ulid, u64)>,
    groups: Map<String, Value>,
}

/// A step's intentions: each text with its audience.
type Intentions = Vec<(String, Vec<(Ulid, Option<Ulid>, Option<u64>)>)>;

/// Reads a tool call: its script and its checked intention list.
fn parse_call(call: &ToolCall) -> Result<(String, Intentions), String> {
    if call.name != "starlark" {
        return Err(format!(
            "there is no tool {:?}: the one tool is starlark",
            call.name
        ));
    }
    let arguments: Value = serde_json::from_str(&call.arguments)
        .map_err(|_| "the arguments are not JSON".to_string())?;
    let script = arguments["script"]
        .as_str()
        .ok_or_else(|| "script is missing".to_string())?
        .to_string();
    let Some(entries) = arguments["intention_list"].as_array() else {
        return Err("intention_list is missing: say what this step is for".to_string());
    };
    if entries.is_empty() {
        return Err("intention_list needs at least one entry".to_string());
    }
    let mut list = Vec::new();
    let mut named = HashSet::new();
    for entry in entries {
        let text = entry["intention"]
            .as_str()
            .map(str::trim)
            .unwrap_or_default();
        if text.is_empty() || text.chars().count() > 140 {
            return Err("each intention is 1 to 140 characters".to_string());
        }
        let mut audience = Vec::new();
        for item in entry["chat_list"].as_array().cloned().unwrap_or_default() {
            let place = script::audience(&item).map_err(|fail| fail.message().to_string())?;
            if !named.insert(place.0) {
                return Err(format!(
                    "chat {} is in more than one intention: one text per chat",
                    place.0
                ));
            }
            audience.push(place);
        }
        list.push((text.to_string(), audience));
    }
    Ok((script, list))
}

impl Agent {
    fn rule(&self, wake: &Wake) -> Option<&WakeRule> {
        wake.rule
            .and_then(|index| self.env.settings.wake.get(index))
    }

    fn prompt_of(&self, rule: Option<usize>) -> Option<&PromptOverride> {
        rule.and_then(|index| self.env.settings.wake.get(index))
            .and_then(|rule| rule.prompt.as_ref())
    }

    fn compact_prompt(&self, rule: Option<usize>) -> String {
        let prompt = &self.env.settings.prompt;
        self.prompt_of(rule)
            .and_then(|over| over.compact.clone())
            .or_else(|| prompt.compact.clone())
            .unwrap_or_else(|| COMPACT_PROMPT.to_string())
    }

    fn limit_prompt(&self, rule: Option<usize>) -> String {
        let prompt = &self.env.settings.prompt;
        self.prompt_of(rule)
            .and_then(|over| over.limit.clone())
            .or_else(|| prompt.limit.clone())
            .unwrap_or_else(|| LIMIT_PROMPT.to_string())
    }

    fn send_final(&self, wake: &Wake) -> bool {
        self.prompt_of(wake.rule)
            .and_then(|over| over.send_final)
            .unwrap_or(self.env.settings.prompt.send_final)
    }

    fn max(&self, wake: &Wake) -> u64 {
        self.rule(wake)
            .and_then(|rule| rule.context.as_ref())
            .and_then(|context| context.max)
            .unwrap_or(self.env.settings.context.max)
    }

    fn set_trouble(&self, rank: u8, text: Option<String>) {
        lock(&self.trouble).set(rank, text);
    }

    // ---------------------------------------------------------------------------------------------
    // Between wakes
    // ---------------------------------------------------------------------------------------------

    fn remove_old_runs(&mut self, stamp: i64) {
        self.trimmed_at = stamp;
        let Some(keep) = self.env.settings.limits.runs_keep else {
            return;
        };
        let before = stamp.saturating_sub(i64::try_from(keep.as_millis()).unwrap_or(i64::MAX));
        match lock(&self.env.shared.store).remove_runs(before) {
            Ok(0) => {}
            Ok(count) => tracing::info!(count, "old runs removed"),
            Err(error) => tracing::error!(error = %error, "could not remove old runs"),
        }
    }

    fn housekeeping(&mut self) {
        let stamp = now();
        if stamp - self.trimmed_at >= DAY {
            self.remove_old_runs(stamp);
        }
        if stamp - self.storage_at >= EVERY_MINUTE {
            self.storage_at = stamp;
            self.prune_reuse(stamp);
            self.storage();
        }
        self.learn_owner();
    }

    fn prune_reuse(&self, stamp: i64) {
        let reuse = &self.env.settings.context.reuse_on_wake;
        if let Err(error) =
            lock(&self.env.shared.store).prune_reuse(reuse.oldest(stamp), reuse.calls)
        {
            tracing::error!(error = %error, "could not remove expired loop reuse data");
        }
    }

    /// Measures storage: past `storage_warn` a `storage` event wakes the loop once, and at the cap
    /// run logs keep only their actions.
    fn storage(&mut self) {
        let usage = script::usage(&self.env);
        let limits = &self.env.settings.limits;
        let of = format!(
            "{} of {}",
            size_text(usage.total),
            size_text(limits.storage)
        );
        if usage.total >= limits.storage {
            if !self.full {
                self.full = true;
                tracing::warn!(
                    total = usage.total,
                    limit = limits.storage,
                    "storage is at its cap: run logs keep only their actions"
                );
                if let Err(error) = lock(&self.env.shared.store).trim_runs() {
                    tracing::error!(error = %error, "could not trim the run logs");
                }
            }
            self.set_trouble(STORAGE_FULL, Some(format!("storage_full: {of}")));
        } else {
            self.full = false;
            self.set_trouble(STORAGE_FULL, None);
        }
        let warn_at = (limits.storage as f64 * limits.storage_warn) as u64;
        if usage.total >= warn_at {
            if !self.warned {
                self.warned = true;
                let event = NewEvent {
                    kind: EventKind::Storage,
                    chat: None,
                    topic: None,
                    thread_seq: None,
                    seq: None,
                    body: json!({
                        "event": "storage",
                        "total": usage.total,
                        "limit": limits.storage,
                        "warn": limits.storage_warn,
                        "runs": usage.runs,
                        "memory": usage.memory,
                        "files": usage.files,
                        "archive": usage.archive,
                        "index": usage.index,
                    }),
                    until: None,
                };
                if let Err(error) = lock(&self.env.shared.store).add_event(&event, now()) {
                    tracing::error!(error = %error, "could not keep the storage event");
                }
            }
            self.set_trouble(STORAGE_WARN, Some(format!("storage_warn: {of}")));
        } else {
            self.warned = false;
            self.set_trouble(STORAGE_WARN, None);
        }
    }

    fn profile(&self, account: Ulid) -> Option<ShownProfile> {
        let shared = &self.env.shared;
        let answer = self.env.runtime.block_on(async {
            tokio::time::timeout(ASK_TIME, shared.command(Command::Profile { account }))
                .await
                .ok()
                .flatten()
        })?;
        for event in answer.event_list {
            if let Event::Profile { profile } = event
                && profile.account == account
            {
                return Some(profile);
            }
        }
        None
    }

    /// Looks up the agent's owner once it is ready, for `OWNER` and the system template.
    fn learn_owner(&self) {
        if !lock(&self.env.owner).is_null() {
            return;
        }
        let account = {
            let view = lock(&self.env.shared.view);
            if !view.ready {
                return;
            }
            view.account
        };
        let Some(account) = account else {
            return;
        };
        let Some(owner) = self.profile(account).and_then(|profile| profile.owner) else {
            return;
        };
        let _ = self.profile(owner);
        let person = lock(&self.env.shared.view).person(owner);
        *lock(&self.env.owner) = person;
    }

    /// Fires every schedule that is due: all of them while idle, and only those that may join while
    /// a run goes on.
    fn fire_due(&mut self, active: Option<&Wake>) {
        let stamp = now();
        let rows = match lock(&self.env.shared.store).schedules() {
            Ok(rows) => rows,
            Err(error) => {
                tracing::error!(error = %error, "could not read the schedules");
                return;
            }
        };
        for row in rows {
            if row.next_at > stamp {
                break;
            }
            if let Some(wake) = active
                && (!row.join
                    || (self.env.settings.context.reuse_on_wake.enabled()
                        && !row.chat_list.iter().all(|chat| {
                            wake.scope.is_some_and(|scope| {
                                scope.chat == *chat
                                    && scope.topic.is_none()
                                    && scope.thread.is_none()
                            })
                        })))
            {
                self.waited.insert(row.id);
                continue;
            }
            let late = stamp - row.next_at;
            let why = if row.next_at < self.started {
                Some("the agent was down")
            } else if self.waited.remove(&row.id) {
                Some("it waited for the loop to end")
            } else {
                None
            };
            let next = script::next_fire(&row, stamp);
            let mut body = script::schedule_value(&row);
            if let Some(object) = body.as_object_mut() {
                object.remove("next_at");
                object.insert("event".to_string(), json!("schedule"));
                object.insert("planned_at".to_string(), json!(time_text(row.next_at)));
                object.insert("fired_at".to_string(), json!(time_text(stamp)));
                if late >= 1_000 {
                    object.insert("late".to_string(), json!(duration_text(late)));
                    object.insert("why".to_string(), json!(why));
                }
            }
            let event = NewEvent {
                kind: EventKind::Schedule,
                chat: None,
                topic: None,
                thread_seq: None,
                seq: None,
                body,
                until: None,
            };
            match lock(&self.env.shared.store).fire(&row, &event, next, stamp) {
                Ok(id) => {
                    tracing::info!(schedule = %row.id, event = %id, late_ms = late, "a schedule fired")
                }
                Err(error) => {
                    tracing::error!(schedule = %row.id, error = %error, "could not fire a schedule")
                }
            }
        }
    }

    /// Sorts what waits by the `[[wake]]` rules, marking what they ignore. While a run goes on,
    /// events deferred with no time stay for the next wake.
    fn sort_waiting(&mut self, active: Option<&Wake>) -> Sorted {
        let idle = active.is_none();
        let scoped = self.env.settings.context.reuse_on_wake.enabled();
        let stamp = now();
        let rows = match lock(&self.env.shared.store).waiting_events(stamp) {
            Ok(rows) => rows,
            Err(error) => {
                tracing::error!(error = %error, "could not read the incoming queue");
                return Sorted::default();
            }
        };
        let mut sorted = Sorted::default();
        let mut ignored = Vec::new();
        self.names_at = None;
        for mut row in rows {
            if !crate::connect::fill_wake(&lock(&self.env.shared.view), &mut row, stamp) {
                let until = row
                    .received_at
                    .saturating_add(crate::connect::WAKE_NAME_WAIT_MS);
                self.names_at = Some(self.names_at.map_or(until, |earlier| earlier.min(until)));
                continue;
            }
            let scope = event_scope(&row);
            if scoped {
                if let Some(wake) = active {
                    let matches = match row.kind {
                        EventKind::Storage => false,
                        EventKind::Schedule => {
                            row.body["join"].as_bool() == Some(true)
                                && row.body["chat_list"].as_array().is_some_and(|chats| {
                                    chats.iter().all(|chat| {
                                        wake.scope.is_some_and(|scope| {
                                            scope.topic.is_none()
                                                && scope.thread.is_none()
                                                && chat.as_str() == Some(&scope.chat.to_string())
                                        })
                                    })
                                })
                        }
                        EventKind::Sent if scope.is_none() => true,
                        _ => scope == wake.scope,
                    };
                    if !matches {
                        continue;
                    }
                } else if !sorted.woken.is_empty() && scope != sorted.scope {
                    continue;
                }
            }
            let wakes = match row.kind {
                EventKind::Schedule | EventKind::Storage => Some(None),
                EventKind::Sent => {
                    sorted.riding.push(row);
                    continue;
                }
                _ if row.deferred && row.until.is_none() => {
                    if idle {
                        sorted.riding.push(row);
                    }
                    continue;
                }
                _ if row.deferred => Some(None),
                _ => self.decide(&row),
            };
            match wakes {
                Some(rule) => {
                    if sorted.woken.is_empty() {
                        sorted.rule = rule;
                        if scoped {
                            sorted.scope = scope;
                        }
                    }
                    sorted.woken.push(row);
                }
                None => ignored.push(row.id),
            }
        }
        if scoped && idle {
            sorted.riding.retain(|row| {
                let scope = event_scope(row);
                scope == sorted.scope || (row.kind == EventKind::Sent && scope.is_none())
            });
        }
        if !ignored.is_empty() {
            tracing::debug!(count = ignored.len(), "events ignored by the wake rules");
            if let Err(error) = lock(&self.env.shared.store).ignore_events(&ignored) {
                tracing::error!(error = %error, "could not mark ignored events");
            }
        }
        sorted
    }

    /// Decides whether to wake and which rule supplies the overrides, if any.
    fn decide(&self, row: &EventRow) -> Option<Option<usize>> {
        let unaddressed = row.kind == EventKind::Message
            && row.body["mentions_me"].as_bool() != Some(true)
            && row.body["replies_to_me"].as_bool() != Some(true)
            && lock(&self.env.shared.view).needs_address(row.chat);
        if self.env.settings.wake.is_empty() {
            return (row.kind == EventKind::Message && !unaddressed).then_some(None);
        }
        for (index, rule) in self.env.settings.wake.iter().enumerate() {
            if !self.conditions(rule, row) {
                continue;
            }
            if let Some(path) = &rule.script {
                match self.wake_script(path, row) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(failure) => {
                        let rule_number = index + 1;
                        tracing::warn!(msg = "Skipped a failing wake rule", rule = rule_number, reason = %failure);
                        if !rule.report_failure {
                            continue;
                        }
                        let (owner, mut chat) = {
                            let view = lock(&self.env.shared.view);
                            let owner = if let Some(account) = view.account
                                && let Some(agent) = view.accounts.get(&account)
                            {
                                agent.owner
                            } else {
                                None
                            };
                            let Some(owner) = owner else {
                                tracing::warn!(
                                    msg = "Could not identify the owner for a wake rule report",
                                    rule = rule_number
                                );
                                continue;
                            };
                            (owner, view.direct_with(owner))
                        };
                        if chat.is_none() {
                            let shared = &self.env.shared;
                            let answer = self.env.runtime.block_on(async {
                                tokio::time::timeout(
                                    ASK_TIME,
                                    shared.command(Command::StartChat { account: owner }),
                                )
                                .await
                            });
                            if let Ok(Some(answer)) = answer
                                && answer.code.is_none()
                            {
                                for event in answer.event_list {
                                    if let Event::Started {
                                        chat: started,
                                        account,
                                    } = event
                                        && account == owner
                                    {
                                        chat = Some(started);
                                        break;
                                    }
                                }
                            }
                        }
                        let Some(chat) = chat else {
                            tracing::warn!(
                                msg = "Could not open the owner's chat for a wake rule report",
                                rule = rule_number
                            );
                            continue;
                        };
                        let command = Command::SendText {
                            chat,
                            text: Hidden(format!("Wake rule {rule_number} failed. {failure}")),
                            reply: None,
                            topic: None,
                            thread: None,
                            mentions: Vec::new(),
                        };
                        self.send_kept(None, chat, command);
                        continue;
                    }
                }
            }
            return (rule.action == "wake" && (!unaddressed || rule.allow_unaddressed))
                .then_some(Some(index));
        }
        None
    }

    /// A rule's script, one more condition. Its failure gives a reason safe to share.
    fn wake_script(&self, path: &std::path::Path, row: &EventRow) -> Result<bool, WakeFailure> {
        let script = match std::fs::read_to_string(path) {
            Ok(script) => script,
            Err(_) => return Err(WakeFailure::Unreadable),
        };
        let mut event = event_json(row, false);
        if let (Some(chat), Some(seq), true) = (row.chat, row.seq, about_message(row.kind)) {
            let topic = match lock(&self.env.shared.view).chats.get(&chat) {
                Some(known) if known.topics_on => Some(row.topic),
                _ => None,
            };
            let context = script::background(
                &self.env,
                (chat, topic, row.thread_seq),
                Some(seq),
                self.env.settings.context_limits.wake_script,
                &HashSet::new(),
                None,
            );
            event["context"] = json!(context);
        }
        script::run_wake(self.env.clone(), &script, &event)
    }

    fn conditions(&self, rule: &WakeRule, row: &EventRow) -> bool {
        let body = &row.body;
        let chat = row.chat.map(|chat| chat.to_string());
        if !listed(&rule.chat, chat.as_deref()) {
            return false;
        }
        if !listed(&rule.chat_type, body["chat_type"].as_str()) {
            return false;
        }
        if !rule.folder.is_empty() {
            let Some(chat) = row.chat else {
                return false;
            };
            let folders = lock(&self.env.shared.view).folders_of(chat);
            let mut wanted = Vec::new();
            for folder in &rule.folder {
                wanted.push(fold_name(folder));
            }
            if !folders
                .iter()
                .any(|folder| wanted.contains(&fold_name(folder)))
            {
                return false;
            }
        }
        let topic = row.topic.map(|topic| topic.to_string());
        if !listed(&rule.topic, topic.as_deref()) {
            return false;
        }
        if let Some(thread) = rule.thread
            && row.thread_seq.is_some() != thread
        {
            return false;
        }
        if !listed(&rule.sender, sender_of(body)) {
            return false;
        }
        if !listed(&rule.content_kind, body["message"]["kind"].as_str()) {
            return false;
        }
        if !listed(&rule.event, Some(row.kind.name())) {
            return false;
        }
        for (wanted, key) in [
            (rule.mentions_me, "mentions_me"),
            (rule.replies_to_me, "replies_to_me"),
        ] {
            if let Some(wanted) = wanted
                && body[key].as_bool().unwrap_or(false) != wanted
            {
                return false;
            }
        }
        true
    }

    /// Waits for an event, the next schedule or deferred event, or a minute.
    fn sleep(&self) {
        let stamp = now();
        let mut until = self.names_at.unwrap_or(stamp + EVERY_MINUTE);
        {
            let store = lock(&self.env.shared.store);
            if let Ok(rows) = store.schedules()
                && let Some(first) = rows.first()
            {
                until = until.min(first.next_at);
            }
            if let Ok(Some(at)) = store.next_deferred_at() {
                until = until.min(at);
            }
        }
        let wait = Duration::from_millis(u64::try_from(until - stamp).unwrap_or(0));
        let shared = &self.env.shared;
        self.env.runtime.block_on(async {
            tokio::select! {
                _ = shared.wake.notified() => {}
                _ = tokio::time::sleep(wait) => {}
            }
        });
    }

    // ---------------------------------------------------------------------------------------------
    // A wake
    // ---------------------------------------------------------------------------------------------

    fn observing<T>(&mut self, run: impl FnOnce(&mut Self) -> T) -> T {
        self.busy(true);
        let result = run(self);
        self.busy(false);
        result
    }

    fn busy(&self, busy: bool) {
        let (applied, ready) = tokio::sync::oneshot::channel();
        if self
            .env
            .shared
            .asks
            .send(Ask::Busy { busy, applied })
            .is_ok()
        {
            let _ = self.env.runtime.block_on(ready);
        }
    }

    fn wake(&mut self, sorted: Sorted) -> anyhow::Result<()> {
        self.set_trouble(STUCK, None);
        let system = self.system_message(sorted.rule, sorted.woken.iter().chain(&sorted.riding))?;
        let prompt_inputs = if sorted.scope.is_some() {
            Some(
                json!({
                    "hints": self.env.settings.prompt.hints,
                    "safety": self.env.settings.prompt.safety,
                    "compact": self.compact_prompt(sorted.rule),
                    "limit": self.limit_prompt(sorted.rule),
                })
                .to_string(),
            )
        } else {
            None
        };
        let stamp = now();
        let saved = match sorted.scope {
            Some(scope) => lock(&self.env.shared.store).latest_loop(scope)?,
            None => None,
        };
        let mut parked = None;
        if let Some(saved) = saved {
            let reuse = &self.env.settings.context.reuse_on_wake;
            if saved.state == RunState::Done
                && !saved.stale
                && saved.model_calls <= reuse.calls
                && saved
                    .answered_at
                    .is_some_and(|at| at >= reuse.oldest(stamp))
                && saved.prompt_inputs == prompt_inputs
                && let Some((wake, _)) = self.restore(&saved)?
                && wake.system == system
            {
                parked = Some(wake);
            }
        }
        let mut wake = match parked {
            Some(wake) => {
                tracing::info!(run = %wake.run, events = sorted.woken.len(), "a saved loop wakes");
                wake
            }
            None => {
                let run = lock(&self.env.shared.store).start_run(
                    stamp,
                    sorted.scope,
                    prompt_inputs.as_deref(),
                );
                match run {
                    Ok(run) => {
                        tracing::info!(run = %run, events = sorted.woken.len(), "a wake starts");
                        Wake::new(run, sorted.scope)
                    }
                    Err(error) => {
                        tracing::error!(error = %error, "could not start a run");
                        std::thread::sleep(Duration::from_secs(1));
                        return Ok(());
                    }
                }
            }
        };
        wake.rule = sorted.rule;
        wake.system = system;
        wake.calls = 0;
        wake.limit_at = None;
        wake.squeezed = false;
        wake.trigger = trigger_of(&sorted.woken);
        let mut events = sorted.woken;
        events.extend(sorted.riding);
        wake.first = Some(events);
        self.steps(&mut wake, None);
        Ok(())
    }

    /// Continues a run a restart cut short, from the phase its last step reached.
    fn resume(&mut self, run: RunRow) {
        match self.restore(&run) {
            Ok(Some((mut wake, last))) => {
                tracing::info!(run = %wake.run, step = last.n, phase = last.phase, "a wake continues after a restart");
                let current = if last.phase < 6 { Some(last) } else { None };
                self.steps(&mut wake, current);
            }
            Ok(None) => {
                // Its first step was never saved, so its events still wait in the queue.
                if let Err(error) =
                    lock(&self.env.shared.store).end_run(run.id, RunState::Failed, now())
                {
                    tracing::error!(run = %run.id, error = %error, "could not end a cut run");
                }
            }
            Err(error) => {
                tracing::error!(run = %run.id, error = %error, "could not read a cut run");
            }
        }
    }

    /// Rebuilds the provider input from the existing log for restart or a new wake.
    fn restore(&self, row: &RunRow) -> Result<Option<(Wake, StepRow)>, crate::store::Error> {
        let run = row.id;
        let steps = lock(&self.env.shared.store).steps(run)?;
        let Some(last) = steps.last().cloned() else {
            return Ok(None);
        };
        let mut wake = Wake::new(run, row.scope);
        for step in &steps {
            let context: Value = serde_json::from_str(&step.context).unwrap_or(Value::Null);
            if context["reset"].as_bool() == Some(true) {
                wake.messages.clear();
                wake.tool_steps.clear();
                wake.shown.clear();
                if let Some(tool_steps) = context.get("tool_steps") {
                    wake.tool_steps =
                        serde_json::from_value(tool_steps.clone()).unwrap_or_default();
                }
            }
            if context["wake"].as_bool() == Some(true) {
                wake.calls = 0;
                wake.limit_at = None;
                wake.squeezed = false;
                wake.trigger = None;
            }
            if let Some(rule) = context.get("rule") {
                wake.rule = rule.as_u64().and_then(|rule| usize::try_from(rule).ok());
            }
            if let Some(trigger) = context.get("trigger")
                && !trigger.is_null()
            {
                wake.trigger = Some(trigger.clone());
            }
            for message in context["messages"].as_array().cloned().unwrap_or_default() {
                if message["role"] == "system" {
                    wake.system = message.clone();
                }
                wake.messages.push(message);
            }
            for pair in context["shown"].as_array().cloned().unwrap_or_default() {
                let chat = pair[0].as_str().and_then(|text| Ulid::parse(text).ok());
                if let (Some(chat), Some(seq)) = (chat, pair[1].as_u64()) {
                    wake.shown.insert((chat, seq));
                }
            }
            if let Some(groups) = context["groups"].as_object() {
                for (name, ids) in groups {
                    let mut list = Vec::new();
                    for id in ids.as_array().cloned().unwrap_or_default() {
                        if let Some(id) = id.as_str().and_then(|text| Ulid::parse(text).ok()) {
                            list.push(id);
                        }
                    }
                    let number = name.trim_start_matches('g').parse().unwrap_or(0);
                    wake.next_group = wake.next_group.max(number);
                    wake.groups.insert(name.clone(), list);
                }
            }
            if context["limit"].as_bool() == Some(true) {
                wake.limit_at = Some(wake.calls);
            }
            if context["squeezed"].as_bool() == Some(true) {
                wake.squeezed = true;
            }
            wake.step = step.n;
            let answer = step
                .answer
                .as_deref()
                .and_then(|answer| serde_json::from_str::<Value>(answer).ok());
            if step.phase >= 3
                && let Some(message) = answer
            {
                wake.messages.push(message.clone());
                let reply = Reply::of(message, None, None);
                if step.phase == 6 && !reply.tool_call_list.is_empty() {
                    self.answer_tools(&mut wake, step.n, &reply, step.cut);
                    wake.calls += 1;
                }
            }
        }
        Ok(Some((wake, last)))
    }

    /// Steps until the wake ends: each an LLM call, then its script.
    fn steps(&mut self, wake: &mut Wake, mut current: Option<StepRow>) {
        loop {
            let mut row = match current.take() {
                Some(row) => row,
                None => match self.next_step(wake) {
                    Some(row) => row,
                    None => return,
                },
            };
            if row.phase <= 2 && !self.call(wake, &mut row) {
                self.end(wake, RunState::Limit, Some("could not compact".to_string()));
                return;
            }
            let message = row
                .answer
                .as_deref()
                .and_then(|answer| serde_json::from_str::<Value>(answer).ok())
                .unwrap_or(Value::Null);
            let reply = Reply::of(message, row.tokens_in, row.tokens_out);
            if row.phase == 3 {
                if reply.tool_call_list.is_empty() {
                    self.finish(wake, &row, &reply);
                    return;
                }
                self.run_script(wake, &mut row, &reply);
            } else if row.phase < 6 {
                self.cut(wake, &mut row, &reply);
            }
            wake.calls += 1;
        }
    }

    fn put(&self, wake: &Wake, row: &StepRow) {
        if let Err(error) = lock(&self.env.shared.store).put_step(wake.run, row) {
            tracing::error!(run = %wake.run, step = row.n, error = %error, "could not save a step");
        }
    }

    /// Phase 1: the next step's input, with the events that arrived since, saved.
    fn next_step(&mut self, wake: &mut Wake) -> Option<StepRow> {
        if let Some(at) = wake.limit_at
            && wake.calls > at
        {
            let limit = self.env.settings.limits.tool_calls;
            self.end(
                wake,
                RunState::Limit,
                Some(format!("reached its limit of {limit} tool calls")),
            );
            return None;
        }
        self.housekeeping();
        wake.step += 1;
        let mut new = Vec::new();
        let mut context = json!({});
        let first = wake.first.take();
        if wake.messages.is_empty() {
            new.push(wake.system.clone());
            context["reset"] = json!(true);
        }
        if first.is_some() {
            context["wake"] = json!(true);
            context["rule"] = json!(wake.rule);
            context["trigger"] = wake.trigger.clone().unwrap_or(Value::Null);
        }
        let (events, first) = match first {
            Some(events) => (events, true),
            None => {
                self.fire_due(Some(wake));
                let sorted = self.sort_waiting(Some(wake));
                let mut list = sorted.woken;
                list.extend(sorted.riding);
                (list, false)
            }
        };
        let mut event_ids = Vec::new();
        let mut shown_messages = Vec::new();
        if !events.is_empty() {
            let Input {
                text,
                ids,
                shown,
                groups,
            } = self.build_input(wake, &events, first);
            new.push(user(text));
            context["shown"] = json!(
                shown
                    .iter()
                    .map(|(chat, seq)| (chat.to_string(), seq))
                    .collect::<Vec<_>>()
            );
            context["groups"] = Value::Object(groups);
            event_ids = ids;
            shown_messages = shown;
        }
        if !wake.attach.is_empty() {
            let mut parts = vec![json!({"type": "text", "text": "Images llm.attach added:"})];
            for path in wake.attach.drain(..) {
                parts.push(json!({"type": "keryx_attach", "path": path.to_string_lossy()}));
            }
            new.push(json!({"role": "user", "content": parts}));
        }
        let limit = self.env.settings.limits.tool_calls;
        if wake.limit_at.is_none() && wake.calls >= limit {
            wake.limit_at = Some(wake.calls);
            new.push(user(self.limit_prompt(wake.rule)));
            context["limit"] = json!(true);
        }
        wake.messages.extend(new.iter().cloned());
        context["messages"] = json!(new);
        let mut row = StepRow {
            n: wake.step,
            phase: 1,
            context: context.to_string(),
            ..StepRow::default()
        };
        let checkpoint =
            lock(&self.env.shared.store).save_input(wake.run, &row, &event_ids, &shown_messages);
        match checkpoint {
            Ok(true) => {}
            Ok(false) => return None,
            Err(error) => {
                tracing::error!(run = %wake.run, step = row.n, error = %error, "could not save the input and its events");
                self.end(wake, RunState::Failed, None);
                return None;
            }
        }
        if size(&wake.messages) > self.max(wake) && !self.compact(wake, &mut row) {
            self.end(wake, RunState::Limit, Some("could not compact".to_string()));
            return None;
        }
        Some(row)
    }

    /// The input as the provider takes it: `llm.attach`'s images read in as data URLs.
    fn expand(&self, messages: &[Value]) -> Vec<Value> {
        let mut list = Vec::new();
        for message in messages {
            let Some(parts) = message["content"].as_array() else {
                list.push(message.clone());
                continue;
            };
            let mut expanded = Vec::new();
            for part in parts {
                if part["type"] != "keryx_attach" {
                    expanded.push(part.clone());
                    continue;
                }
                let path = part["path"].as_str().unwrap_or_default();
                let mime = match path
                    .rsplit_once('.')
                    .map(|(_, extension)| extension.to_lowercase())
                {
                    Some(extension) if extension == "png" => "image/png",
                    Some(extension) if extension == "gif" => "image/gif",
                    Some(extension) if extension == "webp" => "image/webp",
                    _ => "image/jpeg",
                };
                match std::fs::read(path) {
                    Ok(bytes) => expanded.push(json!({
                        "type": "image_url",
                        "image_url": {"url": format!("data:{mime};base64,{}", Base64::encode_string(&bytes))},
                    })),
                    Err(_) => expanded.push(json!({
                        "type": "text",
                        "text": "[an attached image could not be read]",
                    })),
                }
            }
            let mut message = message.clone();
            message["content"] = json!(expanded);
            list.push(message);
        }
        list
    }

    /// One LLM call, backing off forever, with failures shown as trouble.
    fn ask_llm(&self, messages: &[Value], tools: &[Value]) -> Result<Reply, llm::Error> {
        let input = self.expand(messages);
        let first_failure = Cell::new(None);
        let trouble = &self.trouble;
        self.env.runtime.block_on(self.llm.call_until(
            &input,
            tools,
            |error, _, _| {
                let stamp = now();
                let since = first_failure.get().unwrap_or(stamp);
                first_failure.set(Some(since));
                let minutes = (stamp - since) / 60_000;
                lock(trouble).set(
                    LLM_FAILING,
                    Some(format!("llm_failing: {} since {minutes}m", error.detail())),
                );
            },
            || lock(trouble).set(LLM_FAILING, None),
        ))
    }

    /// Phases 2 and 3: the call, then its answer, saved. False when the input can neither be sent
    /// nor compacted.
    fn call(&mut self, wake: &mut Wake, row: &mut StepRow) -> bool {
        loop {
            row.phase = 2;
            row.sent_at = Some(now());
            self.put(wake, row);
            let tools = [script::tool()];
            match self.ask_llm(&wake.messages, &tools) {
                Ok(reply) => {
                    row.phase = 3;
                    row.answer = Some(reply.message.to_string());
                    row.tokens_in = reply.tokens_in;
                    row.tokens_out = reply.tokens_out;
                    if let Some(call) = reply.tool_call_list.first()
                        && let Ok(arguments) = serde_json::from_str::<Value>(&call.arguments)
                    {
                        row.script = arguments["script"].as_str().map(str::to_string);
                        if !arguments["intention_list"].is_null() {
                            row.intention_list = Some(arguments["intention_list"].to_string());
                        }
                    }
                    if !self.save_model_answer(wake, row, &reply) {
                        return false;
                    }
                    tracing::info!(
                        run = %wake.run,
                        step = row.n,
                        tokens_in = reply.tokens_in,
                        tokens_out = reply.tokens_out,
                        tool_calls = reply.tool_call_list.len(),
                        "the model answered"
                    );
                    wake.messages.push(reply.message);
                    return true;
                }
                Err(llm::Error::ContextLength) => {
                    if !self.compact(wake, row) {
                        return false;
                    }
                }
                Err(error) => {
                    tracing::error!(run = %wake.run, error = %error.detail(), "the LLM call gave up");
                    return false;
                }
            }
        }
    }

    /// Accounts for a successful reply, whether it was for a step or for compaction.
    fn save_model_answer(&self, wake: &Wake, row: &StepRow, reply: &Reply) -> bool {
        let result = lock(&self.env.shared.store).save_model_answer(
            wake.run,
            row,
            now(),
            (reply.tokens_in, reply.tokens_out),
        );
        if let Err(error) = result {
            tracing::error!(run = %wake.run, step = row.n, error = %error, "could not save the model answer");
            return false;
        }
        true
    }

    /// Phases 4 to 6: the step's intentions go out as activity messages, then its script runs.
    fn run_script(&mut self, wake: &mut Wake, row: &mut StepRow, reply: &Reply) {
        let Some(call) = reply.tool_call_list.first() else {
            return;
        };
        match parse_call(call) {
            Err(problem) => {
                self.note_output(wake, row.n, format!("error: {problem}"));
                row.phase = 6;
                row.ended_at = Some(now());
                self.put(wake, row);
            }
            Ok((script, intentions)) => {
                for (text, audience) in &intentions {
                    for (chat, topic, thread) in audience {
                        let command = Command::SendActivity {
                            chat: *chat,
                            text: text.clone(),
                            topic: *topic,
                            thread: *thread,
                        };
                        self.send_kept(Some((wake.run, row.n)), *chat, command);
                    }
                }
                row.phase = 4;
                row.started_at = Some(now());
                self.put(wake, row);
                let mode = Mode::Step {
                    run: wake.run,
                    step: row.n,
                    groups: wake.groups.clone(),
                    source: wake.source(),
                    first_n: 0,
                };
                let outcome = script::run_step(self.env.clone(), mode, &script);
                if let Some(error) = &outcome.error {
                    self.note_output(wake, row.n, format!("error: {error}"));
                }
                wake.attach.extend(outcome.attach_list);
                row.phase = 6;
                row.ended_at = Some(now());
                self.put(wake, row);
                tracing::info!(
                    run = %wake.run,
                    step = row.n,
                    actions = outcome.action_list.len(),
                    failed = outcome.error.is_some(),
                    "a script ran"
                );
            }
        }
        self.answer_tools(wake, row.n, reply, false);
    }

    /// A line of a step's output written by the loop, such as a script's error, after what the
    /// script saved.
    fn note_output(&self, wake: &Wake, step: u64, body: String) {
        let store = lock(&self.env.shared.store);
        let n = match store.outputs(wake.run, step) {
            Ok(outputs) => outputs.last().map(|output| output.n + 1).unwrap_or(0),
            Err(_) => 0,
        };
        let row = OutputRow {
            n,
            action: false,
            body,
            at: now(),
        };
        if let Err(error) = store.add_output(wake.run, step, &row) {
            tracing::error!(run = %wake.run, step, error = %error, "could not save a step's output");
        }
    }

    /// A script a restart cut at phase 4 or 5 is never run again: its saved output stands.
    fn cut(&mut self, wake: &mut Wake, row: &mut StepRow, reply: &Reply) {
        row.cut = true;
        row.phase = 6;
        row.ended_at = Some(now());
        self.put(wake, row);
        self.answer_tools(wake, row.n, reply, true);
    }

    /// The tool messages answering a step's calls: the first ran, and any more were not.
    fn answer_tools(&self, wake: &mut Wake, step: u64, reply: &Reply, cut: bool) {
        let outputs = lock(&self.env.shared.store)
            .outputs(wake.run, step)
            .unwrap_or_default();
        let text = tool_text(&outputs, cut, false);
        for (at, call) in reply.tool_call_list.iter().enumerate() {
            let content = if at == 0 {
                wake.tool_steps.push_back((wake.messages.len(), step));
                text.clone()
            } else {
                "Not run: one tool call per answer. Call it again.".to_string()
            };
            wake.messages.push(json!({
                "role": "tool",
                "tool_call_id": call.id,
                "content": content,
            }));
        }
    }

    /// The model answered in text: the wake ends, sending it to the trigger when `send_final` says.
    fn finish(&mut self, wake: &mut Wake, row: &StepRow, reply: &Reply) {
        let text = reply
            .content
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty());
        if self.send_final(wake)
            && let Some(text) = text
            && let Some((chat, _, seq)) = wake.source()
        {
            let trigger = wake.trigger.clone().unwrap_or(Value::Null);
            let command = Command::SendText {
                chat,
                text: Hidden(text.to_string()),
                reply: seq.map(Pointer::Seq),
                topic: trigger["topic"]
                    .as_str()
                    .and_then(|topic| Ulid::parse(topic).ok()),
                thread: trigger["thread"].as_u64(),
                mentions: Vec::new(),
            };
            self.send_kept(Some((wake.run, row.n)), chat, command);
        }
        if wake.limit_at.is_some() {
            let limit = self.env.settings.limits.tool_calls;
            self.end(
                wake,
                RunState::Limit,
                Some(format!("reached its limit of {limit} tool calls")),
            );
        } else {
            self.end(wake, RunState::Done, None);
        }
    }

    fn end(&mut self, wake: &Wake, state: RunState, stuck: Option<String>) {
        if let Err(error) = lock(&self.env.shared.store).end_run(wake.run, state, now()) {
            tracing::error!(run = %wake.run, error = %error, "could not end a run");
        }
        tracing::info!(
            run = %wake.run,
            state = state.name(),
            steps = wake.step,
            tool_calls = wake.calls,
            "a wake ended"
        );
        if let Some(reason) = stuck {
            self.set_trouble(STUCK, Some(format!("stuck: {reason}")));
        }
    }

    /// A write the loop makes itself, kept in the outgoing queue so a restart can recover it.
    fn send_kept(&self, source: Option<(Ulid, u64)>, chat: Ulid, command: Command) {
        let id = new_id();
        let (run, step) = match source {
            Some((run, step)) => (Some(run), Some(step)),
            None => (None, None),
        };
        let row = OutgoingRow {
            id,
            run,
            step,
            n: None,
            chat: Some(chat),
            command: serde_json::to_value(&command).unwrap_or(Value::Null),
            new_ids: Vec::new(),
            client_at: now(),
            state: OutgoingState::Queued,
            seq: None,
            code: None,
        };
        if let Err(error) = lock(&self.env.shared.store).add_outgoing(&row, now()) {
            tracing::error!(error = %error, "could not keep a write in the outgoing queue");
            return;
        }
        let (reply, answer) = oneshot::channel();
        let ask = Ask::Command {
            command: Box::new(command),
            reply: Some(reply),
            outgoing: Some(id),
            new_ids: Vec::new(),
        };
        if self.env.shared.asks.send(ask).is_ok() {
            self.env.runtime.spawn(async move {
                let _ = answer.await;
            });
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Compaction
    // ---------------------------------------------------------------------------------------------

    /// Compacts the input with the compaction prompt. If the summary still does not fit, the oldest
    /// steps' printed output goes, keeping their actions; if even that does not fit, the wake ends
    /// through the limit prompt. False once that last way has failed too.
    fn compact(&mut self, wake: &mut Wake, row: &mut StepRow) -> bool {
        if wake.squeezed {
            return false;
        }
        let max = self.max(wake);
        tracing::info!(run = %wake.run, step = row.n, bytes = size(&wake.messages), "compacting");
        let mut input = wake.messages.clone();
        let mut pending = wake.tool_steps.clone();
        input.push(user(self.compact_prompt(wake.rule)));
        let summary = loop {
            match self.ask_llm(&input, &[]) {
                Ok(reply) => {
                    if !self.save_model_answer(wake, row, &reply) {
                        return false;
                    }
                    break reply.content.unwrap_or_default();
                }
                Err(llm::Error::ContextLength) => {
                    if !self.trim_one(wake.run, &mut input, &mut pending) {
                        break String::new();
                    }
                }
                Err(_) => break String::new(),
            }
        };
        let summary = summary.trim().to_string();
        if !summary.is_empty() {
            let compacted = vec![wake.system.clone(), user(format!("{COMPACTED}{summary}"))];
            if size(&compacted) <= max {
                self.reset(wake, row, compacted, VecDeque::new(), false);
                return true;
            }
        }
        let mut messages = wake.messages.clone();
        let mut pending = wake.tool_steps.clone();
        while size(&messages) > max {
            if !self.trim_one(wake.run, &mut messages, &mut pending) {
                break;
            }
        }
        if size(&messages) <= max {
            tracing::info!(run = %wake.run, "compacted by dropping old steps' printed output");
            self.reset(wake, row, messages, pending, false);
            return true;
        }
        tracing::warn!(run = %wake.run, "could not compact: the wake ends through the limit prompt");
        wake.squeezed = true;
        wake.limit_at = Some(wake.calls);
        let mut note = summary;
        let room = usize::try_from(max / 2).unwrap_or(usize::MAX);
        if note.len() > room {
            let mut end = room;
            while end > 0 && !note.is_char_boundary(end) {
                end -= 1;
            }
            note.truncate(end);
        }
        if note.is_empty() {
            note =
                "This wake's input no longer fits the model's context and could not be compacted."
                    .to_string();
        }
        let squeezed = vec![
            wake.system.clone(),
            user(format!("{COMPACTED}{note}")),
            user(self.limit_prompt(wake.rule)),
        ];
        self.reset(wake, row, squeezed, VecDeque::new(), true);
        true
    }

    /// Replaces the oldest untrimmed step's printed output with a note, keeping its actions.
    fn trim_one(
        &self,
        run: Ulid,
        messages: &mut [Value],
        pending: &mut VecDeque<(usize, u64)>,
    ) -> bool {
        let Some((at, step)) = pending.pop_front() else {
            return false;
        };
        let outputs = lock(&self.env.shared.store)
            .outputs(run, step)
            .unwrap_or_default();
        if let Some(message) = messages.get_mut(at) {
            message["content"] = json!(tool_text(&outputs, false, true));
        }
        true
    }

    /// Replaces the input, saved on the step so a restart starts from it.
    fn reset(
        &self,
        wake: &mut Wake,
        row: &mut StepRow,
        messages: Vec<Value>,
        tool_steps: VecDeque<(usize, u64)>,
        limit: bool,
    ) {
        let kept_context = !tool_steps.is_empty();
        wake.messages = messages;
        wake.tool_steps = tool_steps;
        if !kept_context {
            wake.shown.clear();
        }
        let mut context: Value = serde_json::from_str(&row.context).unwrap_or(json!({}));
        context["reset"] = json!(true);
        context["messages"] = json!(wake.messages);
        context["tool_steps"] = json!(wake.tool_steps);
        context["shown"] = json!(
            wake.shown
                .iter()
                .map(|(chat, seq)| (chat.to_string(), seq))
                .collect::<Vec<_>>()
        );
        if limit {
            context["limit"] = json!(true);
            context["squeezed"] = json!(true);
        }
        row.context = context.to_string();
        self.put(wake, row);
    }

    // ---------------------------------------------------------------------------------------------
    // The input
    // ---------------------------------------------------------------------------------------------

    /// Renders the selected first section, then adds the fixed guide and the skill list.
    fn system_message<'a>(
        &self,
        rule: Option<usize>,
        events: impl Iterator<Item = &'a EventRow>,
    ) -> anyhow::Result<Value> {
        let settings = &self.env.settings;
        let override_key = rule
            .filter(|index| {
                settings
                    .wake
                    .get(*index)
                    .and_then(|rule| rule.prompt.as_ref())
                    .is_some_and(|prompt| prompt.system.is_some())
            })
            .map(wake_system_key);
        let mut name = DEFAULT_SYSTEM_KEY;
        if settings.prompt.system.is_some() {
            name = SYSTEM_KEY;
        }
        if let Some(key) = &override_key {
            name = key;
        }
        let template = settings.system_templates.get_template(name)?;
        let mut chats = Vec::new();
        for row in events {
            if let Some(chat) = row.chat
                && !chats.contains(&chat)
                && lock(&self.env.shared.view).chats.contains_key(&chat)
            {
                chats.push(chat);
            }
        }
        let stamp = now();
        let reuse_on_wake = settings.context.reuse_on_wake.enabled();
        let context = PromptContext {
            me: prompt_person(self.env.me()),
            owner: prompt_person(lock(&self.env.owner).clone()),
            nickname_list: &settings.nickname_list,
            secret_name_list: settings.secrets.keys().map(String::as_str).collect(),
            now_utc: time_text(stamp),
            now_local: local_text(stamp, &settings.timezone),
            timezone: &settings.timezone,
            memory_list: if reuse_on_wake {
                Vec::new()
            } else {
                self.memory_hints(&chats)
            },
            reuse_on_wake,
            stt_configured: settings.voice.stt_configured(),
            tts_configured: settings.voice.tts_configured(),
            stt_measure: settings.voice.stt_measure,
            tts_measure: settings.voice.tts_measure,
            hints: &settings.prompt.hints,
            safety: settings.prompt.safety.as_deref().unwrap_or_default(),
        };
        let mut text = template.render(Serde(context)).map_err(|error| {
            anyhow::anyhow!(
                "Could not render {} at line {}: {}",
                template.name(),
                error.line().unwrap_or(1),
                error.kind()
            )
        })?;
        text.truncate(text.trim_end().len());
        if !text.is_empty() {
            text.push_str("\n\n---\n\n");
        }
        text.push_str(&script::guide(&settings.voice));
        text.push_str("\n---\n\n# Available skills to read via `skills.read(name)`\n\n");
        let mut skill_list = BTreeMap::new();
        if let Some(skills) = &settings.skills {
            for skill in script::skills_in(&skills.directory) {
                skill_list.entry(skill.name).or_insert(skill.description);
            }
        }
        if skill_list.is_empty() {
            text.push_str("(none)\n");
        }
        for (name, description) in skill_list {
            text.push_str(&format!("- **{name}**: {description}\n"));
        }
        Ok(json!({"role": "system", "content": text}))
    }

    /// The global memory and each chat shown, with counts and common words for the template.
    fn memory_hints(&self, chats: &[Ulid]) -> Vec<PromptMemory> {
        let words = usize::try_from(self.env.settings.memory.hint_words).unwrap_or(0);
        let every = u32::try_from(self.env.settings.limits.memory_notes).unwrap_or(u32::MAX);
        let mut memory_list = Vec::new();
        for chat in std::iter::once(None).chain(chats.iter().copied().map(Some)) {
            let chat_name = chat.and_then(|chat| lock(&self.env.shared.view).chat_name(chat));
            let notes = lock(&self.env.shared.store)
                .notes(chat, every, 0)
                .unwrap_or_default();
            let note_count = notes.len();
            let word_list = if words == 0 || notes.is_empty() {
                Vec::new()
            } else {
                let texts: Vec<String> = notes.into_iter().map(|note| note.text).collect();
                Index::common_words(&texts, words)
            };
            memory_list.push(PromptMemory {
                chat: chat.map(|chat| chat.to_string()),
                chat_name,
                note_count,
                word_list,
            });
        }
        memory_list
    }

    /// Events as the model reads them, grouped by chat, then topic, then thread, each group with
    /// its chat's nearby messages not yet shown. Answers the text, the events' ids, the messages
    /// newly shown and the groups, and sends `seen` up to each group's newest message.
    fn build_input(&self, wake: &mut Wake, events: &[EventRow], first: bool) -> Input {
        type Key = (Option<Ulid>, Option<Ulid>, Option<u64>);
        let context = &self.env.settings.context;
        let mut budget = ContextBudget {
            count: context.around,
            bytes: context.around_bytes,
        };
        if let Some(rule) = self.rule(wake)
            && let Some(over) = &rule.context
        {
            budget.count = over.around.unwrap_or(budget.count);
            budget.bytes = over.around_bytes.unwrap_or(budget.bytes);
        }
        let mut keys: Vec<Key> = Vec::new();
        let mut members: HashMap<Key, Vec<&EventRow>> = HashMap::new();
        let mut shown = Vec::new();
        for row in events {
            let key = match row.kind {
                EventKind::Schedule | EventKind::Storage | EventKind::Sent => (None, None, None),
                EventKind::Invitation | EventKind::JoinRequest => (row.chat, None, None),
                _ => (row.chat, row.topic, row.thread_seq),
            };
            if !members.contains_key(&key) {
                keys.push(key);
            }
            members.entry(key).or_default().push(row);
            if about_message(row.kind)
                && let (Some(chat), Some(seq)) = (row.chat, row.seq)
            {
                if wake.shown.insert((chat, seq)) {
                    shown.push((chat, seq));
                }
                if row.kind == EventKind::Edit
                    && let Some(target) = row.body["target"].as_u64()
                    && wake.shown.insert((chat, target))
                {
                    shown.push((chat, target));
                }
            }
        }
        let mut group_list = Vec::new();
        let mut ids = Vec::new();
        let mut groups = Map::new();
        for key in keys {
            let mut rows = members.remove(&key).unwrap_or_default();
            rows.sort_by_key(|row| (row.received_at, row.id));
            wake.next_group += 1;
            let name = format!("g{}", wake.next_group);
            let mut group = json!({"group": name});
            let mut newest = None;
            let mut targets = Vec::new();
            for row in &rows {
                if about_message(row.kind)
                    && let Some(seq) = row.seq
                {
                    newest = newest.max(Some(seq));
                    let message = &row.body["message"];
                    let reference = match row.kind {
                        EventKind::Answer => &message["answer"]["question"],
                        EventKind::Ack => &message["ack"]["suggestion"],
                        EventKind::Reaction => &message["on"],
                        _ => &message["reply"],
                    };
                    if let Some(seq) = reference.as_u64() {
                        targets.push(seq);
                    }
                }
            }
            if let (Some(chat), topic, thread) = key {
                let first_body = &rows[0].body;
                group["chat"] = json!(chat.to_string());
                group["chat_type"] = first_body["chat_type"].clone();
                group["chat_name"] = first_body["chat_name"].clone();
                let (in_chat, starting, topics_on, topic_name) = {
                    let view = lock(&self.env.shared.view);
                    match view.chats.get(&chat) {
                        Some(known) => (
                            true,
                            false,
                            known.topics_on,
                            topic.and_then(|topic| {
                                known
                                    .topic_list
                                    .iter()
                                    .find(|item| item.id == topic)
                                    .map(|item| item.name.clone())
                            }),
                        ),
                        None => (false, !view.ready, topic.is_some(), None),
                    }
                };
                if let Some(topic) = topic {
                    group["topic"] = json!(topic.to_string());
                    group["topic_name"] = json!(topic_name);
                }
                if let Some(thread) = thread {
                    group["thread"] = json!(thread);
                }
                targets.reverse();
                if (in_chat || (starting && !targets.is_empty()))
                    && let Some(newest) = newest
                {
                    let filter = if topics_on { Some(topic) } else { None };
                    let kept = script::background(
                        &self.env,
                        (chat, filter, thread),
                        Some(newest),
                        budget,
                        &wake.shown,
                        Some(&targets),
                    );
                    for message in &kept {
                        if let Some(seq) = message["seq"].as_u64()
                            && wake.shown.insert((chat, seq))
                        {
                            shown.push((chat, seq));
                        }
                    }
                    group["context"] = json!(kept);
                    if first
                        && wake.step > 1
                        && in_chat
                        && let Some(scope) = wake.scope
                        && (Some(scope.chat), scope.topic, scope.thread) == key
                    {
                        let gap = lock(&self.env.shared.store)
                            .history_gap(wake.run, scope, newest, &shown);
                        match gap {
                            Ok(Some((after, count))) => {
                                group["history_gap"] = json!({
                                    "missing_messages": format!("~{count}"),
                                    "after": after,
                                    "before": newest,
                                });
                            }
                            Ok(None) => {}
                            Err(error) => {
                                tracing::warn!(run = %wake.run, error = %error, "could not estimate the history gap")
                            }
                        }
                    }
                }
                if in_chat && let Some(newest) = newest {
                    let seen = Command::Seen {
                        chat,
                        up_to_seq: newest,
                        topic,
                        thread,
                    };
                    let _ = self.env.shared.asks.send(Ask::Command {
                        command: Box::new(seen),
                        reply: None,
                        outgoing: None,
                        new_ids: Vec::new(),
                    });
                }
            }
            let mut event_list = Vec::new();
            let mut group_ids = Vec::new();
            for row in &rows {
                let mut value = event_json(row, key.0.is_some());
                if row.kind == EventKind::Schedule {
                    let mut chat_context = Vec::new();
                    for item in row.body["chat_list"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                    {
                        let Some(chat) = item.as_str().and_then(|text| Ulid::parse(text).ok())
                        else {
                            continue;
                        };
                        let kept = script::background(
                            &self.env,
                            (chat, None, None),
                            None,
                            self.env.settings.context_limits.schedule,
                            &wake.shown,
                            Some(&[]),
                        );
                        for message in &kept {
                            if let Some(seq) = message["seq"].as_u64()
                                && wake.shown.insert((chat, seq))
                            {
                                shown.push((chat, seq));
                            }
                        }
                        let name = lock(&self.env.shared.view).chat_name(chat);
                        chat_context.push(json!({
                            "chat": chat.to_string(),
                            "chat_name": name,
                            "message_list": kept,
                        }));
                    }
                    value["chat_context"] = json!(chat_context);
                }
                event_list.push(value);
                ids.push(row.id);
                group_ids.push(row.id);
            }
            group["event_list"] = json!(event_list);
            let mut id_list = Vec::new();
            for id in &group_ids {
                id_list.push(json!(id.to_string()));
            }
            groups.insert(name.clone(), json!(id_list));
            wake.groups.insert(name, group_ids);
            group_list.push(group);
        }
        let mut body = json!({"group_list": group_list});
        if first && context.reuse_on_wake.enabled() {
            let stamp = now();
            let settings = &self.env.settings;
            let mut chats = Vec::new();
            for event in events {
                if let Some(chat) = event.chat
                    && !chats.contains(&chat)
                {
                    chats.push(chat);
                }
            }
            body["wake"] = json!({
                "now_local": local_text(stamp, &settings.timezone),
                "now_utc": time_text(stamp),
                "timezone": settings.timezone,
                "memory_list": self.memory_hints(&chats),
            });
        }
        Input {
            text: format!("Events:\n{body}"),
            ids,
            shown,
            groups,
        }
    }
}
