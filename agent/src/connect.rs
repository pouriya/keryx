//! The socket, driving core, both queues, presence, and snapshot and archive saves.
//!
//! One task owns core's [`Client`] and does what its outputs ask: the WebSocket through
//! tokio-tungstenite, REST through reqwest, the snapshot and the archive in `agent.db`. Everything
//! core shows goes into [`View`], which scripts read, and what may wake the loop goes into the
//! incoming queue. Scripts and the loop ask through [`Ask`]: a command is tagged, so its caller
//! learns when the server took it or why it refused. See agent/AGENTS.md.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use keryx_core::client::{
    Attachment, Auth, Client, Command, Event, EventStoreRequest, EventStoreResult,
    FileStoreRequest, FileStoreResult, Folder, Hit, Input, OutboxStatus, Output, Platform, Problem,
    Secret, Shown, ShownChatProfile, ShownTopicProfile, StorageError, StorageScope, TransferStatus,
};
use keryx_core::graph::Graph;
use keryx_core::protocol::{
    Bytes, ChatItem, ChatOptions, ChatRole, ChatType, ContentKind, FindableItem, InvitationShown,
    LineAction, MemberItem, MessageFrame, RequestItem, RequestState, StickerPack, TopicName,
    TopicOptionsBody,
};
use keryx_core::ulid::Ulid;
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;

use crate::index::{Covered, DocKind, Document, Index};
use crate::store::{EventKind, EventRow, NewEvent, OutgoingRow, OutgoingState, Rows, Store};

/// How long an idle loop waits for core's timer before looking again.
const IDLE: Duration = Duration::from_secs(3600);

/// The index commits at most this often while messages are being indexed.
const COMMIT_EVERY: Duration = Duration::from_secs(1);

/// Rows one reindexing page opens at a time.
const REINDEX_PAGE: u32 = 200;

/// Locks a mutex, taking it back from a panicked holder: the state behind it is plain data, and
/// a script's panic must not stop the agent.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// The time now, as unix milliseconds.
pub fn now() -> i64 {
    Ulid::now()
}

/// A new id.
pub fn new_id() -> Ulid {
    match Ulid::new() {
        Ok(id) => id,
        Err(_) => Ulid::from_bytes([0; 16]),
    }
}

/// TLS on ring with Mozilla's roots compiled in, for the keryx socket, REST and HTTP alike, or with
/// no check at all for a script's `insecure=True`.
pub fn tls_config(insecure: bool) -> Arc<rustls::ClientConfig> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = match rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
    {
        Ok(builder) => builder,
        Err(_) => rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap_or_else(|_| unreachable_tls()),
    };
    let config = if insecure {
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(NoCheck(provider)))
            .with_no_client_auth()
    } else {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        builder.with_root_certificates(roots).with_no_client_auth()
    };
    Arc::new(config)
}

/// ring always offers TLS 1.3, so building its config cannot fail.
fn unreachable_tls() -> rustls::ConfigBuilder<rustls::ClientConfig, rustls::WantsVerifier> {
    panic!("ring offers no TLS version")
}

/// A reqwest client on [`tls_config`], with no proxy from the environment, as nothing in agent.toml
/// names one.
pub fn http_client(insecure: bool, timeout: Duration) -> reqwest::Client {
    let config = tls_config(insecure);
    let built = reqwest::Client::builder()
        .tls_backend_preconfigured(Arc::unwrap_or_clone(config))
        .no_proxy()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::limited(5))
        .build();
    match built {
        Ok(client) => client,
        Err(_) => reqwest::Client::new(),
    }
}

/// Accepts any certificate, for `insecure=True`. Signatures are still checked, so the connection
/// is at least to whoever holds the key it shows.
#[derive(Debug)]
struct NoCheck(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for NoCheck {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// One of the agent's own accounts, or anyone it has met.
#[derive(Debug, Clone, Default)]
pub struct AccountView {
    pub username: Option<String>,
    pub display_name: Option<String>,
    pub bio: Option<String>,
    pub link_list: Vec<(String, String)>,
    pub agent: bool,
    pub owner: Option<Ulid>,
    pub presence: Option<String>,
}

/// One chat, as far as core has shown it.
#[derive(Debug, Clone)]
pub struct ChatView {
    pub item: ChatItem,
    pub profile: Option<ShownChatProfile>,
    pub options: Option<ChatOptions>,
    pub topics_on: bool,
    pub topic_list: Vec<TopicName>,
    pub topic_options: HashMap<Ulid, (TopicOptionsBody, Vec<Ulid>)>,
    pub findable: Option<FindableItem>,
    pub member_list: Option<Vec<MemberItem>>,
    /// Other current accounts, from the latest server chat list and newer membership lines.
    wake_members: Option<(u64, HashSet<Ulid>)>,
    /// Its newest content, opened.
    pub preview: Option<Value>,
    /// Ready to send in.
    pub ready: bool,
}

/// Everything core has shown, for scripts to read without asking.
#[derive(Debug, Default)]
pub struct View {
    pub connected: bool,
    /// Logged in and holding its keys.
    pub ready: bool,
    pub account: Option<Ulid>,
    pub username: Option<String>,
    pub device: Option<Ulid>,
    pub own_device_list: Vec<Ulid>,
    pub chats: HashMap<Ulid, ChatView>,
    pub folder_list: Vec<Folder>,
    pub accounts: HashMap<Ulid, AccountView>,
    pub invitations: HashMap<Ulid, InvitationShown>,
    pub requests: HashMap<Ulid, Vec<RequestItem>>,
    pub pack_list: Option<Vec<StickerPack>>,
    /// Each topic's opened profile, by chat and topic.
    pub topic_profiles: HashMap<(Ulid, Ulid), ShownTopicProfile>,
}

impl View {
    /// Whether an ordinary message must address the agent to wake it by default.
    pub fn needs_address(&self, chat: Option<Ulid>) -> bool {
        let Some(chat) = chat.and_then(|chat| self.chats.get(&chat)) else {
            return true;
        };
        match chat.item.chat_type {
            ChatType::SelfChat | ChatType::Direct => false,
            ChatType::Group => chat
                .wake_members
                .as_ref()
                .is_none_or(|(_, accounts)| accounts.len() > 1),
            ChatType::Channel => true,
        }
    }

    /// A person by account, as results name one: id, username and display name.
    pub fn person(&self, account: Ulid) -> Value {
        let known = self.accounts.get(&account);
        json!({
            "id": account.to_string(),
            "username": known.and_then(|known| known.username.clone()),
            "display_name": known.and_then(|known| known.display_name.clone()),
        })
    }

    /// An account by its username, among those core has shown.
    pub fn account_named(&self, username: &str) -> Option<Ulid> {
        for (id, account) in &self.accounts {
            if account.username.as_deref() == Some(username) {
                return Some(*id);
            }
        }
        None
    }

    /// A chat's name: a group's or channel's own, a direct chat's other person, or the self chat's
    /// owner.
    pub fn chat_name(&self, chat: Ulid) -> Option<String> {
        let view = self.chats.get(&chat)?;
        if let Some(profile) = &view.profile {
            return Some(profile.name.clone());
        }
        if let Some(findable) = &view.findable {
            return Some(findable.name.clone());
        }
        match view.item.chat_type {
            ChatType::Direct => {
                let other = self.other_of(chat)?;
                let known = self.accounts.get(&other)?;
                known
                    .display_name
                    .clone()
                    .or_else(|| known.username.clone())
            }
            ChatType::SelfChat => self.username.clone(),
            _ => None,
        }
    }

    /// The direct chat with an account, if it is in the chat list.
    pub fn direct_with(&self, account: Ulid) -> Option<Ulid> {
        for (chat, known) in &self.chats {
            if known.item.chat_type == ChatType::Direct && self.other_of(*chat) == Some(account) {
                return Some(*chat);
            }
        }
        None
    }

    /// A direct chat's other person.
    pub fn other_of(&self, chat: Ulid) -> Option<Ulid> {
        let view = self.chats.get(&chat)?;
        for item in &view.item.profile_key_list {
            if Some(item.account) != self.account {
                return Some(item.account);
            }
        }
        for mark in &view.item.mark_list {
            if Some(mark.account) != self.account {
                return Some(mark.account);
            }
        }
        None
    }

    /// The names of the folders holding a chat, `all` left out.
    pub fn folders_of(&self, chat: Ulid) -> Vec<String> {
        let mut list = Vec::new();
        for folder in &self.folder_list {
            if let (Some(name), Some(chat_list)) = (&folder.name, &folder.chat_list)
                && chat_list.contains(&chat)
            {
                list.push(name.0.clone());
            }
        }
        list
    }

    /// Whether a device is one of this account's.
    pub fn own_device(&self, device: Option<Ulid>) -> bool {
        match device {
            Some(device) => Some(device) == self.device || self.own_device_list.contains(&device),
            None => false,
        }
    }
}

/// A chat type as `[[wake]]` and results name it.
/// How long an event waits for its chat or sender to be known before it is kept as it is.
pub const WAKE_NAME_WAIT_MS: i64 = 5_000;

/// Where an event's body names a person: under `message` its sender, elsewhere the key itself.
const PEOPLE: [&str; 4] = ["message", "sender", "by", "inviter"];

/// The account an event names at `key`, as [`PEOPLE`] says.
fn person_id(body: &Value, key: &str) -> Option<Ulid> {
    let person = match key {
        "message" => &body["message"]["sender"],
        _ => &body[key],
    };
    Ulid::parse(person["id"].as_str()?).ok()
}

/// Refreshes the saved wake with the names available before its rule is evaluated.
pub fn fill_wake(view: &View, event: &mut EventRow, stamp: i64) -> bool {
    if matches!(
        event.kind,
        EventKind::Schedule | EventKind::Storage | EventKind::Sent
    ) {
        return true;
    }
    let mut ready = true;
    if let Some(chat) = event.chat {
        let listed = view.chats.get(&chat);
        let name = view.chat_name(chat);
        ready = listed.is_some() && (event.kind != EventKind::Added || name.is_some());
        if let Some(listed) = listed {
            event.body["chat_type"] = json!(chat_type_name(listed.item.chat_type));
        }
        if let Some(name) = name {
            event.body["chat_name"] = json!(name);
        }
    }
    for key in PEOPLE {
        if let Some(id) = person_id(&event.body, key) {
            let person = view.person(id);
            ready &= person["username"].is_string();
            match key {
                "message" => event.body["message"]["sender"] = person,
                _ => event.body[key] = person,
            }
        }
    }
    ready || stamp >= event.received_at.saturating_add(WAKE_NAME_WAIT_MS)
}

pub fn chat_type_name(chat_type: ChatType) -> &'static str {
    match chat_type {
        ChatType::SelfChat => "self",
        ChatType::Direct => "direct",
        ChatType::Group => "group",
        ChatType::Channel => "channel",
    }
}

/// A content kind as `[[wake]]` and results name it.
pub fn content_kind_name(kind: ContentKind) -> &'static str {
    match kind {
        ContentKind::Text => "text",
        ContentKind::Voice => "voice",
        ContentKind::Reaction => "reaction",
        ContentKind::Image => "image",
        ContentKind::Music => "music",
        ContentKind::Video => "video",
        ContentKind::Doc => "doc",
        ContentKind::File => "file",
        ContentKind::Call => "call",
        ContentKind::MediaBundle => "media_bundle",
        ContentKind::Question => "question",
        ContentKind::Answer => "answer",
        ContentKind::Sticker => "sticker",
        ContentKind::Suggestion => "suggestion",
        ContentKind::Ack => "ack",
        ContentKind::Activity => "activity",
        ContentKind::Graph => "graph",
        ContentKind::ScriptRequest => "script_request",
        ContentKind::ScriptResult => "script_result",
        ContentKind::ScriptCapability => "script_capability",
        ContentKind::OwnershipOffer => "ownership_offer",
    }
}

/// A role as results name it.
pub fn role_name(role: ChatRole) -> &'static str {
    match role {
        ChatRole::Owner => "owner",
        ChatRole::Moderator => "moderator",
        ChatRole::Member => "member",
    }
}

/// A time as results write it: UTC ISO-8601.
pub fn time_text(at: i64) -> String {
    match jiff::Timestamp::from_millisecond(at) {
        Ok(time) => time.strftime("%Y-%m-%dT%H:%M:%SZ").to_string(),
        Err(_) => at.to_string(),
    }
}

fn graph_title(graph: &Graph) -> Option<&Secret> {
    match graph {
        Graph::Xy { title, .. } | Graph::Pie { title, .. } | Graph::Bar { title, .. } => {
            title.as_ref()
        }
    }
}

/// One message as the loop and scripts see it.
pub fn message_value(view: &View, shown: &Shown) -> Value {
    let mut file_list = Vec::new();
    for file in &shown.files {
        file_list.push(json!({
            "id": file.id.to_string(),
            "name": file.name,
            "type": file.mime,
            "size": file.size,
        }));
    }
    let text = shown.text.as_ref().map(|text| text.0.clone());
    let with_caption = !shown.files.is_empty() || shown.content_kind == Some(ContentKind::Graph);
    let mut mention_list = Vec::new();
    for account in &shown.mentions {
        mention_list.push(view.person(*account));
    }
    let mut value = json!({
        "chat": shown.chat.to_string(),
        "seq": shown.seq,
        "topic": shown.topic.map(|topic| topic.to_string()),
        "thread": shown.thread_seq,
        "sender": shown.account.map(|account| view.person(account)),
        "at": time_text(shown.saved_at),
        "kind": shown.content_kind.map(content_kind_name),
        "text": if with_caption { None } else { text.clone() },
        "caption": if with_caption { text } else { None },
        "reply": shown.reply,
        "mention_list": mention_list,
        "file_list": file_list,
        "edited": false,
        "deleted": false,
    });
    if let Some(object) = value.as_object_mut() {
        if let Some(title) = shown.graph.as_deref().and_then(graph_title) {
            object.insert("title".to_string(), json!(title));
        }
        if let Some(emoji) = &shown.emoji {
            object.insert("emoji".to_string(), json!(emoji));
        }
        if let Some(on) = shown.on {
            object.insert("on".to_string(), json!(on));
        }
        if let Some(sticker) = shown.sticker {
            object.insert("sticker".to_string(), json!(sticker.to_string()));
        }
        if let Some(question) = &shown.question {
            object.insert("question".to_string(), json!(question));
        }
        if let Some(answer) = &shown.answer {
            object.insert("answer".to_string(), json!(answer));
        }
        if let Some(suggestion) = &shown.suggestion {
            object.insert("suggestion".to_string(), json!(suggestion));
        }
        if let Some(ack) = &shown.ack {
            object.insert("ack".to_string(), json!(ack));
        }
        if let Some(result) = &shown.script_result {
            object.insert("script_result".to_string(), json!(result));
        }
        if shown.ai_generated {
            object.insert("ai_generated".to_string(), json!(true));
        }
        if let Some(capability) = &shown.script_capability {
            object.insert("script_capability".to_string(), json!(capability));
            object.insert("device".to_string(), json!(shown.device));
        }
        if let Some(problem) = shown.problem {
            let code = match problem {
                Problem::BadGraph => "bad_graph",
                _ => "cannot_open",
            };
            object.insert("problem".to_string(), json!(code));
        }
    }
    value
}

/// What a tagged command's answer said, with every event core showed while it was open.
#[derive(Debug, Default)]
pub struct Answer {
    pub seq: Option<u64>,
    pub code: Option<String>,
    pub message: Option<String>,
    pub seconds: Option<u64>,
    pub event_list: Vec<Event>,
    pub allocated: BTreeMap<Ulid, Ulid>,
}

type ScanReply = oneshot::Sender<Result<(Vec<Hit>, bool), crate::store::Error>>;

/// What scripts and the loop ask of the task that drives core.
pub enum Ask {
    /// A command, answered once core says everything it asked was answered. `outgoing` names its
    /// row in the outgoing queue, kept current as it goes. `new_ids` lists draft IDs in the command
    /// that need server allocations.
    Command {
        command: Box<Command>,
        reply: Option<oneshot::Sender<Answer>>,
        outgoing: Option<Ulid>,
        new_ids: Vec<Ulid>,
    },
    /// Opens rows of the archive through core, answering with what it showed of them.
    Open {
        chat: Ulid,
        rows: Rows,
        reply: oneshot::Sender<Vec<Event>>,
    },
    /// Reads one page of core's archive scan. Text starts a search; none continues it.
    Scan {
        text: Option<Secret>,
        reply: ScanReply,
    },
    Download {
        attachment: Attachment,
        path: PathBuf,
        reply: oneshot::Sender<Result<(), String>>,
    },
    /// The agent's trouble, its presence text sent to its owner, or none once it cleared.
    Trouble { text: Option<String> },
    /// Set the observation loop's presence before letting the loop continue.
    Busy {
        busy: bool,
        applied: oneshot::Sender<()>,
    },
}

/// What every part shares: the store, what core showed, the index, and the way to ask.
pub struct Shared {
    pub store: Mutex<Store>,
    pub view: Mutex<View>,
    /// Woken when the chat list or an opened chat profile changes.
    pub chats_changed: Notify,
    pub index: Mutex<Index>,
    /// Woken when an event is kept, so the loop looks.
    pub wake: Notify,
    pub asks: mpsc::UnboundedSender<Ask>,
    pub directory: PathBuf,
    /// `[search] plain`: messages' plaintext goes into the index.
    pub plain: bool,
    /// The next file handle, for uploads and downloads.
    pub next_handle: Mutex<u64>,
}

impl Shared {
    /// Sends a command and waits for its answer, or none once the task is gone.
    pub async fn command(&self, command: Command) -> Option<Answer> {
        let (reply, answer) = oneshot::channel();
        let ask = Ask::Command {
            command: Box::new(command),
            reply: Some(reply),
            outgoing: None,
            new_ids: Vec::new(),
        };
        if self.asks.send(ask).is_err() {
            return None;
        }
        answer.await.ok()
    }

    /// A new handle for a file core reads or writes.
    pub fn handle(&self) -> u64 {
        let mut next = lock(&self.next_handle);
        *next += 1;
        *next
    }
}

/// What the socket, REST and timer tasks hand back.
enum Inner {
    Input(Input),
    /// From the socket of this generation: its writer once open, then its frames and its close.
    Opened(u64, mpsc::UnboundedSender<Message>),
    Socket(u64, Input),
}

/// A tagged command not yet answered.
struct Waiter {
    reply: Option<oneshot::Sender<Answer>>,
    event_list: Vec<Event>,
}

struct DownloadWaiter {
    path: PathBuf,
    reply: oneshot::Sender<Result<(), String>>,
}

/// An open of archive rows under way, or waiting its turn.
struct Opening {
    chat: Ulid,
    rows: Option<Rows>,
    reply: Option<oneshot::Sender<Vec<Event>>>,
    event_list: Vec<Event>,
}

/// The task that drives core.
pub struct Driver {
    shared: Arc<Shared>,
    client: Client,
    base: String,
    token: Secret,
    words: Secret,
    http: reqwest::Client,
    tls: Arc<rustls::ClientConfig>,
    inner: mpsc::UnboundedSender<Inner>,
    socket: Option<mpsc::UnboundedSender<Message>>,
    generation: u64,
    wake_at: Option<i64>,
    next_tag: u64,
    waiters: HashMap<u64, Waiter>,
    outbox_waiters: HashMap<Ulid, Waiter>,
    downloads: HashMap<Attachment, Vec<DownloadWaiter>>,
    retryable_downloads: HashMap<Attachment, Ulid>,
    opening: Option<Opening>,
    opens: VecDeque<Opening>,
    scanning: Option<(ScanReply, Vec<Hit>)>,
    /// Messages saved after this are new and may wake the loop.
    watermark: i64,
    /// The script actions have been handed over to the core outbox this run.
    submitted: bool,
    covered: Covered,
    index_dirty: bool,
    last_commit: std::time::Instant,
    /// Rows still to open for the index, by chat, once the agent is ready.
    reindex: VecDeque<(Ulid, i64)>,
    trouble: Option<String>,
    later: VecDeque<Input>,
    wake_rows: HashMap<(Ulid, u64), Event>,
    wake_updates: Vec<Event>,
    /// Profiles core opened before their chat first appeared on the list.
    unlisted_profiles: HashMap<Ulid, ShownChatProfile>,
    listing: bool,
}

impl Driver {
    /// Sets up the task: what `agent.db` held is loaded into core when [`Driver::run`] starts.
    pub fn new(
        shared: Arc<Shared>,
        url: &str,
        token: &str,
        words: &str,
        scope: StorageScope,
    ) -> (Self, Inbox) {
        let (inner, inbox) = mpsc::unbounded_channel();
        let platform = Platform {
            platform: 0,
            os: std::env::consts::OS.to_string(),
            os_version: "keryx-agent".to_string(),
            web_platform: None,
            web_platform_version: Some(env!("CARGO_PKG_VERSION").to_string()),
        };
        let watermark = {
            let store = lock(&shared.store);
            match store.newest_saved_at() {
                Ok(Some(at)) => at,
                Ok(None) => i64::MIN,
                Err(_) => now(),
            }
        };
        let covered = lock(&shared.index).covered();
        let driver = Self {
            shared,
            client: Client::with_storage(Auth::Token, platform, scope),
            base: url.trim_end_matches('/').to_string(),
            token: Secret(token.to_string()),
            words: Secret(words.to_string()),
            http: http_client(false, Duration::from_secs(60)),
            tls: tls_config(false),
            inner,
            socket: None,
            generation: 0,
            wake_at: None,
            next_tag: 0,
            waiters: HashMap::new(),
            outbox_waiters: HashMap::new(),
            downloads: HashMap::new(),
            retryable_downloads: HashMap::new(),
            opening: None,
            opens: VecDeque::new(),
            scanning: None,
            watermark,
            submitted: false,
            covered,
            index_dirty: false,
            last_commit: std::time::Instant::now(),
            reindex: VecDeque::new(),
            trouble: None,
            later: VecDeque::new(),
            wake_rows: HashMap::new(),
            wake_updates: Vec::new(),
            unlisted_profiles: HashMap::new(),
            listing: false,
        };
        (driver, Inbox(inbox))
    }

    /// Runs until every sender of asks is gone.
    pub async fn run(mut self, mut inbox: Inbox, mut asks: mpsc::UnboundedReceiver<Ask>) {
        let session = lock(&self.shared.store).session();
        let token = match session {
            Ok(token) => token.map(Secret),
            Err(_) => None,
        };
        self.prepare_index();
        self.pump(Input::StartStorage {
            resume: true,
            token,
        });
        self.announce_presence();
        loop {
            let sleep = match self.wake_at {
                Some(at) => Duration::from_millis(u64::try_from(at - now()).unwrap_or(0)),
                None => IDLE,
            };
            let commit_due = self.index_dirty && self.last_commit.elapsed() >= COMMIT_EVERY;
            if commit_due {
                self.commit_index();
            }
            let tick = if self.index_dirty {
                COMMIT_EVERY.min(sleep)
            } else {
                sleep
            };
            tokio::select! {
                ask = asks.recv() => match ask {
                    Some(ask) => self.ask(ask),
                    None => break,
                },
                inner = inbox.0.recv() => match inner {
                    Some(Inner::Input(input)) => self.pump(input),
                    Some(Inner::Opened(generation, writer)) => {
                        if generation == self.generation {
                            self.socket = Some(writer);
                            self.pump(Input::Connected);
                        }
                    }
                    Some(Inner::Socket(generation, input)) => {
                        if generation == self.generation {
                            if matches!(input, Input::Closed { .. }) {
                                self.socket = None;
                            }
                            self.pump(input);
                        }
                    }
                    None => break,
                },
                _ = tokio::time::sleep(tick) => {
                    if let Some(at) = self.wake_at
                        && now() >= at
                    {
                        self.wake_at = None;
                        self.pump(Input::Timer);
                    }
                }
            }
        }
        if self.index_dirty {
            self.commit_index();
        }
    }

    fn ask(&mut self, ask: Ask) {
        match ask {
            Ask::Command {
                command,
                reply,
                outgoing,
                new_ids,
            } => {
                self.route(*command, reply, outgoing, new_ids);
            }
            Ask::Open { chat, rows, reply } => {
                self.opens.push_back(Opening {
                    chat,
                    rows: Some(rows),
                    reply: Some(reply),
                    event_list: Vec::new(),
                });
                self.next_open();
            }
            Ask::Scan { text, reply } => {
                if reply.is_closed() {
                    return;
                }
                self.scanning = Some((reply, Vec::new()));
                let command = match text {
                    Some(text) => Command::SearchMessages { text },
                    None => Command::SearchOlder,
                };
                self.pump(Input::Command { command });
            }
            Ask::Download {
                attachment,
                path,
                reply,
            } => {
                self.downloads
                    .entry(attachment)
                    .or_default()
                    .push(DownloadWaiter { path, reply });
                let input = match self.retryable_downloads.remove(&attachment) {
                    Some(job) => Input::RetryFile { job },
                    None => Input::DownloadAttachment { attachment },
                };
                self.pump(input);
            }
            Ask::Trouble { text } => {
                if self.trouble == text {
                    return;
                }
                self.trouble = text;
                self.announce_presence();
            }
            Ask::Busy { busy, applied } => {
                self.pump(Input::Command {
                    command: Command::AgentBusy { busy },
                });
                let _ = applied.send(());
            }
        }
    }

    /// Feeds a command tagged, so its answer comes back.
    fn tagged(&mut self, command: Command, reply: Option<oneshot::Sender<Answer>>) -> u64 {
        self.next_tag += 1;
        let tag = self.next_tag;
        self.waiters.insert(
            tag,
            Waiter {
                reply,
                event_list: Vec::new(),
            },
        );
        self.pump(Input::Tagged { tag, command });
        tag
    }

    fn route(
        &mut self,
        command: Command,
        reply: Option<oneshot::Sender<Answer>>,
        outgoing: Option<Ulid>,
        new_ids: Vec<Ulid>,
    ) {
        let Some(chat) = command.outbox_scope() else {
            self.tagged(command, reply);
            return;
        };
        if let Some(id) = outgoing {
            self.submit(id, command, reply, new_ids);
            return;
        }
        let id = new_id();
        let row = OutgoingRow {
            id,
            run: None,
            step: None,
            n: None,
            chat,
            command: match serde_json::to_value(&command) {
                Ok(command) => command,
                Err(error) => {
                    tracing::error!(%error, "could not encode a write");
                    if let Some(reply) = reply {
                        let _ = reply.send(Answer {
                            code: Some("internal".to_string()),
                            ..Answer::default()
                        });
                    }
                    return;
                }
            },
            new_ids,
            client_at: now(),
            state: OutgoingState::Queued,
            seq: None,
            code: None,
        };
        if let Err(error) = lock(&self.shared.store).add_outgoing(&row, now()) {
            let error = error.storage();
            if let Some(reply) = reply {
                let _ = reply.send(Answer {
                    code: Some(error.code().to_string()),
                    ..Answer::default()
                });
            }
            return;
        }
        self.submit(id, command, reply, row.new_ids);
    }

    fn submit(
        &mut self,
        id: Ulid,
        command: Command,
        reply: Option<oneshot::Sender<Answer>>,
        new_ids: Vec<Ulid>,
    ) {
        self.outbox_waiters.insert(
            id,
            Waiter {
                reply,
                event_list: Vec::new(),
            },
        );
        self.pump(Input::Submit {
            id,
            command: Box::new(command),
            depends_on: Vec::new(),
            new_ids,
        });
    }

    /// Starts the next open of archive rows, one at a time.
    fn next_open(&mut self) {
        if self.opening.is_some() {
            return;
        }
        let Some(opening) = self.opens.pop_front() else {
            return;
        };
        let chat = opening.chat;
        self.opening = Some(opening);
        self.pump(Input::Command {
            command: Command::OpenChat { chat },
        });
    }

    /// Steps core with one input, and every input what it asked for gives back at once.
    fn pump(&mut self, input: Input) {
        let mut queue = VecDeque::from([input]);
        loop {
            while let Some(input) = queue.pop_front() {
                let outputs = self.client.step(input, now());
                for output in outputs {
                    if let Some(next) = self.output(output) {
                        queue.push_back(next);
                    }
                }
                while let Some(later) = self.later.pop_front() {
                    queue.push_back(later);
                }
            }
            // An open core never asked rows for, as for a chat it does not know, ends with what it
            // showed, so the opens behind it are not held up.
            let unasked = self
                .opening
                .as_ref()
                .is_some_and(|opening| opening.rows.is_some());
            if !unasked {
                break;
            }
            if let Some(mut opening) = self.opening.take()
                && let Some(reply) = opening.reply.take()
            {
                let _ = reply.send(std::mem::take(&mut opening.event_list));
            }
            self.later_open();
            while let Some(later) = self.later.pop_front() {
                queue.push_back(later);
            }
        }
    }

    fn announce_presence(&mut self) {
        self.pump(Input::Command {
            command: Command::InApp {
                in_app: true,
                trouble: self.trouble.is_some(),
                text: self.trouble.clone(),
            },
        });
    }

    fn file_request(&mut self, request: FileStoreRequest) -> Result<FileStoreResult, StorageError> {
        let job = match request {
            FileStoreRequest::Remove { job } => Some(job),
            FileStoreRequest::Clear => None,
            request => return store_file(&self.shared.directory, request),
        };
        let paths = lock(&self.shared.store)
            .download_paths(job)
            .map_err(|error| error.storage())?;
        for path in paths {
            let path = self.shared.directory.join(path);
            remove_file(&path)?;
            if let Some(parent) = path.parent().filter(|parent| parent.is_dir()) {
                sync_directory(parent)?;
            }
        }
        let result = store_file(&self.shared.directory, request)?;
        if let Some(job) = job {
            lock(&self.shared.store)
                .forget_download_path(job)
                .map_err(|error| error.storage())?;
        }
        Ok(result)
    }

    fn download_event(&mut self, job: Ulid, attachment: Attachment, status: &TransferStatus) {
        let code = match status {
            TransferStatus::Available => None,
            TransferStatus::Paused { error } => Some(error.code()),
            TransferStatus::Failed { code } => Some(code.as_str()),
            TransferStatus::Removed => Some("no_such_file"),
            _ => return,
        };
        if matches!(
            status,
            TransferStatus::Failed { .. } | TransferStatus::Paused { .. }
        ) && job != Ulid::ZERO
        {
            self.retryable_downloads.insert(attachment, job);
        } else {
            self.retryable_downloads.remove(&attachment);
        }
        if let Some(waiters) = self.downloads.remove(&attachment) {
            for waiter in waiters {
                let result = match code {
                    Some(code) => Err(code.to_string()),
                    None => self
                        .publish_download(job, &waiter.path)
                        .map_err(|error| error.code().to_string()),
                };
                let _ = waiter.reply.send(result);
            }
        }
    }

    fn publish_download(&self, job: Ulid, path: &Path) -> Result<(), StorageError> {
        let relative = path
            .strip_prefix(&self.shared.directory)
            .map_err(|_| StorageError::PermissionDenied)?;
        let relative = relative.to_str().ok_or(StorageError::PermissionDenied)?;
        let parent = path.parent().ok_or(StorageError::PermissionDenied)?;
        fs::create_dir_all(parent).map_err(file_error)?;
        lock(&self.shared.store)
            .remember_download_path(job, relative)
            .map_err(|error| error.storage())?;
        let ready = stored_file(&self.shared.directory, job, "ready");
        match fs::hard_link(&ready, path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                if ready.metadata().map_err(file_error)?.len()
                    != path.metadata().map_err(file_error)?.len()
                {
                    return Err(StorageError::ConflictingId);
                }
            }
            Err(error) => return Err(file_error(error)),
        }
        sync_directory(parent)
    }

    fn store_events(&mut self, request: EventStoreRequest) -> EventStoreResult {
        let scanning = matches!(&request, EventStoreRequest::ScanRows { .. });
        let mut wakes = Vec::new();
        let mut keys = Vec::new();
        let mut updates = 0;
        if let EventStoreRequest::Commit { transaction } = &request {
            if let Some(archive) = &transaction.archive {
                for row in &archive.message_list {
                    let key = (row.chat, row.seq);
                    if let Some(event) = self.wake_rows.get(&key) {
                        keys.push(key);
                        if let Some(wake) = self.wake_event(event, Some(row), &archive.message_list)
                        {
                            wakes.push(wake);
                        }
                    }
                }
            }
            if transaction.snapshot.is_some() {
                updates = self.wake_updates.len();
                for event in &self.wake_updates {
                    if let Some(wake) = self.wake_event(event, None, &[]) {
                        wakes.push(wake);
                    }
                }
            }
        }
        let stored = {
            let mut store = lock(&self.shared.store);
            match request {
                EventStoreRequest::ReadRows { .. }
                    if self
                        .opening
                        .as_ref()
                        .is_some_and(|opening| opening.rows.is_some()) =>
                {
                    let rows = self
                        .opening
                        .as_mut()
                        .and_then(|open| open.rows.take())
                        .expect("opening rows");
                    store.core_rows(rows)
                }
                request => store.core_request(request, &wakes, now()),
            }
        };
        match stored {
            Ok(result) => {
                if matches!(result, EventStoreResult::Committed) {
                    for key in keys {
                        self.wake_rows.remove(&key);
                    }
                    self.wake_updates.drain(..updates);
                    if !wakes.is_empty() {
                        if !self.listing
                            && wakes.iter().any(|wake| {
                                wake.chat.is_some_and(|chat| {
                                    !lock(&self.shared.view).chats.contains_key(&chat)
                                })
                            })
                        {
                            self.listing = true;
                            self.later.push_back(Input::Command {
                                command: Command::ChatList,
                            });
                        }
                        self.shared.wake.notify_one();
                    }
                }
                result
            }
            Err(error) => {
                let reason = error.storage();
                tracing::warn!(code = reason.code(), "agent event storage failed");
                if scanning && let Some((reply, _)) = self.scanning.take() {
                    let _ = reply.send(Err(error));
                }
                EventStoreResult::Failed { error: reason }
            }
        }
    }

    /// Does what one output asks, answering at once where the answer is local.
    fn output(&mut self, output: Output) -> Option<Input> {
        match output {
            Output::EventStore { id, request } => {
                let stored = self.store_events(*request);
                Some(Input::EventStoreResult {
                    id,
                    result: Box::new(stored),
                })
            }
            Output::FileStore { id, request } => {
                let result = match self.file_request(*request) {
                    Ok(result) => result,
                    Err(error) => FileStoreResult::Failed { error },
                };
                Some(Input::FileStoreResult { id, result })
            }
            Output::Send { text } => {
                if let Some(socket) = &self.socket {
                    let _ = socket.send(Message::text(text.0.clone()));
                }
                None
            }
            Output::Request {
                id,
                method,
                path,
                body,
                bearer,
            } => {
                let request = self.request(&method, &path, bearer.as_ref());
                let request = match body {
                    Some(body) => request
                        .header("Content-Type", "application/json")
                        .body(body.0.clone()),
                    None => request,
                };
                let inner = self.inner.clone();
                // A query can hold a search's text, so only the path is logged.
                let route = path.split('?').next().unwrap_or_default().to_string();
                tokio::spawn(async move {
                    let (status, body) = match request.send().await {
                        Ok(response) => {
                            let status = response.status().as_u16();
                            (status, response.text().await.unwrap_or_default())
                        }
                        Err(_) => (0, String::new()),
                    };
                    tracing::debug!(method = %method, path = %route, status, "a request was answered");
                    let _ = inner.send(Inner::Input(Input::Reply { id, status, body }));
                });
                None
            }
            Output::PutChunk {
                id,
                method,
                path,
                bearer,
                bytes,
            } => {
                let request = self
                    .request(&method, &path, bearer.as_ref())
                    .header("Content-Type", "application/octet-stream")
                    .body(bytes);
                let inner = self.inner.clone();
                tokio::spawn(async move {
                    let (status, body) = match request.send().await {
                        Ok(response) => {
                            let status = response.status().as_u16();
                            (status, response.text().await.unwrap_or_default())
                        }
                        Err(_) => (0, String::new()),
                    };
                    let _ = inner.send(Inner::Input(Input::Reply { id, status, body }));
                });
                None
            }
            Output::GetChunk { id, path, bearer } => {
                let request = self.request("GET", &path, bearer.as_ref());
                let inner = self.inner.clone();
                tokio::spawn(async move {
                    let (status, bytes) = match request.send().await {
                        Ok(response) => {
                            let status = response.status().as_u16();
                            match response.bytes().await {
                                Ok(bytes) => (status, bytes.to_vec()),
                                Err(_) => (0, Vec::new()),
                            }
                        }
                        Err(_) => (0, Vec::new()),
                    };
                    let _ = inner.send(Inner::Input(Input::Fetched { id, status, bytes }));
                });
                None
            }
            Output::Connect { bearer } => {
                self.connect(bearer);
                None
            }
            Output::Disconnect => {
                self.generation += 1;
                self.socket = None;
                None
            }
            Output::Save { id, slot, bytes } => {
                let saved = lock(&self.shared.store).save_slot(slot, &bytes, now());
                match saved {
                    Ok(()) => Some(Input::Saved { id }),
                    Err(error) => {
                        tracing::error!(error = %error, "could not save the snapshot");
                        Some(Input::SaveFailed { id })
                    }
                }
            }
            Output::Wipe => {
                tracing::warn!("this device ended: its owner renewed or revoked the token");
                if let Err(error) = lock(&self.shared.store).wipe_slots() {
                    tracing::error!(error = %error, "could not wipe the snapshot");
                }
                None
            }
            Output::Open { .. } => {
                let slots = lock(&self.shared.store).slots();
                let [first, second] = slots.unwrap_or_default();
                Some(Input::Opened { first, second })
            }
            Output::WakeAt { at } => {
                self.wake_at = Some(at);
                None
            }
            Output::Event { event } => {
                self.event(*event);
                None
            }
            Output::ReadChunk { handle, n, .. } => Some(Input::ChunkRead {
                handle,
                n,
                bytes: Vec::new(),
            }),
            Output::WriteChunk { .. } => None,
            Output::SaveTransfer { id, upload, .. } => Some(Input::TransferSaved {
                id,
                upload,
                saved: false,
            }),
            Output::JoinCall { chat, .. } => {
                // keryx-agent has no calls: leave at once.
                Some(Input::Command {
                    command: Command::LeaveCall { chat },
                })
            }
            Output::CallKey { .. }
            | Output::LeaveCall { .. }
            | Output::CallText { .. }
            | Output::RecordingKeys { .. } => None,
            Output::SaveRows { .. } => None,
            Output::ReadRows {
                id,
                chat,
                before_seq,
                limit,
            } => {
                let given = match self.opening.as_mut() {
                    Some(opening) if opening.chat == chat => opening.rows.take(),
                    _ => None,
                };
                let rows = match given {
                    Some(rows) => Ok(rows),
                    None => lock(&self.shared.store).read_rows(chat, before_seq, limit),
                };
                let rows = match rows {
                    Ok(rows) => rows,
                    Err(error) => {
                        tracing::error!(error = %error, "could not read the archive");
                        Rows {
                            message_list: Vec::new(),
                            call_list: Vec::new(),
                            chat_event_list: Vec::new(),
                        }
                    }
                };
                Some(Input::RowsRead {
                    id,
                    message_list: rows.message_list,
                    call_list: rows.call_list,
                    chat_event_list: rows.chat_event_list,
                })
            }
            Output::ScanRows { id, before, limit } => {
                if self
                    .scanning
                    .as_ref()
                    .is_some_and(|(reply, _)| reply.is_closed())
                {
                    return Some(Input::RowsScanned {
                        id,
                        message_list: Vec::new(),
                        total: 0,
                    });
                }
                let scanned = lock(&self.shared.store).scan_rows(before, limit);
                let (message_list, total) = match scanned {
                    Ok(rows) => rows,
                    Err(error) => {
                        if let Some((reply, _)) = self.scanning.take() {
                            let _ = reply.send(Err(error));
                        }
                        (Vec::new(), 0)
                    }
                };
                Some(Input::RowsScanned {
                    id,
                    message_list,
                    total,
                })
            }
        }
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        bearer: Option<&Secret>,
    ) -> reqwest::RequestBuilder {
        let url = format!("{}{path}", self.base);
        let method = reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::GET);
        let request = self.http.request(method, url);
        match bearer {
            Some(bearer) => request.bearer_auth(&bearer.0),
            None => request,
        }
    }

    /// Opens the WebSocket on its own task, which hands back its frames and its close.
    fn connect(&mut self, bearer: Option<Secret>) {
        self.generation += 1;
        let generation = self.generation;
        self.socket = None;
        let url = format!(
            "{}/api/v1/ws",
            self.base
                .replacen("https://", "wss://", 1)
                .replacen("http://", "ws://", 1)
        );
        let inner = self.inner.clone();
        let tls = self.tls.clone();
        tokio::spawn(async move {
            let closed = |code: u16, reason: String| {
                Inner::Socket(generation, Input::Closed { code, reason })
            };
            let mut request = match url.into_client_request() {
                Ok(request) => request,
                Err(_) => {
                    let _ = inner.send(closed(1006, String::new()));
                    return;
                }
            };
            request.headers_mut().insert(
                "Sec-WebSocket-Protocol",
                HeaderValue::from_static("keryx.v1"),
            );
            if let Some(bearer) = &bearer
                && let Ok(value) = HeaderValue::from_str(&format!("Bearer {}", bearer.0))
            {
                request.headers_mut().insert("Authorization", value);
            }
            let connector = tokio_tungstenite::Connector::Rustls(tls);
            let opened = tokio::time::timeout(
                Duration::from_secs(20),
                tokio_tungstenite::connect_async_tls_with_config(
                    request,
                    None,
                    true,
                    Some(connector),
                ),
            )
            .await;
            let socket = match opened {
                Ok(Ok((socket, _))) => socket,
                _ => {
                    let _ = inner.send(closed(1006, String::new()));
                    return;
                }
            };
            let (mut sink, mut stream) = socket.split();
            let (writer, mut outgoing) = mpsc::unbounded_channel::<Message>();
            if inner.send(Inner::Opened(generation, writer)).is_err() {
                return;
            }
            let writing = tokio::spawn(async move {
                while let Some(message) = outgoing.recv().await {
                    if sink.send(message).await.is_err() {
                        break;
                    }
                }
                let _ = sink.close().await;
            });
            let mut ended = (1006, String::new());
            while let Some(read) = stream.next().await {
                match read {
                    Ok(Message::Text(text)) => {
                        let input = Input::Frame {
                            text: text.to_string(),
                        };
                        if inner.send(Inner::Socket(generation, input)).is_err() {
                            break;
                        }
                    }
                    Ok(Message::Close(frame)) => {
                        if let Some(frame) = frame {
                            ended = (u16::from(frame.code), frame.reason.to_string());
                        }
                        break;
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            writing.abort();
            let _ = inner.send(closed(ended.0, ended.1));
        });
    }

    /// Handles one event core showed.
    fn event(&mut self, event: Event) {
        if !matches!(event, Event::Answered { .. }) {
            for waiter in self
                .waiters
                .values_mut()
                .chain(self.outbox_waiters.values_mut())
            {
                if waiter
                    .reply
                    .as_ref()
                    .is_some_and(|reply| !reply.is_closed())
                {
                    waiter.event_list.push(event.clone());
                }
            }
            if let Some(opening) = self.opening.as_mut() {
                opening.event_list.push(event.clone());
            }
        }
        match &event {
            Event::Answered {
                tag,
                seq,
                code,
                message,
                seconds,
            } => {
                self.answered(*tag, *seq, code.clone(), message.clone(), *seconds);
                return;
            }
            Event::PageLoaded { chat, .. } => {
                if self.opening.as_ref().is_some_and(|open| open.chat == *chat)
                    && let Some(mut opening) = self.opening.take()
                {
                    if let Some(reply) = opening.reply.take() {
                        let _ = reply.send(std::mem::take(&mut opening.event_list));
                    }
                    self.later_open();
                }
            }
            Event::MessageHits {
                hit_list,
                done,
                more,
                ..
            } => {
                if let Some((_, hits)) = &mut self.scanning {
                    hits.extend_from_slice(hit_list);
                }
                if *done && let Some((reply, hits)) = self.scanning.take() {
                    let _ = reply.send(Ok((hits, *more)));
                }
            }
            Event::NeedLogin { .. } => {
                tracing::info!("logging in with the token");
                self.later.push_back(Input::Command {
                    command: Command::LogInAgent {
                        token: self.token.clone(),
                    },
                });
            }
            Event::NeedWords { restore } => {
                if *restore {
                    tracing::info!("restoring this device from the words");
                    self.later.push_back(Input::Command {
                        command: Command::Restore {
                            words: self.words.clone(),
                        },
                    });
                } else {
                    tracing::error!("the account has no words yet: its owner's app sets them");
                }
            }
            Event::Token { token } => {
                let saved =
                    lock(&self.shared.store).set_session(token.as_ref().map(|t| t.0.as_str()));
                if let Err(error) = saved {
                    tracing::error!(error = %error, "could not keep the session");
                }
            }
            Event::SignedIn {
                account,
                username,
                device,
            } => {
                tracing::info!(account = %account, device = ?device.map(|d| d.to_string()), "signed in");
                let mut view = lock(&self.shared.view);
                view.account = Some(*account);
                view.username = Some(username.clone());
                view.device = *device;
                view.ready = device.is_some();
            }
            Event::Online => {
                tracing::info!("connected");
                lock(&self.shared.view).connected = true;
            }
            Event::Offline => {
                tracing::info!("disconnected");
                lock(&self.shared.view).connected = false;
            }
            Event::LoggedOut => {
                tracing::error!("this device ended, and waits for its owner to renew the token");
                let mut view = lock(&self.shared.view);
                view.ready = false;
                view.connected = false;
            }
            Event::DeviceLimit { .. } => {
                tracing::error!("the server refused a second device for this agent");
            }
            Event::Error { code, .. } => {
                tracing::warn!(code = %code, "core reported an error");
            }
            Event::ArchiveSynced => self.recover_outgoing(),
            Event::Outbox {
                id,
                status,
                allocated,
                ..
            } => self.outbox_event(*id, status, allocated),
            Event::FileJob {
                job,
                attachment: Some(attachment),
                status,
                ..
            } => {
                self.download_event(*job, *attachment, status);
            }
            _ => {}
        }
        self.view_event(&event);
        self.stage_wake(&event);
        if matches!(event, Event::Chats { .. } | Event::ChatPreviews { .. }) {
            self.listing = false;
        }
        if matches!(
            event,
            Event::Chats { .. }
                | Event::ChatPreviews { .. }
                | Event::Account { .. }
                | Event::ChatProfile { .. }
        ) {
            self.shared.wake.notify_one();
        }
        if self.shared.plain {
            self.index_event(&event);
        }
    }

    /// Queues the next open, once the one under way finished.
    fn later_open(&mut self) {
        if let Some(opening) = self.opens.pop_front() {
            let chat = opening.chat;
            self.opening = Some(opening);
            self.later.push_back(Input::Command {
                command: Command::OpenChat { chat },
            });
        } else {
            self.reindex_next();
        }
    }

    /// A tagged command was answered: its caller is told, and its outgoing row moves on.
    fn answered(
        &mut self,
        tag: u64,
        seq: Option<u64>,
        code: Option<String>,
        message: Option<String>,
        seconds: Option<u64>,
    ) {
        let Some(waiter) = self.waiters.remove(&tag) else {
            return;
        };
        if let Some(reply) = waiter.reply {
            let _ = reply.send(Answer {
                seq,
                code,
                message,
                seconds,
                event_list: waiter.event_list,
                ..Answer::default()
            });
        }
    }

    /// Re-submit only local intents. The stable ID finds the core job or its completion receipt.
    fn recover_outgoing(&mut self) {
        if self.submitted {
            return;
        }
        let rows = match lock(&self.shared.store).open_outgoing() {
            Ok(rows) => rows,
            Err(error) => {
                tracing::error!(
                    code = error.storage().code(),
                    "could not read script actions"
                );
                return;
            }
        };
        self.submitted = true;
        for row in rows {
            if self.outbox_waiters.contains_key(&row.id) {
                continue;
            }
            match serde_json::from_value::<Command>(row.command) {
                Ok(command) => self.later.push_back(Input::Submit {
                    id: row.id,
                    command: Box::new(command),
                    depends_on: Vec::new(),
                    new_ids: row.new_ids,
                }),
                Err(_) => tracing::warn!(action = %row.id, "could not read a script action"),
            }
        }
    }

    fn outbox_event(&mut self, id: Ulid, status: &OutboxStatus, allocated: &BTreeMap<Ulid, Ulid>) {
        let (state, seq, code) = match status {
            OutboxStatus::Queued => (OutgoingState::Queued, None, None),
            OutboxStatus::Attempting
            | OutboxStatus::Retrying { .. }
            | OutboxStatus::WaitingForInvitation => (OutgoingState::Sent, None, None),
            OutboxStatus::Succeeded { seq } => (OutgoingState::Done, *seq, None),
            OutboxStatus::Failed { code } | OutboxStatus::AttachmentPaused { code } => {
                (OutgoingState::Refused, None, Some(code.as_str()))
            }
            OutboxStatus::Unsaved { error } => (OutgoingState::Refused, None, Some(error.code())),
            OutboxStatus::OutcomeUnknown => {
                (OutgoingState::Uncertain, None, Some("outcome_unknown"))
            }
            OutboxStatus::Discarded => (OutgoingState::Refused, None, Some("discarded")),
            OutboxStatus::NeedsPassword => {
                (OutgoingState::Refused, None, Some("password_required"))
            }
        };
        let finished = matches!(
            state,
            OutgoingState::Done | OutgoingState::Refused | OutgoingState::Uncertain
        );
        let waiter = if finished {
            self.outbox_waiters.remove(&id)
        } else {
            None
        };
        let waiting = waiter
            .as_ref()
            .and_then(|waiter| waiter.reply.as_ref())
            .is_some_and(|reply| !reply.is_closed());
        let result = lock(&self.shared.store).update_script_action(
            id,
            state,
            seq,
            code,
            finished && !waiting,
            now(),
        );
        match result {
            Ok(true) => self.shared.wake.notify_one(),
            Ok(false) => {}
            Err(error) => {
                tracing::error!(
                    code = error.storage().code(),
                    "could not keep the action result"
                );
                if let Some(waiter) = waiter
                    && let Some(reply) = waiter.reply
                {
                    let _ = reply.send(Answer {
                        code: Some(error.storage().code().to_string()),
                        ..Answer::default()
                    });
                }
                return;
            }
        }
        if let Some(waiter) = waiter
            && let Some(reply) = waiter.reply
        {
            let _ = reply.send(Answer {
                seq,
                code: code.map(str::to_string),
                event_list: waiter.event_list,
                allocated: allocated.clone(),
                ..Answer::default()
            });
        }
        if matches!(status, OutboxStatus::Queued)
            && !lock(&self.shared.view).connected
            && let Some(waiter) = self.outbox_waiters.get_mut(&id)
            && let Some(reply) = waiter.reply.take()
        {
            let _ = reply.send(Answer {
                code: Some("offline".to_string()),
                ..Answer::default()
            });
        }
    }

    /// Keeps what core showed of chats, people and the rest in the view scripts read.
    fn view_event(&mut self, event: &Event) {
        let mut view = lock(&self.shared.view);
        match event {
            Event::Offline | Event::LoggedOut => {
                for chat in view.chats.values_mut() {
                    chat.wake_members = None;
                }
            }
            Event::Chats { chat_list } | Event::ChatPreviews { chat_list, .. } => {
                let mut present = HashSet::new();
                let fresh = matches!(event, Event::Chats { .. }) && view.connected;
                for item in chat_list {
                    present.insert(item.chat);
                    let topics_on = item.topics_on;
                    let options = item.options.clone();
                    let findable = item.findable.clone();
                    let wake_members = (fresh && item.chat_type == ChatType::Group).then(|| {
                        (
                            item.last_seq.unwrap_or(0),
                            item.mark_list.iter().map(|mark| mark.account).collect(),
                        )
                    });
                    match view.chats.get_mut(&item.chat) {
                        Some(chat) => {
                            chat.item = item.clone();
                            chat.topics_on = topics_on;
                            if options.is_some() {
                                chat.options = options;
                            }
                            chat.findable = findable;
                            if fresh {
                                chat.wake_members = wake_members;
                            }
                        }
                        None => {
                            let profile = self.unlisted_profiles.remove(&item.chat);
                            let topic_list = match &profile {
                                Some(profile) => profile.topic_list.clone(),
                                None => Vec::new(),
                            };
                            view.chats.insert(
                                item.chat,
                                ChatView {
                                    item: item.clone(),
                                    profile,
                                    options,
                                    topics_on,
                                    topic_list,
                                    topic_options: HashMap::new(),
                                    findable,
                                    member_list: None,
                                    wake_members,
                                    preview: None,
                                    ready: false,
                                },
                            );
                        }
                    }
                }
                view.chats.retain(|chat, _| present.contains(chat));
                self.shared.chats_changed.notify_one();
            }
            Event::Line {
                chat,
                seq,
                account,
                action,
                account_list,
                ..
            } => {
                let me = view.account;
                if let Some((through, accounts)) = view
                    .chats
                    .get_mut(chat)
                    .and_then(|chat| chat.wake_members.as_mut())
                    && seq > through
                {
                    match action {
                        LineAction::Added | LineAction::LetIn => {
                            accounts
                                .extend(account_list.iter().copied().filter(|id| Some(*id) != me));
                        }
                        LineAction::Joined if Some(*account) != me => {
                            accounts.insert(*account);
                        }
                        LineAction::Removed => {
                            for account in account_list {
                                accounts.remove(account);
                            }
                        }
                        LineAction::Left => {
                            accounts.remove(account);
                        }
                        _ => {}
                    }
                    *through = *seq;
                }
            }
            Event::ChatReady { chat } => {
                if let Some(view_chat) = view.chats.get_mut(chat) {
                    view_chat.ready = true;
                }
            }
            Event::ChatLeft { chat } => {
                view.chats.remove(chat);
                self.unlisted_profiles.remove(chat);
            }
            Event::Account { account } => {
                let known = view.accounts.entry(account.id).or_default();
                known.username = Some(account.username.clone());
                if account.display_name.is_some() {
                    known.display_name = account.display_name.clone();
                }
            }
            Event::Profile { profile } => {
                let known = view.accounts.entry(profile.account).or_default();
                known.username = Some(profile.username.clone());
                known.display_name = profile.display_name.clone();
                known.bio = profile.bio.clone();
                known.link_list = profile
                    .link_list
                    .iter()
                    .map(|link| (link.name.clone(), link.url.clone()))
                    .collect();
                known.agent = profile.agent;
                known.owner = profile.owner;
            }
            Event::Presence { presence, .. } => {
                let state = presence
                    .state
                    .and_then(|state| serde_json::to_value(state).ok())
                    .and_then(|value| value.as_str().map(str::to_string));
                view.accounts.entry(presence.account).or_default().presence = state;
            }
            Event::OwnDevices { device_list } => {
                view.own_device_list = device_list.clone();
            }
            Event::Folders { folder_list, .. } => {
                view.folder_list = folder_list.clone();
            }
            Event::ChatProfile { chat, profile } => {
                if let Some(view_chat) = view.chats.get_mut(chat) {
                    view_chat.profile = Some(profile.clone());
                } else {
                    self.unlisted_profiles.insert(*chat, profile.clone());
                }
                self.shared.chats_changed.notify_one();
            }
            Event::ChatOptions { chat, options } => {
                if let Some(view_chat) = view.chats.get_mut(chat) {
                    view_chat.options = Some(options.clone());
                }
            }
            Event::Topics {
                chat,
                on,
                topic_list,
            } => {
                if let Some(view_chat) = view.chats.get_mut(chat) {
                    view_chat.topics_on = *on;
                    view_chat.topic_list = topic_list.clone();
                }
            }
            Event::TopicOptions {
                chat,
                topic,
                options,
                mod_list,
            } => {
                if let Some(view_chat) = view.chats.get_mut(chat) {
                    view_chat
                        .topic_options
                        .insert(*topic, (options.clone(), mod_list.clone()));
                }
            }
            Event::Findable { chat, findable } => {
                if let Some(view_chat) = view.chats.get_mut(chat) {
                    view_chat.findable = findable.clone();
                }
            }
            Event::Members { chat, member_list } => {
                if let Some(view_chat) = view.chats.get_mut(chat) {
                    view_chat.member_list = Some(member_list.clone());
                }
            }
            Event::Invitation { chat, invitation } => match invitation {
                Some(invitation) => {
                    view.invitations.insert(*chat, invitation.clone());
                }
                None => {
                    view.invitations.remove(chat);
                }
            },
            Event::Requests { chat, request_list } => {
                view.requests.insert(*chat, request_list.clone());
            }
            Event::JoinRequest { request } => {
                let list = view.requests.entry(request.chat).or_default();
                list.retain(|item| item.account != request.account);
                if request.state == RequestState::Waiting {
                    list.push(request.clone());
                }
            }
            Event::Stickers { pack_list } => {
                view.pack_list = Some(pack_list.clone());
            }
            Event::TopicProfile {
                chat,
                topic,
                profile,
            } => {
                if let Some(name) = &profile.name
                    && let Some(view_chat) = view.chats.get_mut(chat)
                    && let Some(item) = view_chat
                        .topic_list
                        .iter_mut()
                        .find(|item| item.id == *topic)
                {
                    item.name.clone_from(name);
                }
                view.topic_profiles.insert((*chat, *topic), profile.clone());
            }
            Event::Message { message } => {
                let is_preview = view
                    .chats
                    .get(&message.chat)
                    .is_some_and(|chat| chat.item.last_content_seq == Some(message.seq));
                if is_preview {
                    let value = message_value(&view, message);
                    if let Some(view_chat) = view.chats.get_mut(&message.chat) {
                        view_chat.preview = Some(value);
                    }
                }
            }
            _ => {}
        }
    }

    /// An event is eligible to wake scripts once its associated storage transaction commits.
    fn stage_wake(&mut self, event: &Event) {
        let key = match event {
            Event::Message { message } | Event::Edited { message, .. } => {
                if self.opening.is_some() || message.saved_at <= self.watermark || message.mine {
                    return;
                }
                (message.chat, message.seq)
            }
            Event::Deleted { chat, seq, .. } | Event::Line { chat, seq, .. } => {
                if self.opening.is_some() {
                    return;
                }
                (*chat, *seq)
            }
            Event::Invitation {
                invitation: Some(_),
                ..
            }
            | Event::JoinRequest { .. } => {
                self.wake_updates.push(event.clone());
                return;
            }
            _ => return,
        };
        self.wake_rows.insert(key, event.clone());
    }

    fn wake_event(
        &self,
        event: &Event,
        row: Option<&MessageFrame>,
        batch: &[MessageFrame],
    ) -> Option<NewEvent> {
        match event {
            Event::Message { message } => self.message_event(message, batch),
            Event::Edited {
                message,
                target_seq,
            } => {
                if message.mine || message.saved_at <= self.watermark {
                    return None;
                }
                let view = lock(&self.shared.view);
                let mut body = self.chat_fields(&view, message.chat);
                body["event"] = json!("edit");
                body["message"] = message_value(&view, message);
                body["target"] = json!(target_seq);
                Some(NewEvent {
                    kind: EventKind::Edit,
                    chat: Some(message.chat),
                    topic: message.topic,
                    thread_seq: message.thread_seq,
                    seq: Some(message.seq),
                    body,
                    until: None,
                })
            }
            Event::Deleted {
                chat,
                seq,
                target_seq,
            } => {
                let row = row?;
                let device = row.device;
                let saved_at = row.server_saved_at.unwrap_or(0);
                let view = lock(&self.shared.view);
                if view.own_device(device) || saved_at <= self.watermark {
                    return None;
                }
                let mut body = self.chat_fields(&view, *chat);
                body["event"] = json!("delete");
                body["seq"] = json!(seq);
                body["target"] = json!(target_seq);
                Some(NewEvent {
                    kind: EventKind::Delete,
                    chat: Some(*chat),
                    topic: None,
                    thread_seq: None,
                    seq: Some(*seq),
                    body,
                    until: None,
                })
            }
            Event::Line {
                chat,
                seq,
                account,
                action,
                account_list,
                saved_at,
                mine,
                ..
            } => {
                let view = lock(&self.shared.view);
                let me = view.account;
                let named = me.is_some_and(|me| account_list.contains(&me));
                let kind = match action {
                    LineAction::Added | LineAction::LetIn if named => EventKind::Added,
                    LineAction::Removed if named => EventKind::Removed,
                    _ => return None,
                };
                if *mine || *saved_at <= self.watermark {
                    return None;
                }
                let mut body = self.chat_fields(&view, *chat);
                body["event"] = json!(kind.name());
                body["by"] = view.person(*account);
                body["seq"] = json!(seq);
                Some(NewEvent {
                    kind,
                    chat: Some(*chat),
                    topic: None,
                    thread_seq: None,
                    seq: Some(*seq),
                    body,
                    until: None,
                })
            }
            Event::Invitation {
                chat,
                invitation: Some(invitation),
            } => {
                let view = lock(&self.shared.view);
                let body = json!({
                    "event": "invitation",
                    "chat": chat.to_string(),
                    "chat_type": chat_type_name(invitation.chat_type),
                    "name": invitation.name,
                    "inviter": view.person(invitation.inviter),
                    "note": invitation.note,
                    "at": time_text(invitation.at),
                });
                Some(NewEvent {
                    kind: EventKind::Invitation,
                    chat: Some(*chat),
                    topic: None,
                    thread_seq: None,
                    seq: Some(u64::try_from(invitation.at).unwrap_or(0)),
                    body,
                    until: None,
                })
            }
            Event::JoinRequest { request } if request.state == RequestState::Waiting => {
                let view = lock(&self.shared.view);
                let mut body = self.chat_fields(&view, request.chat);
                body["event"] = json!("join_request");
                body["sender"] = view.person(request.account);
                body["note"] = json!(request.note);
                body["at"] = json!(time_text(request.at));
                Some(NewEvent {
                    kind: EventKind::JoinRequest,
                    chat: Some(request.chat),
                    topic: None,
                    thread_seq: None,
                    seq: Some(u64::try_from(request.at).unwrap_or(0)),
                    body,
                    until: None,
                })
            }
            _ => None,
        }
    }

    /// A message from someone else, as the event it is: a reaction on this agent's message, an
    /// answer to its question, an ack of its suggestion, or any other content.
    fn message_event(&self, message: &Shown, batch: &[MessageFrame]) -> Option<NewEvent> {
        if message.mine || message.saved_at <= self.watermark || message.content_kind.is_none() {
            return None;
        }
        let pointed = match message.content_kind {
            Some(ContentKind::Reaction) => message.on,
            Some(ContentKind::Answer) => message.answer.as_ref().map(|answer| answer.question),
            Some(ContentKind::Ack) => message.ack.as_ref().map(|ack| ack.suggestion),
            _ => None,
        };
        let kind = match message.content_kind {
            Some(ContentKind::Reaction) => EventKind::Reaction,
            Some(ContentKind::Answer) => EventKind::Answer,
            Some(ContentKind::Ack) => EventKind::Ack,
            _ => EventKind::Message,
        };
        let view = lock(&self.shared.view);
        if kind != EventKind::Message {
            let target = pointed?;
            let row = self.wake_target(batch, message.chat, target);
            let Ok(Some((device, _))) = row else {
                return None;
            };
            if !view.own_device(device) {
                return None;
            }
        }
        let replies_to_me = match message.reply {
            Some(reply) => match self.wake_target(batch, message.chat, reply) {
                Ok(Some((device, _))) => view.own_device(device),
                _ => false,
            },
            None => false,
        };
        let mentions_me = view
            .account
            .is_some_and(|me| message.mentions.contains(&me));
        let mut body = self.chat_fields(&view, message.chat);
        body["event"] = json!(kind.name());
        body["message"] = message_value(&view, message);
        body["mentions_me"] = json!(mentions_me);
        body["replies_to_me"] = json!(replies_to_me);
        Some(NewEvent {
            kind,
            chat: Some(message.chat),
            topic: message.topic,
            thread_seq: message.thread_seq,
            seq: Some(message.seq),
            body,
            until: None,
        })
    }

    /// The chat's fields every event about it carries.
    fn chat_fields(&self, view: &View, chat: Ulid) -> Value {
        let chat_type = view
            .chats
            .get(&chat)
            .map(|chat| chat_type_name(chat.item.chat_type));
        json!({
            "chat": chat.to_string(),
            "chat_type": chat_type,
            "chat_name": view.chat_name(chat),
        })
    }

    fn wake_target(
        &self,
        batch: &[MessageFrame],
        chat: Ulid,
        seq: u64,
    ) -> Result<Option<(Option<Ulid>, i64)>, crate::store::Error> {
        if let Some(row) = batch.iter().find(|row| row.chat == chat && row.seq == seq) {
            return Ok(Some((row.device, row.server_saved_at.unwrap_or(0))));
        }
        lock(&self.shared.store).message_row(chat, seq)
    }

    // ---------------------------------------------------------------------------------------------
    // The index
    // ---------------------------------------------------------------------------------------------

    /// With `[search] plain` off, drops any message the index still holds. On, notes what is still
    /// to be indexed, opened once the agent is ready.
    fn prepare_index(&mut self) {
        if !self.shared.plain {
            if self.covered.messages > 0 {
                let mut index = lock(&self.shared.index);
                index.delete_messages();
                self.covered.messages = 0;
                if let Err(error) = index.commit(self.covered) {
                    tracing::error!(error = %error, "could not empty the index of messages");
                }
            }
            return;
        }
        let chats = lock(&self.shared.store).chats_after(self.covered.messages);
        match chats {
            Ok(chat_list) => {
                for chat in chat_list {
                    self.reindex.push_back((chat, self.covered.messages));
                }
            }
            Err(error) => tracing::error!(error = %error, "could not read the archive"),
        }
    }

    /// Opens the next chat's rows not yet in the index, a page at a time.
    fn reindex_next(&mut self) {
        if self.opening.is_some() || !lock(&self.shared.view).ready {
            return;
        }
        while let Some((chat, after)) = self.reindex.front().copied() {
            let rows = lock(&self.shared.store).rows_after(chat, after, REINDEX_PAGE);
            match rows {
                Ok(rows) if !rows.message_list.is_empty() => {
                    let mut newest = after;
                    for message in &rows.message_list {
                        newest = newest.max(message.server_saved_at.unwrap_or(after));
                    }
                    if rows.message_list.len() < usize::try_from(REINDEX_PAGE).unwrap_or(0)
                        || newest <= after
                    {
                        self.reindex.pop_front();
                    } else if let Some(front) = self.reindex.front_mut() {
                        front.1 = newest;
                    }
                    self.opening = Some(Opening {
                        chat,
                        rows: Some(rows),
                        reply: None,
                        event_list: Vec::new(),
                    });
                    self.later.push_back(Input::Command {
                        command: Command::OpenChat { chat },
                    });
                    return;
                }
                _ => {
                    self.reindex.pop_front();
                }
            }
        }
    }

    fn index_event(&mut self, event: &Event) {
        if matches!(event, Event::ChatReady { .. } | Event::Online) {
            self.reindex_next();
            return;
        }
        let mut index = lock(&self.shared.index);
        match event {
            Event::Message { message } => {
                if message.content_kind == Some(ContentKind::Reaction) {
                    return;
                }
                let title = message.graph.as_deref().and_then(graph_title);
                let text = match (title, &message.text) {
                    (Some(title), Some(caption)) => format!("{}\n{}", title.0, caption.0),
                    (Some(text), None) | (None, Some(text)) => text.0.clone(),
                    (None, None) => return,
                };
                let added = index.put(&Document {
                    kind: DocKind::Message,
                    chat: Some(message.chat),
                    seq: Some(message.seq),
                    note: None,
                    sender: message.account,
                    topic: message.topic,
                    thread: message.thread_seq,
                    at: message.saved_at,
                    text,
                });
                if let Err(error) = added {
                    tracing::error!(error = %error, "could not index a message");
                }
                self.covered.messages = self.covered.messages.max(message.saved_at);
                self.index_dirty = true;
            }
            Event::Edited {
                message,
                target_seq,
            } => {
                let Some(text) = &message.text else {
                    return;
                };
                let added = index.put(&Document {
                    kind: DocKind::Message,
                    chat: Some(message.chat),
                    seq: Some(*target_seq),
                    note: None,
                    sender: message.account,
                    topic: message.topic,
                    thread: message.thread_seq,
                    at: message.saved_at,
                    text: text.0.clone(),
                });
                if let Err(error) = added {
                    tracing::error!(error = %error, "could not index an edit");
                }
                self.index_dirty = true;
            }
            Event::Deleted {
                chat, target_seq, ..
            } => {
                index.delete(Some(*chat), Some(*target_seq), None);
                self.index_dirty = true;
            }
            Event::Removed { chat, seq } => {
                index.delete(Some(*chat), Some(*seq), None);
                self.index_dirty = true;
            }
            _ => {}
        }
    }

    fn commit_index(&mut self) {
        let mut index = lock(&self.shared.index);
        let mut covered = self.covered;
        covered.notes = index.covered().notes;
        if let Err(error) = index.commit(covered) {
            tracing::error!(error = %error, "could not commit the index");
        }
        self.index_dirty = false;
        self.last_commit = std::time::Instant::now();
    }
}

fn stored_file(directory: &Path, job: Ulid, suffix: &str) -> PathBuf {
    directory
        .join("chats")
        .join(".transfers")
        .join(format!("{job}.{suffix}"))
}

fn file_error(error: io::Error) -> StorageError {
    match error.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => StorageError::Full,
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            StorageError::PermissionDenied
        }
        io::ErrorKind::ResourceBusy | io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted => {
            StorageError::Busy
        }
        io::ErrorKind::NotFound => StorageError::SourceMissing,
        io::ErrorKind::UnexpectedEof => StorageError::SourceChanged,
        _ => StorageError::Io,
    }
}

fn transfer_directory(directory: &Path) -> PathBuf {
    directory.join("chats").join(".transfers")
}

fn source_file(directory: &Path, source: &str) -> Result<File, StorageError> {
    let root = directory.canonicalize().map_err(file_error)?;
    let path = directory.join(source).canonicalize().map_err(file_error)?;
    if !path.starts_with(root.join("tmp")) && !path.starts_with(root.join("chats")) {
        return Err(StorageError::PermissionDenied);
    }
    if path.starts_with(transfer_directory(&root)) {
        return Err(StorageError::PermissionDenied);
    }
    File::open(path).map_err(file_error)
}

fn sync_directory(path: &Path) -> Result<(), StorageError> {
    File::open(path)
        .and_then(|file| file.sync_all())
        .map_err(file_error)
}

fn remove_file(path: &Path) -> Result<(), StorageError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(file_error(error)),
    }
}

fn store_file(
    directory: &Path,
    request: FileStoreRequest,
) -> Result<FileStoreResult, StorageError> {
    let folder = transfer_directory(directory);
    match request {
        FileStoreRequest::Clear => {
            if folder.exists() {
                fs::remove_dir_all(&folder).map_err(file_error)?;
                sync_directory(&directory.join("chats"))?;
            }
            return Ok(FileStoreResult::Done);
        }
        FileStoreRequest::Remove { job } => {
            for suffix in ["partial", "ready", "stage", "next"] {
                remove_file(&stored_file(directory, job, suffix))?;
            }
            if folder.is_dir() {
                sync_directory(&folder)?;
            }
            return Ok(FileStoreResult::Done);
        }
        _ => {}
    }
    if !folder.is_dir() {
        fs::create_dir_all(&folder).map_err(file_error)?;
        sync_directory(&directory.join("chats"))?;
        sync_directory(directory)?;
    }
    match request {
        FileStoreRequest::Stage { job, source, size } => {
            let staged = stored_file(directory, job, "stage");
            if staged.metadata().is_ok_and(|file| file.len() == size) {
                sync_directory(&folder)?;
                return Ok(FileStoreResult::Done);
            }
            let input = source_file(directory, &source.0)?;
            let next = stored_file(directory, job, "next");
            let mut output = File::create(&next).map_err(file_error)?;
            let copied = io::copy(&mut input.take(size.saturating_add(1)), &mut output)
                .map_err(file_error)?;
            if copied != size {
                return Err(StorageError::SourceChanged);
            }
            output.sync_all().map_err(file_error)?;
            fs::rename(next, staged).map_err(file_error)?;
        }
        FileStoreRequest::Read {
            job,
            source,
            offset,
            length,
            size,
        } => {
            if offset > size || length > size - offset {
                return Err(StorageError::SourceChanged);
            }
            let mut input = match source {
                Some(source) => source_file(directory, &source.0)?,
                None => File::open(stored_file(directory, job, "stage")).map_err(file_error)?,
            };
            if input.metadata().map_err(file_error)?.len() != size {
                return Err(StorageError::SourceChanged);
            }
            let mut bytes =
                vec![0; usize::try_from(length).map_err(|_| StorageError::SourceChanged)?];
            input.seek(SeekFrom::Start(offset)).map_err(file_error)?;
            input.read_exact(&mut bytes).map_err(file_error)?;
            return Ok(FileStoreResult::Read {
                bytes: Bytes(bytes),
            });
        }
        FileStoreRequest::Write { job, offset, bytes } => {
            let mut output = OpenOptions::new()
                .write(true)
                .truncate(false)
                .create(true)
                .open(stored_file(directory, job, "partial"))
                .map_err(file_error)?;
            output.seek(SeekFrom::Start(offset)).map_err(file_error)?;
            output.write_all(&bytes.0).map_err(file_error)?;
            output.sync_all().map_err(file_error)?;
        }
        FileStoreRequest::Finalize { job, size } => {
            let ready = stored_file(directory, job, "ready");
            if !ready.metadata().is_ok_and(|file| file.len() == size) {
                let partial = stored_file(directory, job, "partial");
                if !partial.metadata().is_ok_and(|file| file.len() == size) {
                    return Err(StorageError::Corrupt);
                }
                fs::rename(partial, ready).map_err(file_error)?;
            }
        }
        FileStoreRequest::Promote { job, size } => {
            let ready = stored_file(directory, job, "ready");
            if !ready.metadata().is_ok_and(|file| file.len() == size) {
                let staged = stored_file(directory, job, "stage");
                let info = staged.metadata().map_err(file_error)?;
                if info.len() != size {
                    return Err(StorageError::Corrupt);
                }
                fs::rename(staged, ready).map_err(file_error)?;
            }
        }
        FileStoreRequest::Clear | FileStoreRequest::Remove { .. } => unreachable!(),
    }
    sync_directory(&folder)?;
    Ok(FileStoreResult::Done)
}

/// The socket, REST and timer tasks' channel into the driver.
pub struct Inbox(mpsc::UnboundedReceiver<Inner>);
