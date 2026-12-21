//! A device's whole flow, the same for every client, so web and Android share one implementation.
//!
//! **It does no I/O.** One [`Client`] value and one [`Client::step`] function: a command from the
//! person, a server frame, a REST reply, a finished save or the timer goes in, with the time. Frames
//! to send, REST requests, events to show, snapshots to save and "wake me at T" come out. The
//! platform does the fetching, the socket, the storage and the timer.
//!
//! **It keeps no timeline.** Each opened message, edit or delete goes out as an event, and the
//! platform keeps what it shows, keyed by chat and sequence id, since a page and a live frame can
//! carry the same message. It holds the chat list's state, the queue and the MLS state.
//!
//! **Nothing is lost to a bad connection.** Each chat keeps the last sequence id handled with nothing
//! missing below it, and what was missed is paged forward from there. What was sent and not answered
//! is matched by its signature in those pages, and resent only if absent. Requests the client makes
//! by itself retry with a growing wait, and what needs the socket waits for it.
//!
//! **A commit waits for its snapshot.** It is built, saved, and only sent once the platform says the
//! save finished. A failed save drops it, so a commit never leaves without its state on disk.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroize;

use crate::call::{BASE_LEN, CallIndex, CallKey, RecordingKey};
use crate::file::{self, DownloadLimits, FileInfo};
use crate::graph::Graph;
use base64ct::{Base64UrlUnpadded, Encoding};

use crate::mls::{
    AccountKey, Device, DeviceRecord, InviteKey, MlsError, agent_bootstrap_payload,
    sign_revocation, stamp_account_key, stamp_invite_key, verify_logout, verify_message,
    verify_revocation,
};
use crate::protocol::{
    AccountBrief, AccountInfo, AccountKeysBody, AccountListReply, AccountReply, Ack, ActionKind,
    AgentBootstrap, AgentCapabilities, AgentClaims, AgentEndBody, AgentEndTarget, AgentItem,
    AgentListReply, AgentLoginBody, AgentProvision, AgentStatement, AgentTokenReply, Answer, Bytes,
    CallBody, CallEvent, CallEventKind, CallOutcome, CallText, CaptchaAnswer, CaptchaReply,
    ChallengeBody, ChallengeReply, ChatAction, ChatDevice, ChatDeviceListReply, ChatEvent,
    ChatFolders, ChatItem, ChatOptions, ChatProfileBody, ChatProfileItem, ChatProfilePlain,
    ChatReply, ChatRole, ChatType, ClaimBody, ClientFrame, CommitAction, ContentKind, CountReply,
    CreateAgentBody, CreateChatBody, CreateChatSuggestion, CreateFileBody, CreateGroupBody,
    CreateTopicBody, CreatedAgentReply, DeviceProof, DeviceReply, DevicesReply, DirectStart,
    DraftBody, DraftItem, EmptyReply, FeaturesReply, FileReply, FileStatusReply, FindableBody,
    FindableItem, FolderItem, FolderSuggestion, FoundChat, GENERAL_TOPIC, GroupInfoReply, Header,
    InvitationItem, InvitationPlain, InvitationShown, InviteStatement, KeyPackageItem,
    KeyPackageListReply, KeyPackagesBody, Kind, KvChange, KvItem, LineAction, LineBody, LoginBody,
    LoginReply, MarkItem, MemberItem, MemberListReply, MessageFrame, NamesBody, OwnershipInvite,
    OwnershipOfferChat, PhotoReply, PresenceItem, ProfileBody, ProfileKeyItem, ProfileKeyShare,
    ProfileLink, ProfilePhoto, ProfileReply, PutProfileBody, Question, RefusedReply, RegisterBody,
    RegisterDeviceBody, RequestItem, RequestListReply, RequestState, ScriptClaim,
    ScriptClaimAction, SendFrame, ServerFrame, SetupBody, SetupReply, SignedBody, SignedProfile,
    StickerListReply, StickerPack, Suggestion, SyncPosition, TimesItem, TopicItem, TopicName,
    TopicOptionsBody, TopicProfileItem, TopicProfilePlain, TopicsBody, UpdateAgentBody,
    VersionReply, WelcomeItem, WrapEntry, WrapItem, WrapListReply, call_text_header,
};
use crate::queue::{
    InboxPriority, InboxRecord, Level, OutboxPriority, OutboxRecord, Queue, Target,
};
use crate::seed::{self, AccountKeys};
use crate::ulid::Ulid;

/// How many key packages a device keeps on the server.
const KEY_PACKAGES: u64 = 10;
/// The waits before each retry, the last repeating: the connection, background requests, a lost
/// join and a failing save.
const RETRY_MS: [i64; 6] = [1_000, 2_000, 4_000, 8_000, 16_000, 30_000];
/// How many messages one read of the archive asks for, when a chat opens or scrolls up.
const PAGE: u32 = 50;
/// How many rows one read of the archive asks for while a search scans it.
const SCAN_ROWS: u32 = 200;
/// How many found messages a search hands over before it stops and waits for more to be asked,
/// chosen by the author.
const SEARCH_HITS: usize = 20;
/// A profile's bio, in characters, and its links, each name and address in characters. See the
/// root AGENTS.md.
const BIO_CHARS: usize = 140;
/// An agent's activity text, chosen by the author, so a modified sender cannot flood the folded list.
const ACTIVITY_CHARS: usize = 140;
const LINKS: usize = 3;
const LINK_NAME_CHARS: usize = 32;
const LINK_URL_CHARS: usize = 512;
/// A group's or channel's name, after trimming, as a display name's.
const CHAT_NAME_CHARS: usize = 64;
/// A topic's name, after trimming, as a folder's.
const TOPIC_NAME_CHARS: usize = 32;
/// A group's, channel's or topic's rules, in Unicode characters.
const RULES_CHARS: usize = 2000;
/// An invitation's note from its inviter.
const INVITE_NOTE_CHARS: usize = 500;

/// Text that must never be printed: a password, the words, a token or a message. Wiped when
/// dropped, and its `Debug` shows nothing of it.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

/// An agent's script request after its message has been opened.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptRequest {
    pub api_version: u32,
    pub title: Secret,
    pub preview: Secret,
    pub source: Secret,
    /// The earlier request's sequence in the same direct chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_request: Option<u64>,
}

impl ScriptRequest {
    fn valid(&self) -> bool {
        self.api_version > 0
            && !self.title.0.trim().is_empty()
            && !self.source.0.trim().is_empty()
            && self.previous_request != Some(0)
    }
}

/// A script's single terminal observation, delivered as a normal message.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptResult {
    pub request: u64,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub action_list: Vec<serde_json::Value>,
}

/// The interpreter API described and requested by current devices.
pub const SCRIPT_API_VERSION: u32 = 1;

#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptCapabilityStatus {
    Supported,
    Unsupported,
}

#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptFunctionState {
    Allowed,
    Asks,
    Denied,
    Unavailable,
}

#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptFunction {
    pub name: String,
    pub signature: String,
    pub docs: String,
    pub state: ScriptFunctionState,
}

/// Discovery is one content kind. The sender device comes from the signed message.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ScriptCapability {
    Request {
        api_version: u32,
    },
    Response {
        api_version: u32,
        request: u64,
        status: ScriptCapabilityStatus,
        function_list: Vec<ScriptFunction>,
    },
}

impl ScriptCapability {
    fn valid(&self) -> bool {
        match self {
            Self::Request { api_version } => *api_version > 0,
            Self::Response {
                api_version,
                request,
                status,
                function_list,
            } => {
                *api_version > 0
                    && *request > 0
                    && (*status == ScriptCapabilityStatus::Supported || function_list.is_empty())
                    && function_list.iter().all(|function| {
                        !function.name.trim().is_empty()
                            && !function.signature.trim().is_empty()
                            && !function.docs.trim().is_empty()
                    })
            }
        }
    }
}

impl fmt::Debug for ScriptResult {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ScriptResult")
            .field("request", &self.request)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Secret({} bytes)", self.0.len())
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// How this client proves its session, set when it is made. A browser uses the cookie and never
/// sees a token. Anything else gets the token and sends it as `Bearer`.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Auth {
    Cookie,
    Token,
}

/// What a device says about itself when it registers. Claims, since any of it can be faked.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Platform {
    /// 0 desktop, 1 mobile.
    pub platform: i64,
    pub os: String,
    pub os_version: String,
    #[serde(default)]
    pub web_platform: Option<String>,
    #[serde(default)]
    pub web_platform_version: Option<String>,
}

/// What an edit or delete points at: a stored message, or one of this client's still waiting.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pointer {
    Seq(u64),
    Local(u64),
    Queued(Ulid),
}

/// A picture's small pixels, from which core makes its BlurHash.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    #[serde(with = "serde_bytes")]
    #[cfg_attr(feature = "wasm", tsify(type = "Uint8Array"))]
    pub rgba: Vec<u8>,
}

/// A new photo for a group or channel: a square JPEG, and its small pixels for the BlurHash.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhotoInput {
    #[serde(with = "serde_bytes")]
    #[cfg_attr(feature = "wasm", tsify(type = "Uint8Array"))]
    pub jpeg: Vec<u8>,
    pub thumbnail: Thumbnail,
}

/// One file to send. The platform holds its bytes as `handle`, its own number, and core asks for
/// them chunk by chunk. `kind` is voice, image, music, video, doc or file, and `size` its real size.
/// Music is an MP3 only, whose type is `audio/mpeg`: its `title`, `artist` and `duration` in
/// milliseconds come from its tags, and its cover goes as `thumbnail`, with `width` and `height`.
/// Voice can carry its duration in milliseconds and a waveform of 64 amplitude samples.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileSpec {
    pub handle: u64,
    pub kind: ContentKind,
    pub name: String,
    #[serde(rename = "type")]
    pub mime: String,
    pub size: u64,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub thumbnail: Option<Thumbnail>,
    /// An image's or video's own text, in a bundle.
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub duration: Option<u64>,
    #[serde(default)]
    pub waveform: Option<Vec<u8>>,
}

/// One of this account's settings, opened: its name and its JSON value. Every value is sealed under
/// the profile key, and `lang`, `theme`, `recent.stickers` and `recent.reactions` are checked here.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting {
    pub key: String,
    #[cfg_attr(feature = "wasm", tsify(type = "unknown"))]
    pub value: serde_json::Value,
}

/// One group of [`Event::Emoji`], in Unicode's order.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmojiGroup {
    /// `smileys_and_emotion`, `people_and_body`, `animals_and_nature`, `food_and_drink`,
    /// `travel_and_places`, `activities`, `objects`, `symbols` or `flags`.
    pub group: String,
    pub emoji_list: Vec<EmojiItem>,
}

/// One emoji a reaction may be, with what a search matches: its English name and shortcodes.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmojiItem {
    pub emoji: String,
    pub name: String,
    pub shortcode_list: Vec<String>,
    /// Its skin tones, without the emoji itself, and empty when it has none.
    pub tone_list: Vec<String>,
}

/// The most recent stickers `recent.stickers` holds, newest first.
pub const RECENT_STICKERS: usize = 20;
/// The most recent reactions `recent.reactions` holds, newest first.
pub const RECENT_REACTIONS: usize = 8;

/// A setting's name, as the server takes it: 1 to 64 of a-z, 0-9, _ and .
fn setting_name_fits(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_' || byte == b'.'
        })
}

/// Whether a chat is a group or a channel, which have roles, topics and the rest.
fn grouped(chat_type: ChatType) -> bool {
    matches!(chat_type, ChatType::Group | ChatType::Channel)
}

/// Whether a setting is left unsealed because the server acts on it: whether others may add this
/// account to a group or a channel straight in.
fn unsealed(key: &str) -> bool {
    matches!(key, "privacy.add.group" | "privacy.add.channel")
}

/// Whether a setting's value is one this client may keep: the ones it knows are checked, and any
/// other is any JSON.
fn setting_fits(setting: &Setting) -> bool {
    let value = &setting.value;
    let strings = |most: usize| match value.as_array() {
        Some(list) => {
            list.len() <= most
                && list
                    .iter()
                    .all(|item| item.as_str().is_some_and(|text| !text.is_empty()))
        }
        None => false,
    };
    setting_name_fits(&setting.key)
        && match setting.key.as_str() {
            "lang" => matches!(value.as_str(), Some("en" | "fa")),
            "theme" => matches!(value.as_str(), Some("light" | "dark" | "system")),
            "recent.stickers" => {
                strings(RECENT_STICKERS)
                    && value.as_array().is_some_and(|list| {
                        list.iter()
                            .all(|item| item.as_str().and_then(|id| Ulid::parse(id).ok()).is_some())
                    })
            }
            "recent.reactions" => strings(RECENT_REACTIONS),
            "privacy.add.group" | "privacy.add.channel" => {
                matches!(value.as_str(), Some("everyone" | "nobody"))
            }
            _ => true,
        }
}

/// `newer` on top of `older`: a key set or removed in `newer` wins.
fn merge_change(older: Option<KvChange>, newer: KvChange) -> KvChange {
    let Some(mut merged) = older else {
        return newer;
    };
    for item in newer.set {
        merged.remove.retain(|key| *key != item.key);
        merged.set.retain(|kept| kept.key != item.key);
        merged.set.push(item);
    }
    for key in newer.remove {
        merged.set.retain(|kept| kept.key != key);
        if !merged.remove.contains(&key) {
            merged.remove.push(key);
        }
    }
    merged
}

/// Applies a change to sealed settings kept sorted by name.
fn apply_change(kv: &mut Vec<KvItem>, set: &[KvItem], remove: &[String]) {
    kv.retain(|item| !remove.contains(&item.key));
    for item in set {
        match kv.binary_search_by(|kept| kept.key.cmp(&item.key)) {
            Ok(at) => kv[at] = item.clone(),
            Err(at) => kv.insert(at, item.clone()),
        }
    }
}

/// What the person does.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    /// Registers, then logs in.
    SignUp {
        username: String,
        password: Secret,
        #[serde(default)]
        display_name: Option<String>,
        #[serde(default)]
        captcha: Option<CaptchaAnswer>,
    },
    LogIn {
        username: String,
        password: Secret,
        #[serde(default)]
        captcha: Option<CaptchaAnswer>,
    },
    /// An agent logs in with the token its owner was shown, then answers [`Event::NeedWords`] with
    /// [`Command::Restore`]. A session that ends logs in again with it, by itself.
    LogInAgent {
        token: Secret,
    },
    /// The owner makes an agent with its initial MLS device, ready to receive before first login.
    /// Answered with [`Event::AgentCreated`], whose token and words are shown once.
    CreateAgent {
        username: String,
        display_name: String,
        #[serde(default)]
        permission_list: Vec<String>,
        #[serde(default)]
        admin: bool,
    },
    /// The owner's agents, answered with [`Event::Agents`].
    Agents,
    /// Changes an agent's display name, ticks or admin, then answers with [`Event::Agents`].
    UpdateAgent {
        agent: Ulid,
        #[serde(default)]
        display_name: Option<String>,
        #[serde(default)]
        permission_list: Option<Vec<String>>,
        #[serde(default)]
        admin: Option<bool>,
    },
    /// A new token for an agent, its device ended with a statement signed with the agent's words,
    /// which are never kept. Answered with [`Event::AgentToken`].
    RenewAgentToken {
        agent: Ulid,
        words: Secret,
    },
    /// No token for an agent until a renew, its device ended the same way.
    RevokeAgentToken {
        agent: Ulid,
        words: Secret,
    },
    /// Disables an agent for good: its token and device end, and it leaves every group and channel.
    DisableAgent {
        agent: Ulid,
        words: Secret,
    },
    /// An agent's bio and links, keeping its photo, signed by this device. Its profile must have
    /// loaded, which [`Command::Agents`] asks for.
    AgentProfile {
        agent: Ulid,
        #[serde(default)]
        bio: Option<String>,
        #[serde(default)]
        link_list: Vec<ProfileLink>,
    },
    /// A new photo for an agent, as [`Command::SetPhoto`] is for this account.
    AgentPhoto {
        agent: Ulid,
        #[serde(with = "serde_bytes")]
        #[cfg_attr(feature = "wasm", tsify(type = "Uint8Array"))]
        jpeg: Vec<u8>,
        thumbnail: Thumbnail,
    },
    /// A new captcha image, for the one under the password.
    Captcha,
    /// The one-time link's token, from after the `#`, then logs in.
    Setup {
        token: Secret,
        password: Secret,
        #[serde(default)]
        captcha: Option<CaptchaAnswer>,
    },
    /// New words to show, 12 or 24. Nothing keeps them.
    GenerateWords {
        count: usize,
    },
    /// The words for an account that has none yet.
    SetWords {
        words: Secret,
    },
    /// The words of an account that has them, on a new device.
    Restore {
        words: Secret,
    },
    ChatList,
    /// Its newest page.
    OpenChat {
        chat: Ulid,
    },
    /// The page below the oldest loaded.
    LoadOlder {
        chat: Ulid,
    },
    /// A direct chat, or with your own account, your self chat.
    StartChat {
        account: Ulid,
    },
    Search {
        text: String,
    },
    /// Looks through this device's archive for messages holding `text`, newest first, and stops
    /// after a page of hits, handed over as [`Event::MessageHits`]. Replaces any search under way.
    SearchMessages {
        text: Secret,
    },
    /// The next page of the search under way, older than the last.
    SearchOlder,
    /// `reply` names the message answered, by its sequence id or its pending local id. The message
    /// then waits for that id if it has none yet, and carries it inside its encryption.
    SendText {
        chat: Ulid,
        text: Secret,
        #[serde(default)]
        reply: Option<Pointer>,
        /// A group's or channel's topic, none for General.
        #[serde(default)]
        topic: Option<Ulid>,
        /// The main-list message whose thread this goes in.
        #[serde(default)]
        thread: Option<u64>,
        /// The accounts the text mentions as `@username`, each a member, kept inside the encryption.
        #[serde(default)]
        mentions: Vec<Ulid>,
    },
    /// Text sent on this device by an approved client script.
    SendScriptText {
        chat: Ulid,
        text: Secret,
        #[serde(default)]
        reply: Option<Pointer>,
        /// A group's or channel's topic, none for General.
        #[serde(default)]
        topic: Option<Ulid>,
        /// The main-list message whose thread this goes in.
        #[serde(default)]
        thread: Option<u64>,
        /// The accounts the text mentions as `@username`, each a member, kept inside the encryption.
        #[serde(default)]
        mentions: Vec<Ulid>,
    },
    /// One file, or several images and videos as a bundle, with an optional caption. Each goes up
    /// first, and the message joins the queue once all are up.
    SendFiles {
        chat: Ulid,
        files: Vec<FileSpec>,
        #[serde(default)]
        text: Option<Secret>,
        #[serde(default)]
        topic: Option<Ulid>,
        #[serde(default)]
        thread: Option<u64>,
        /// The message it answers.
        #[serde(default)]
        reply: Option<Pointer>,
    },
    /// Like `SendFiles`, with platform-owned staged bytes and durable checkpoints.
    SendFilesRetained {
        chat: Ulid,
        files: Vec<FileSpec>,
        #[serde(default)]
        text: Option<Secret>,
        #[serde(default)]
        topic: Option<Ulid>,
        #[serde(default)]
        thread: Option<u64>,
        #[serde(default)]
        reply: Option<Pointer>,
    },
    /// A durable message with either one attachment or an album. Separate messages in the same
    /// picker selection share a batch id.
    SendAttachments {
        chat: Ulid,
        files: Vec<AttachmentSource>,
        #[serde(default)]
        text: Option<Secret>,
        #[serde(default)]
        topic: Option<Ulid>,
        #[serde(default)]
        thread: Option<u64>,
        #[serde(default)]
        reply: Option<Pointer>,
        #[serde(default)]
        batch: Option<Ulid>,
    },
    /// Resume after the platform checked its synced archive for the uploaded file IDs.
    ResumeUpload {
        handle: u64,
        checkpoint: Bytes,
    },
    /// Tests a page of archive rows for an already-sent attachment without changing the timeline.
    MatchFiles {
        handle: u64,
        chat: Ulid,
        files: Vec<Ulid>,
        rows: Vec<MessageFrame>,
    },
    /// Fetches a file into the platform's `handle`, chunk by chunk, each opened here.
    Download {
        file: FileInfo,
        handle: u64,
    },
    DownloadRetained {
        file: FileInfo,
        handle: u64,
    },
    ResumeDownload {
        handle: u64,
        checkpoint: Bytes,
        done: u64,
    },
    /// A file message's edit holds the files it keeps in `files`, and names those it drops in
    /// `remove`.
    Edit {
        chat: Ulid,
        target: Pointer,
        text: Secret,
        #[serde(default)]
        files: Vec<FileInfo>,
        #[serde(default)]
        remove: Vec<Ulid>,
    },
    /// Names the target's files in `remove`, so the server deletes them too.
    Delete {
        chat: Ulid,
        target: Pointer,
        #[serde(default)]
        remove: Vec<Ulid>,
    },
    /// Seen up to a message: in the main list, or in a group's or channel's topic or thread.
    Seen {
        chat: Ulid,
        up_to_seq: u64,
        #[serde(default)]
        topic: Option<Ulid>,
        #[serde(default)]
        thread: Option<u64>,
    },
    /// In a channel, typing goes out only inside a thread.
    Typing {
        chat: Ulid,
        on: bool,
        #[serde(default)]
        topic: Option<Ulid>,
        #[serde(default)]
        thread: Option<u64>,
    },
    /// Keeps this chat's draft, or clears it with none. Nothing is queued: a draft is best effort,
    /// and one the connection could not carry is dropped, as the next change replaces it.
    Draft {
        chat: Ulid,
        draft: Option<Draft>,
    },
    /// A new folder's id, from the server, answered as [`Event::FolderId`]. It saves nothing: the
    /// folder is saved with the [`Command::Folders`] that names it, within 5 minutes.
    FolderId,
    /// This account's whole arrangement of folders, with plain names: only a changed name is sealed
    /// again. Shown at once as [`Event::Folders`], and kept until the server takes it, so one made
    /// offline goes on the next connection and wins over what other devices did meanwhile. One the
    /// server refuses goes back to the server's, with an [`Event::Error`] saying why.
    Folders {
        folder_list: Vec<Folder>,
        default: Ulid,
    },
    /// When each other member received and saw one message, answered as [`Event::Times`], a page at
    /// a time: `after` is the last account of the page before.
    Times {
        chat: Ulid,
        seq: u64,
        after: Option<Ulid>,
    },
    /// The app came on screen or left it, or an agent's trouble began or cleared. Kept, sent as
    /// `presence` now if connected, and on every connection as its first frame. `text` is sealed
    /// here under the account's profile key.
    InApp {
        in_app: bool,
        #[serde(default)]
        trouble: bool,
        #[serde(default)]
        text: Option<String>,
    },
    /// The agent is starting or finishing its observation loop.
    AgentBusy {
        busy: bool,
    },
    /// Someone's presence, asked once, for a person sharing no chat: answered as
    /// [`Event::Presence`].
    PresenceOf {
        account: Ulid,
    },
    /// Changes this account's settings: each value sealed here, shown at once as [`Event::Kv`], and
    /// kept until the server takes it. The server wins: a change it refuses as based on an older
    /// version gives way to its set.
    Kv {
        #[serde(default)]
        set: Vec<Setting>,
        #[serde(default)]
        remove: Vec<String>,
    },
    Devices,
    /// Needs the words, from any device.
    Terminate {
        device: Ulid,
        words: Secret,
    },
    LogOut,
    /// Retry the connection and anything waiting to retry, now. A socket still up is reported
    /// with `Online` again, and syncs.
    NetworkBack,
    /// Starts a call: one message, whose delivery rings the others. It says what the caller has on.
    StartCall {
        chat: Ulid,
        video: bool,
        voice: bool,
        #[serde(default)]
        record: bool,
    },
    /// Declines a ringing call, without joining it.
    DeclineCall {
        chat: Ulid,
        call_seq: u64,
    },
    /// Joins a call: [`Output::JoinCall`] hands the platform's call code where to connect and the
    /// key. One call at a time.
    JoinCall {
        chat: Ulid,
        call_seq: u64,
        #[serde(default)]
        record: bool,
    },
    LeaveCall {
        chat: Ulid,
    },
    /// Opens the encrypted rows of one call handed over by the platform's local archive.
    OpenCallArchive {
        chat: Ulid,
        call_seq: u64,
        call_list: Vec<CallEvent>,
    },
    CloseCallArchive,
    /// Text typed in the joined call, sealed here and sent on the device's `text` track.
    CallText {
        chat: Ulid,
        call_seq: u64,
        text: Secret,
    },
    /// One of the server's stickers, by its id, sealed so the server never sees which.
    SendSticker {
        chat: Ulid,
        sticker: Ulid,
        #[serde(default)]
        reply: Option<Pointer>,
        #[serde(default)]
        topic: Option<Ulid>,
        #[serde(default)]
        thread: Option<u64>,
    },
    /// What an agent is doing, one step's intention for this chat: `{"text"}`, 1 to 140 characters.
    SendActivity {
        chat: Ulid,
        text: String,
        #[serde(default)]
        topic: Option<Ulid>,
        #[serde(default)]
        thread: Option<u64>,
    },
    /// A reaction on a message, refused here unless `emoji` is one the `emojis` crate knows. `on`
    /// is inside the encryption, as a reply's is, and it waits for a pending message's sequence id.
    SendReaction {
        chat: Ulid,
        emoji: String,
        on: Pointer,
        /// The topic of the message it is on, none for General, so the server can apply the
        /// topic's own rules.
        #[serde(default)]
        topic: Option<Ulid>,
        /// The main-list message whose thread the message it is on is in.
        #[serde(default)]
        thread: Option<u64>,
    },
    /// Every emoji a reaction may be, answered as [`Event::Emoji`].
    Emoji,
    /// A tree of questions, with an optional intro. Clients have no screen for it: an agent sends
    /// them. Refused here unless the tree holds together.
    SendQuestion {
        chat: Ulid,
        #[serde(default)]
        text: Option<Secret>,
        question: Question,
        /// The message it answers, a group's or channel's topic, and the thread it goes in.
        #[serde(default)]
        reply: Option<Pointer>,
        #[serde(default)]
        topic: Option<Ulid>,
        #[serde(default)]
        thread: Option<u64>,
    },
    /// A chart with inline CSV and an optional caption, sealed together.
    SendScriptRequest {
        chat: Ulid,
        request: Box<ScriptRequest>,
        #[serde(default)]
        reply: Option<Pointer>,
    },
    SendScriptResult {
        chat: Ulid,
        result: Box<ScriptResult>,
    },
    RequestScriptCapabilities {
        chat: Ulid,
    },
    /// Core queues this after verifying the discovery request.
    ReplyScriptCapabilities {
        chat: Ulid,
        agent: Ulid,
        request: u64,
        api_version: u32,
    },
    SendOwnershipOffer {
        chat: Ulid,
        account: Ulid,
        chat_list: Vec<Ulid>,
    },
    OwnershipOfferStatus {
        chat: Ulid,
        seq: u64,
    },
    AnswerOwnershipOffer {
        chat: Ulid,
        seq: u64,
        accept: bool,
        chat_list: Vec<Ulid>,
    },
    RemoveOwnedPair {
        chat: Ulid,
        chat_list: Vec<Ulid>,
    },
    ScriptClaim {
        chat: Ulid,
        seq: u64,
        action: ScriptClaimAction,
    },
    ScriptClaimStatus {
        chat: Ulid,
        seq: u64,
    },
    SendGraph {
        chat: Ulid,
        graph: Graph,
        #[serde(default)]
        text: Option<Secret>,
        #[serde(default)]
        reply: Option<Pointer>,
        #[serde(default)]
        topic: Option<Ulid>,
        #[serde(default)]
        thread: Option<u64>,
    },
    /// This account's answer. `question` is the question as shown, checked here against the answer
    /// before it goes.
    SendAnswer {
        chat: Ulid,
        question: Question,
        answer: Answer,
    },
    /// Replaces this account's answer, checked the same way.
    EditAnswer {
        chat: Ulid,
        target: Pointer,
        question: Question,
        answer: Answer,
    },
    /// What to do with this chat, with an optional text. Clients have no screen for it: an agent
    /// sends them. Refused here unless its action is a known one that holds together.
    SendSuggestion {
        chat: Ulid,
        #[serde(default)]
        text: Option<Secret>,
        suggestion: Suggestion,
        /// The message it answers, a group's or channel's topic, and the thread it goes in.
        #[serde(default)]
        reply: Option<Pointer>,
        #[serde(default)]
        topic: Option<Ulid>,
        #[serde(default)]
        thread: Option<u64>,
    },
    /// Accepts the suggestion at `seq`, as shown. Its folder is found by its name folded as search
    /// folds, the first in tab order, or made last among the tabs, which needs a connection for its
    /// id. The arrangement is saved as [`Command::Folders`] saves it, and once the server took it the
    /// ack goes, saying what changed. One the server refuses sends no ack, with an
    /// [`Event::Error`] saying why. Nothing to change sends the ack at once.
    AcceptSuggestion {
        chat: Ulid,
        seq: u64,
        suggestion: Suggestion,
    },
    /// Declines the suggestion at `seq`: the ack alone.
    DeclineSuggestion {
        chat: Ulid,
        seq: u64,
    },
    /// The server's sticker packs, answered as [`Event::Stickers`].
    Stickers,
    /// One sticker's WebP, answered as [`Event::StickerImage`].
    StickerImage {
        sticker: Ulid,
    },
    /// An account's profile, answered as [`Event::Profile`]: at once with what this device knows,
    /// and again once the server's is opened.
    Profile {
        account: Ulid,
    },
    /// The photo a shown profile names, opened, answered as [`Event::Photo`].
    Photo {
        account: Ulid,
    },
    /// This account's bio and links, keeping its photo. Checked here before it goes.
    SaveProfile {
        #[serde(default)]
        bio: Option<String>,
        #[serde(default)]
        link_list: Vec<ProfileLink>,
    },
    /// A new photo for this account: a square JPEG, and its small pixels for the BlurHash. It goes
    /// up sealed, then the profile names it, and the old one is deleted.
    SetPhoto {
        #[serde(with = "serde_bytes")]
        #[cfg_attr(feature = "wasm", tsify(type = "Uint8Array"))]
        jpeg: Vec<u8>,
        thumbnail: Thumbnail,
    },
    RemovePhoto,
    /// This account's display name, username or both. A new username needs the password.
    SetNames {
        #[serde(default)]
        display_name: Option<String>,
        #[serde(default)]
        username: Option<String>,
        #[serde(default)]
        password: Option<Secret>,
    },
    /// Creates a group or channel with this account as its sole owner.
    CreateChat {
        chat_type: ChatType,
        username: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        bio: Option<String>,
        #[serde(default)]
        link_list: Vec<ProfileLink>,
        #[serde(default)]
        rules: Option<String>,
        /// Unset takes the server's default.
        #[serde(default)]
        topics: Option<bool>,
        /// Listed in the directory under its name and bio, which the server then reads.
        #[serde(default)]
        findable: bool,
        /// Whether plain members may add people is `member.add` in `options.allow`.
        #[serde(default)]
        options: ChatOptions,
    },
    /// A new photo for a group or channel, which mirrors [`Command::SetPhoto`]: it goes up sealed
    /// as one of the chat's files, then the profile names it, and the old one is removed.
    ChatPhoto {
        chat: Ulid,
        #[serde(with = "serde_bytes")]
        #[cfg_attr(feature = "wasm", tsify(type = "Uint8Array"))]
        jpeg: Vec<u8>,
        thumbnail: Thumbnail,
    },
    /// The photo a group's or channel's shown profile names, opened, answered as
    /// [`Event::ChatPhoto`].
    ChatPhotoGet {
        chat: Ulid,
    },
    /// Adds accounts to a group or channel in one commit, each of their devices with a key package.
    /// Anyone added by invitation only is invited instead, with `note` sealed in the invitation.
    AddMembers {
        chat: Ulid,
        account_list: Vec<Ulid>,
        #[serde(default)]
        note: Option<String>,
    },
    /// Takes accounts out of a group or channel in one commit.
    RemoveMembers {
        chat: Ulid,
        account_list: Vec<Ulid>,
    },
    /// Makes a member an owner, a moderator or a plain member, by an owner, on the server alone.
    SetRole {
        chat: Ulid,
        account: Ulid,
        role: ChatRole,
    },
    /// Leaves a group or channel: at once on the server, and the next member online commits it.
    Leave {
        chat: Ulid,
    },
    /// Removes a whole group or channel for everyone, by an owner.
    RemoveChat {
        chat: Ulid,
    },
    /// Asks to join a findable group or channel, with a note the server reads.
    AskToJoin {
        chat: Ulid,
        #[serde(default)]
        note: Option<String>,
    },
    CancelAsk {
        chat: Ulid,
    },
    /// Lets a join request in: an add, by someone who may add people.
    LetIn {
        chat: Ulid,
        account: Ulid,
    },
    DeclineAsk {
        chat: Ulid,
        account: Ulid,
    },
    /// A chat's pending join requests, answered as [`Event::Requests`].
    Requests {
        chat: Ulid,
    },
    /// Accepts or declines this account's invitation. Accepting joins by external commit, with the
    /// inviter's signed invitation.
    AnswerInvite {
        chat: Ulid,
        accept: bool,
    },
    /// Creates a topic with its complete initial profile and settings.
    CreateTopic {
        chat: Ulid,
        topic: Ulid,
        name: String,
        bio: Option<String>,
        link_list: Vec<ProfileLink>,
        rules: Option<String>,
        #[serde(default)]
        options: TopicOptionsBody,
    },
    /// A group's or channel's members and their roles, answered as [`Event::Members`]. Asked when
    /// its members screen opens; the platform keeps it current from the chat's events.
    Members {
        chat: Ulid,
    },
    /// History rows the platform read from its archive, handed back one [`Event::ChatEvent`] each
    /// with their copies opened, so a History page shows what a delete removed or an edit changed.
    /// Rows of another chat are skipped.
    OpenHistory {
        chat: Ulid,
        event_list: Vec<ChatEvent>,
    },
    /// Whether topics show, and the live topics with their names, in order. A topic left out is
    /// removed with everything in it. Renames update the topics' sealed profiles.
    Topics {
        chat: Ulid,
        on: bool,
        topic_list: Vec<TopicName>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_topics: Option<Vec<Ulid>>,
    },
    /// A group's or channel's name, bio, links and rules, sealed under its key with its topics'
    /// names.
    ChatProfile {
        chat: Ulid,
        name: String,
        #[serde(default)]
        bio: Option<String>,
        #[serde(default)]
        link_list: Vec<ProfileLink>,
        /// At most 2,000 characters.
        #[serde(default)]
        rules: Option<String>,
    },
    /// A topic's bio, links and rules, General's under `GENERAL_TOPIC`, sealed under the chat's
    /// profile key, keeping its name and photo.
    TopicProfile {
        chat: Ulid,
        topic: Ulid,
        #[serde(default)]
        bio: Option<String>,
        #[serde(default)]
        link_list: Vec<ProfileLink>,
        #[serde(default)]
        rules: Option<String>,
    },
    /// A new photo for a topic, which goes up as one of the chat's files, as a chat's does.
    TopicPhoto {
        chat: Ulid,
        topic: Ulid,
        #[serde(with = "serde_bytes")]
        #[cfg_attr(feature = "wasm", tsify(type = "Uint8Array"))]
        jpeg: Vec<u8>,
        thumbnail: Thumbnail,
    },
    /// The photo a topic's shown profile names, opened, answered as [`Event::TopicPhoto`].
    TopicPhotoGet {
        chat: Ulid,
        topic: Ulid,
    },
    /// A topic's own options, by its moderators and the chat's owners and moderators.
    TopicOptions {
        chat: Ulid,
        topic: Ulid,
        options: TopicOptionsBody,
    },
    /// Makes a member a topic's moderator, or a member there again, by the chat's owners: `role`
    /// is moderator or member.
    TopicRole {
        chat: Ulid,
        topic: Ulid,
        account: Ulid,
        role: ChatRole,
    },
    /// What a group's or channel's members may do, by owners.
    ChatOptions {
        chat: Ulid,
        options: ChatOptions,
    },
    /// Whether the directory lists a group or channel, under a name and bio the server reads.
    Findable {
        chat: Ulid,
        findable: bool,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        bio: Option<String>,
    },
}

/// An event and file store belong to one account worker. The port is part of the connection.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageScope {
    pub hostname: String,
    pub account: Ulid,
}

/// A stable result from platform storage. Error codes carry no file names or payloads.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum StorageError {
    #[error("The device's storage is full")]
    Full,
    #[error("The device refused storage access")]
    PermissionDenied,
    #[error("The device's storage is busy")]
    Busy,
    #[error("The account's stored data cannot be read")]
    Corrupt,
    #[error("That storage ID already identifies different data")]
    ConflictingId,
    #[error("The original upload source could not be found")]
    SourceMissing,
    #[error("The original upload source has changed")]
    SourceChanged,
    #[error("The device could not finish a storage operation")]
    Io,
}

impl StorageError {
    pub fn code(self) -> &'static str {
        match self {
            Self::Full => "storage_full",
            Self::PermissionDenied => "permission_denied",
            Self::Busy => "storage_busy",
            Self::Corrupt => "corrupt_storage",
            Self::ConflictingId => "conflicting_id",
            Self::SourceMissing => "source_missing",
            Self::SourceChanged => "source_changed",
            Self::Io => "storage_io",
        }
    }
}

/// Byte operations against this account's private file store. Stage and finalize publish files
/// atomically, write acknowledges durable bytes, and repeating a successful operation is safe.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FileStoreRequest {
    Stage {
        job: Ulid,
        source: Secret,
        size: u64,
    },
    /// No source means read this job's staged copy.
    Read {
        job: Ulid,
        source: Option<Secret>,
        offset: u64,
        length: u64,
        size: u64,
    },
    Write {
        job: Ulid,
        offset: u64,
        bytes: Bytes,
    },
    Finalize {
        job: Ulid,
        size: u64,
    },
    /// Publish this device's confirmed upload from the staged original.
    Promote {
        job: Ulid,
        size: u64,
    },
    Remove {
        job: Ulid,
    },
    Clear,
}

#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FileStoreResult {
    Done,
    Read { bytes: Bytes },
    Failed { error: StorageError },
}

/// Locates an attachment in the account archive. The sequence is the original message's.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Attachment {
    pub chat: Ulid,
    pub seq: u64,
    pub file: Ulid,
}

/// Job state safe to hand to the platform for display.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TransferStatus {
    Queued,
    Active,
    Retrying { at: i64, code: String },
    Paused { error: StorageError },
    Failed { code: String },
    Available,
    Removed,
}

/// The wire rows of an archive page. Messages use `(chat, seq)`, calls `(chat, call_seq, n)`
/// and chat events `(chat, n)`.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveRows {
    pub message_list: Vec<MessageFrame>,
    pub call_list: Vec<CallEvent>,
    pub chat_event_list: Vec<ChatEvent>,
    /// On a write, upsert these problems by (chat, seq), or clear a problem with None.
    /// A read returns the saved problems for the messages on that page.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub message_problem_list: Vec<ArchiveProblem>,
}

#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveProblem {
    pub chat: Ulid,
    pub seq: u64,
    pub problem: Option<Problem>,
}

/// A snapshot to encrypt with platform protection before writing the slot.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotWrite {
    pub slot: u8,
    pub bytes: Bytes,
}

#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesSeen {
    pub chat: Ulid,
    pub topic: Option<Ulid>,
}

/// All effects of a write land in one transaction. An insert on an existing ID returns the
/// existing sealed record without changing the transaction's other data.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EventTransaction {
    pub inbox_insert: Option<InboxRecord>,
    pub inbox_update: Vec<InboxRecord>,
    pub inbox_complete: Vec<Ulid>,
    pub outbox_insert: Option<OutboxRecord>,
    pub outbox_update: Vec<OutboxRecord>,
    pub download_update: Vec<DownloadRecord>,
    pub download_remove: Vec<Ulid>,
    pub archive: Option<ArchiveRows>,
    pub snapshot: Option<SnapshotWrite>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules_seen: Vec<RulesSeen>,
}

/// Bound a preview lookup to this account's saved membership and processed archive.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewScope {
    pub chat: Ulid,
    pub through_seq: u64,
    pub topic_list: Vec<Ulid>,
}

impl PreviewScope {
    fn includes(&self, row: &MessageFrame) -> bool {
        row.chat == self.chat
            && row.seq <= self.through_seq
            && !row.hidden
            && row
                .topic
                .is_none_or(|topic| self.topic_list.contains(&topic))
    }
}

#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventStoreRequest {
    Load,
    ReadOutbox {
        id: Ulid,
    },
    Commit {
        transaction: Box<EventTransaction>,
    },
    ReadRows {
        chat: Ulid,
        before_seq: Option<u64>,
        limit: u32,
    },
    ScanRows {
        before: Option<ScanAt>,
        limit: u32,
    },
    /// The original message (including a placeholder), followed by all its edits in seq order.
    ReadAttachment {
        chat: Ulid,
        seq: u64,
    },
    ReadPreviews {
        chat_list: Vec<PreviewScope>,
    },
    Clear,
}

#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventStoreResult {
    Loaded {
        first: Option<Bytes>,
        second: Option<Bytes>,
        /// The highest stored insertion order, including completed records, or zero for an empty store.
        last_order: u64,
        inbox: Vec<InboxRecord>,
        outbox: Vec<OutboxRecord>,
        #[serde(default)]
        downloads: Vec<DownloadRecord>,
    },
    Committed,
    Duplicate {
        existing: InboxRecord,
    },
    DuplicateOutbox {
        existing: OutboxRecord,
    },
    Outbox {
        record: Option<OutboxRecord>,
    },
    Archive {
        rows: ArchiveRows,
    },
    /// The newest eligible row per chat, its edits and call end, and an ordering row if it
    /// is a call. Rows are identified by their natural archive keys.
    Previews {
        rows: ArchiveRows,
    },
    Scanned {
        message_list: Vec<MessageFrame>,
        total: u64,
    },
    Cleared,
    Failed {
        error: StorageError,
    },
}

/// Everything that goes into [`Client::step`].
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Input {
    Command {
        command: Command,
    },
    /// The trusted host supplies this agent's device-local policy. None restores the host default.
    #[cfg(feature = "script")]
    SetScriptPolicy {
        agent: Ulid,
        policy: Option<Box<crate::script::Policy>>,
    },
    /// The script worker's proposed checkpoint. Core acknowledges it after saving.
    #[cfg(feature = "script")]
    SaveScriptRun {
        journal: Secret,
    },
    #[cfg(feature = "script")]
    ReadScriptRuns,
    /// A script uses the same local archive as the app, with its own search cursor.
    #[cfg(feature = "script")]
    ScriptSearch {
        id: Ulid,
        text: Secret,
    },
    /// Submit a durable action using a client-generated id.
    Submit {
        id: Ulid,
        command: Box<Command>,
        #[serde(default)]
        depends_on: Vec<Ulid>,
        /// Folder ids from the editor that still need a server id.
        #[serde(default)]
        new_ids: Vec<Ulid>,
    },
    OutboxPassword {
        id: Ulid,
        password: Secret,
    },
    /// A command whose outcome the platform wants told: once everything it asked the server and
    /// the platform has been answered, [`Event::Answered`] comes with the same `tag`. Chosen by the
    /// author for keryx-agent, whose scripts wait for each write's answer.
    Tagged {
        tag: u64,
        command: Command,
    },
    /// Opens the stores of a worker made with [`Client::with_storage`].
    StartStorage {
        resume: bool,
        token: Option<Secret>,
    },
    RetryStorage,
    EventStoreResult {
        id: u64,
        result: Box<EventStoreResult>,
    },
    FileStoreResult {
        id: u64,
        result: FileStoreResult,
    },
    DownloadAttachment {
        attachment: Attachment,
    },
    RetryFile {
        job: Ulid,
    },
    DiscardUpload {
        id: Ulid,
    },
    /// The two snapshot slots, once, when the platform starts. `resume` connects a cookie
    /// client at once. A login for one username loads with `resume` false, so that device
    /// is not used until its own login.
    Loaded {
        #[serde(with = "serde_bytes")]
        #[cfg_attr(feature = "wasm", tsify(type = "Uint8Array | null"))]
        first: Option<Vec<u8>>,
        #[serde(with = "serde_bytes")]
        #[cfg_attr(feature = "wasm", tsify(type = "Uint8Array | null"))]
        second: Option<Vec<u8>>,
        resume: bool,
        /// What the last [`Event::Token`] handed out, for a token client. A cookie client has
        /// none, as the browser keeps its cookie.
        #[serde(default)]
        token: Option<Secret>,
    },
    /// The two snapshot slots kept for the account an [`Output::Open`] named, or none when this
    /// platform keeps none for it. The login it waited for goes on.
    Opened {
        #[serde(with = "serde_bytes")]
        #[cfg_attr(feature = "wasm", tsify(type = "Uint8Array | null"))]
        first: Option<Vec<u8>>,
        #[serde(with = "serde_bytes")]
        #[cfg_attr(feature = "wasm", tsify(type = "Uint8Array | null"))]
        second: Option<Vec<u8>>,
    },
    Saved {
        id: u64,
    },
    SaveFailed {
        id: u64,
    },
    Connected,
    Closed {
        code: u16,
        reason: String,
    },
    /// The WebSocket handshake failed. Preserve the HTTP status when the server sent one.
    ConnectFailed {
        status: Option<u16>,
    },
    Frame {
        text: String,
    },
    /// A REST reply. Status 0 means nothing answered.
    Reply {
        id: u64,
        status: u16,
        body: String,
    },
    Timer,
    /// The bytes [`Output::ReadChunk`] asked for.
    ChunkRead {
        handle: u64,
        n: u64,
        #[serde(with = "serde_bytes")]
        #[cfg_attr(feature = "wasm", tsify(type = "Uint8Array"))]
        bytes: Vec<u8>,
    },
    /// A retained download advances only after its bytes and progress are safe on disk.
    ChunkWritten {
        handle: u64,
        n: u64,
        saved: bool,
    },
    /// Answers `SaveTransfer` before the transfer takes another network step.
    TransferSaved {
        id: u64,
        upload: bool,
        saved: bool,
    },
    /// [`Output::GetChunk`]'s reply: its status, 0 when nothing answered, and its raw bytes.
    Fetched {
        id: u64,
        status: u16,
        #[serde(with = "serde_bytes")]
        #[cfg_attr(feature = "wasm", tsify(type = "Uint8Array"))]
        bytes: Vec<u8>,
    },
    /// A frame from the joined call's `events` track.
    CallEvent {
        event: CallEvent,
    },
    /// [`Output::SaveRows`] wrote all of its rows.
    RowsSaved {
        id: u64,
    },
    /// [`Output::SaveRows`] could not write them. Nothing of it may stay.
    RowsSaveFailed {
        id: u64,
    },
    /// [`Output::ReadRows`]'s answer: the chat's messages, oldest first, the rows of every call
    /// among them, and the chat's events in the same span, oldest first.
    RowsRead {
        id: u64,
        message_list: Vec<MessageFrame>,
        call_list: Vec<CallEvent>,
        #[serde(default)]
        chat_event_list: Vec<ChatEvent>,
    },
    /// [`Output::ScanRows`]'s answer: the messages, newest first, and how many rows the archive
    /// holds in all, for the search's progress.
    RowsScanned {
        id: u64,
        message_list: Vec<MessageFrame>,
        total: u64,
    },
}

/// Everything [`Client::step`] asks the platform to do, in order.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Output {
    /// Execute against this worker's event store and answer with the same id.
    EventStore {
        id: u64,
        request: Box<EventStoreRequest>,
    },
    FileStore {
        id: u64,
        request: Box<FileStoreRequest>,
    },
    /// A frame for the WebSocket.
    Send {
        text: Secret,
    },
    /// A REST request. Its reply comes back as [`Input::Reply`] with the same id. `bearer` is set
    /// only with [`Auth::Token`].
    Request {
        id: u64,
        method: String,
        path: String,
        body: Option<Secret>,
        bearer: Option<Secret>,
    },
    /// Open the WebSocket at `/api/v1/ws` with the `keryx.v1` subprotocol.
    Connect {
        bearer: Option<Secret>,
    },
    Disconnect,
    /// Write these bytes to this slot as one write, then answer with [`Input::Saved`] or
    /// [`Input::SaveFailed`].
    Save {
        id: u64,
        slot: u8,
        #[serde(with = "serde_bytes")]
        #[cfg_attr(feature = "wasm", tsify(type = "Uint8Array"))]
        bytes: Vec<u8>,
    },
    /// Delete both slots: this device has ended.
    Wipe,
    /// A login with no device loaded found its account: load that account's slots, if this
    /// platform keeps any, and answer with [`Input::Opened`].
    Open {
        account: Ulid,
    },
    /// Call `step` with [`Input::Timer`] at this time. A later one replaces it.
    WakeAt {
        at: i64,
    },
    Event {
        event: Box<Event>,
    },
    /// Read `length` bytes at `offset` of the file the platform holds as `handle`, and answer with
    /// [`Input::ChunkRead`].
    ReadChunk {
        handle: u64,
        n: u64,
        offset: u64,
        length: u64,
    },
    /// A PUT or POST, as `method` says, of these raw bytes. Its reply comes back as
    /// [`Input::Reply`] with the same id.
    PutChunk {
        id: u64,
        method: String,
        path: String,
        bearer: Option<Secret>,
        #[serde(with = "serde_bytes")]
        #[cfg_attr(feature = "wasm", tsify(type = "Uint8Array"))]
        bytes: Vec<u8>,
    },
    /// A GET whose reply is raw bytes. It comes back as [`Input::Fetched`] with the same id.
    GetChunk {
        id: u64,
        path: String,
        bearer: Option<Secret>,
    },
    /// Write these opened bytes at `offset` of the file the platform holds as `handle`.
    WriteChunk {
        handle: u64,
        n: u64,
        offset: u64,
        #[serde(with = "serde_bytes")]
        #[cfg_attr(feature = "wasm", tsify(type = "Uint8Array"))]
        bytes: Vec<u8>,
    },
    SaveTransfer {
        id: u64,
        handle: u64,
        upload: bool,
        checkpoint: Bytes,
        files: Vec<Ulid>,
    },
    /// Connect to a call's MoQ over a WebSocket at `path`, publish as this device and read the
    /// others. The key and the members' MLS indexes are for the Rust that seals and opens frames,
    /// and never go into a platform's own language.
    JoinCall {
        chat: Ulid,
        call_seq: u64,
        path: String,
        bearer: Option<Secret>,
        key: CallKey,
        index_list: Vec<CallIndex>,
    },
    /// The joined call's chat moved to a new epoch: seal with this key from now on, and open with
    /// it too.
    CallKey {
        chat: Ulid,
        key: CallKey,
        index_list: Vec<CallIndex>,
    },
    LeaveCall {
        chat: Ulid,
    },
    /// The requested detail's replay keys stay in the platform's Rust media decoder.
    RecordingKeys {
        chat: Ulid,
        call_seq: u64,
        key_list: Vec<(u64, RecordingKey)>,
    },
    /// Publish this on the device's `text` track in the joined call.
    CallText {
        chat: Ulid,
        call_seq: u64,
        frame: CallText,
    },
    /// Keep these rows in the archive, exactly as they are, in one transaction, then answer with
    /// [`Input::RowsSaved`] or [`Input::RowsSaveFailed`]. A row already kept stays, except that a
    /// removed message, with only `chat`, `seq` and `server_saved_at`, replaces its copy, and takes
    /// with it the edits pointing at it, as the server wipes them too, and a removed call message
    /// that call's rows. A hidden placeholder replaces the visible copy of just that row. An
    /// authorized row can replace a hidden placeholder. A group's or channel's events are kept by
    /// their chat and `n`.
    SaveRows {
        id: u64,
        message_list: Vec<MessageFrame>,
        call_list: Vec<CallEvent>,
        chat_event_list: Vec<ChatEvent>,
    },
    /// Read up to `limit` of the chat's newest messages from the archive, below `before_seq` if
    /// given, with the rows of every call among them, and the chat's events whose server time is
    /// from the first message's on, or from the start when that is the chat's first, up to the
    /// message at `before_seq`'s, and answer with [`Input::RowsRead`].
    ReadRows {
        id: u64,
        chat: Ulid,
        before_seq: Option<u64>,
        limit: u32,
    },
    /// Read up to `limit` messages of every chat, newest by server time first, then by chat and
    /// sequence id, all below `before` when given, and answer with [`Input::RowsScanned`].
    ScanRows {
        id: u64,
        before: Option<ScanAt>,
        limit: u32,
    },
}

/// Where a search's scan of the archive has reached: a message's server time, chat and sequence id.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ScanAt {
    pub saved_at: i64,
    pub chat: Ulid,
    pub seq: u64,
}

/// A message a search found: the words it matched in, split around the match.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hit {
    pub chat: Ulid,
    pub seq: u64,
    pub account: Option<Ulid>,
    pub mine: bool,
    pub saved_at: i64,
    pub before: Secret,
    pub matched: Secret,
    pub after: Secret,
}

/// Why a message cannot be shown as it is. It still appears, so the timeline has no hole.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    /// Its signature does not verify against its device's key.
    BadSignature,
    /// Its device is not in the chat's device list, even freshly fetched.
    UnknownDevice,
    /// A field every stored message has is missing.
    Malformed,
    /// The graph opened, but its options or CSV could not be read.
    BadGraph,
    /// The message is validly signed, but this device lacks its epoch key.
    MissingKey,
    /// The signature verified, but the message did not decrypt with its epoch key.
    CannotDecrypt,
    /// MLS could not apply this commit.
    BadCommit,
}

/// One of this account's folders. `all` is the one with no name and no `chat_list`, and holds every
/// chat. A name this device cannot open shows empty.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub id: Ulid,
    #[serde(default)]
    pub name: Option<Secret>,
    #[serde(default)]
    pub chat_list: Option<Vec<Ulid>>,
    /// Pinned chats, first on top.
    #[serde(default)]
    pub pin_list: Vec<Ulid>,
}

/// Unsent text in a chat, with the message it replies to or edits, if any.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub text: Secret,
    #[serde(default)]
    pub reply: Option<u64>,
    #[serde(default)]
    pub edit: Option<u64>,
}

/// A message to show.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shown {
    pub chat: Ulid,
    pub seq: u64,
    pub account: Option<Ulid>,
    /// Sent by this account, from any of its devices, so it never counts as unread.
    pub mine: bool,
    pub device: Option<Ulid>,
    pub content_kind: Option<ContentKind>,
    pub encrypted: bool,
    /// Set inside the encrypted body by core for a text sent by a script.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ai_generated: bool,
    pub sent_at: i64,
    pub saved_at: i64,
    /// `None` when this device holds no key for it: its key's wrap is missing, or, once groups
    /// exist, it was sent while this account was out of the chat. A file message's caption, so
    /// with files and no caption it is `None` too, and `files` says it was opened.
    pub text: Option<Secret>,
    /// The sequence id of the message this one answers, from inside its encryption, so the server
    /// never sees who replied to what.
    #[serde(default)]
    pub reply: Option<u64>,
    /// A file message's files, or a bundle's.
    #[serde(default)]
    pub files: Vec<FileInfo>,
    /// A call's start: what the caller had on.
    #[serde(default)]
    pub call: Option<CallBody>,
    /// Missed or answered, from the call's `end` row, once this client has it.
    #[serde(default)]
    pub call_outcome: Option<CallOutcome>,
    /// The `end` row's time.
    #[serde(default)]
    pub call_ended_at: Option<i64>,
    /// A sticker message's sticker.
    #[serde(default)]
    pub sticker: Option<Ulid>,
    /// A reaction's emoji, one the `emojis` crate knows, with `on`.
    #[serde(default)]
    pub emoji: Option<String>,
    /// The sequence id of the message a reaction is on, from inside its encryption.
    #[serde(default)]
    pub on: Option<u64>,
    /// A question message's tree, once it holds together. Its intro is `text`.
    #[serde(default)]
    pub question: Option<Question>,
    /// An answer message's answer.
    #[serde(default)]
    pub answer: Option<Answer>,
    /// The graph's validated CSV and chart options. Its caption is `text`.
    #[serde(default)]
    pub graph: Option<Box<Graph>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_request: Option<Box<ScriptRequest>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_result: Option<Box<ScriptResult>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_capability: Option<Box<ScriptCapability>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ownership_offer: Vec<OwnershipOfferChat>,
    /// A suggestion message's action, once it holds together, or `Unknown` from a newer keryx. Its
    /// text is `text`.
    #[serde(default)]
    pub suggestion: Option<Box<Suggestion>>,
    /// An ack message's ack.
    #[serde(default)]
    pub ack: Option<Box<Ack>>,
    /// A group's or channel's topic, none for General.
    #[serde(default)]
    pub topic: Option<Ulid>,
    /// The main-list message whose thread this is in.
    #[serde(default)]
    pub thread_seq: Option<u64>,
    /// The accounts a group's or channel's text mentions, from inside its encryption.
    #[serde(default)]
    pub mentions: Vec<Ulid>,
    pub problem: Option<Problem>,
}

/// Something that happened inside a call, to show in it or in its replay.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShownCallEvent {
    pub chat: Ulid,
    pub call_seq: u64,
    pub n: u64,
    pub kind: CallEventKind,
    pub device: Ulid,
    pub account: Option<Ulid>,
    pub mine: bool,
    pub at: i64,
    /// Text's own clock, as sent.
    pub sent_at: Option<i64>,
    /// An end's missed or answered. The list names the call from this.
    pub outcome: Option<CallOutcome>,
    pub text: Option<Secret>,
    pub problem: Option<Problem>,
}

#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatPreview {
    pub chat: Ulid,
    pub seq: u64,
    pub content: PreviewContent,
}

#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PreviewContent {
    Message {
        message: Box<Shown>,
    },
    Line {
        action: LineAction,
        account: Ulid,
        account_list: Vec<Ulid>,
    },
    Notice {
        device: Ulid,
    },
    Unreadable,
}

/// Why the client needs a person's sign-in.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginReason {
    Initial,
    MissingSession,
    RejectedSession,
}

/// A failure's operation when it needs to go to a particular part of the client.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureScope {
    Account,
    Recovery,
    Presence,
}

/// What the platform shows.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    #[cfg(feature = "script")]
    ScriptRunSaved {
        chat: Ulid,
        request: u64,
        revision: u64,
    },
    #[cfg(feature = "script")]
    ScriptRuns {
        policy_list: HashMap<Ulid, crate::script::Policy>,
        completion_list: Vec<crate::script::Completion>,
        journal_list: Vec<Secret>,
        default_policy: Option<Box<crate::script::Policy>>,
    },
    #[cfg(feature = "script")]
    ScriptOffered {
        chat: Ulid,
        seq: u64,
    },
    #[cfg(feature = "script")]
    ScriptSearchHits {
        id: Ulid,
        result: Option<crate::script::SearchPage>,
        code: Option<String>,
    },
    ScriptClaimState {
        chat: Ulid,
        seq: u64,
        claim: Option<ScriptClaim>,
    },
    OwnershipOfferState {
        chat: Ulid,
        seq: u64,
        state: crate::protocol::OwnershipOfferState,
        joined_list: Vec<Ulid>,
    },
    /// The offline chat list and its archive previews, published together on reopen.
    ChatPreviews {
        chat_list: Vec<ChatItem>,
        preview_list: Vec<ChatPreview>,
    },
    /// A durable action's status. An outstanding action is reported again after opening its store.
    Outbox {
        id: Ulid,
        chat: Option<Ulid>,
        status: OutboxStatus,
        command: Option<OutboxCommand>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        allocated: BTreeMap<Ulid, Ulid>,
    },
    /// An operation on the account's platform storage failed.
    StorageFailed {
        error: StorageError,
    },
    /// Shown once, to be written down. Nothing keeps them.
    Words {
        words: Secret,
    },
    NeedLogin {
        reason: LoginReason,
    },
    /// What `GET /api/v1/public/features` said. Sign up is offered only when `registration` is set.
    /// `name` is the server's name, when one is set.
    Features {
        registration: bool,
        captcha: bool,
        name: Option<String>,
    },
    /// A captcha image. `id` is what the answer is sent back with.
    Captcha {
        id: Ulid,
        image: String,
    },
    /// The account exists. Login is a second captcha, so it waits for another one.
    Registered {
        username: String,
    },
    /// Logged in with no device: new words, or `restore` with the account's own.
    NeedWords {
        restore: bool,
    },
    SignedIn {
        account: Ulid,
        username: String,
        device: Option<Ulid>,
    },
    /// A token client's login, to keep locked and hand back in [`Input::Loaded`], or `None` once
    /// the session is gone and what was kept must go. A cookie client never gets one.
    Token {
        token: Option<Secret>,
    },
    /// This account has as many devices as it may: list them and terminate some.
    DeviceLimit {
        message: String,
    },
    Account {
        account: AccountBrief,
    },
    /// The list, newest first. Previews follow as messages.
    Chats {
        chat_list: Vec<ChatItem>,
    },
    /// This account's devices known so far, so the platform counts unread without its own
    /// messages. Sent again whenever one more is known.
    OwnDevices {
        device_list: Vec<Ulid>,
    },
    Message {
        message: Shown,
    },
    Edited {
        message: Shown,
        target_seq: u64,
    },
    Deleted {
        chat: Ulid,
        seq: u64,
        target_seq: u64,
    },
    /// Removed, by a delete or retention: only its sequence id is left.
    Removed {
        chat: Ulid,
        seq: u64,
    },
    /// A device joined this account, in the self chat.
    Notice {
        chat: Ulid,
        seq: u64,
        device: Ulid,
        saved_at: i64,
        problem: Option<Problem>,
    },
    /// A membership line the server wrote in a group: `account`, through `device`, did `action` to
    /// `account_list`, or to itself when that is empty. `mine` when this account acted, so it is
    /// not unread. The server is trusted for it, as for roles, leaving and removals.
    Line {
        chat: Ulid,
        seq: u64,
        device: Ulid,
        account: Ulid,
        action: LineAction,
        account_list: Vec<Ulid>,
        saved_at: i64,
        mine: bool,
    },
    /// A page has been shown. `has_older` is false once the first message is reached.
    PageLoaded {
        chat: Ulid,
        has_older: bool,
    },
    /// Waiting, in the queue or for its sequence id.
    Pending {
        chat: Ulid,
        local: u64,
        kind: Kind,
        target: Option<Pointer>,
        /// What kind of content it is, and none for an edit or a delete.
        #[serde(default)]
        content_kind: Option<ContentKind>,
        text: Option<Secret>,
        /// A file message's files, by the platform's handles.
        #[serde(default)]
        handles: Vec<u64>,
        /// A sticker message's sticker.
        #[serde(default)]
        sticker: Option<Ulid>,
        /// A reaction's emoji. What it is on is `target`.
        #[serde(default)]
        emoji: Option<String>,
        /// An answer, or an answer's edit.
        #[serde(default)]
        answer: Option<Answer>,
        /// An ack, so the platform shows its suggestion handled at once.
        #[serde(default)]
        ack: Option<Ack>,
        /// A group's or channel's topic, none for General.
        #[serde(default)]
        topic: Option<Ulid>,
        /// The main-list message whose thread it goes in.
        #[serde(default)]
        thread: Option<u64>,
    },
    Sent {
        chat: Ulid,
        local: u64,
        seq: u64,
        saved_at: i64,
    },
    Failed {
        chat: Ulid,
        local: u64,
        code: String,
        /// Only for `slow_mode`: how many seconds until this member may write there again, chosen
        /// by the author, so the app can count down.
        seconds: Option<u64>,
    },
    Marks {
        chat: Ulid,
        mark: MarkItem,
    },
    /// This chat's draft, from the list or from another of this account's devices, or none once
    /// it was cleared. `saved_at` is the server's time, so a device keeps the newer one.
    Draft {
        chat: Ulid,
        draft: Option<Draft>,
        saved_at: i64,
    },
    /// The answer to [`Command::FolderId`]: a new folder's id, kept for this account for 5 minutes.
    FolderId {
        folder: Ulid,
    },
    /// This account's folders, here or from the server: the whole arrangement in tab order, names
    /// opened, and the one to open on.
    Folders {
        folder_list: Vec<Folder>,
        default: Ulid,
    },
    /// The answer to `Times`: a page of the members but the sender, by the server's clock. `more`
    /// says another page follows.
    Times {
        chat: Ulid,
        seq: u64,
        member_list: Vec<TimesItem>,
        more: bool,
    },
    /// Where someone sharing a chat is, after this device's first `presence` on each connection and
    /// on every change, or the answer to [`Command::PresenceOf`]. What the account may not see is
    /// missing.
    Presence {
        presence: PresenceItem,
        /// Its text, opened. Left out when it does not open.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// This account's settings, opened, whenever they change here or on the server.
    Kv {
        setting_list: Vec<Setting>,
    },
    /// The server's sticker packs.
    Stickers {
        pack_list: Vec<StickerPack>,
    },
    /// One sticker's WebP. Not encrypted: everyone on the server can see it.
    StickerImage {
        sticker: Ulid,
        bytes: Bytes,
    },
    /// A sticker the server no longer has.
    StickerMissing {
        sticker: Ulid,
    },
    /// The answer to [`Command::Emoji`]: every emoji a reaction may be, by group, in Unicode's order.
    Emoji {
        group_list: Vec<EmojiGroup>,
    },
    /// An account's profile as far as this device can open it, sent again whenever it changes.
    Profile {
        profile: ShownProfile,
    },
    /// The JPEG of the photo a profile names, opened.
    Photo {
        account: Ulid,
        photo: Ulid,
        bytes: Bytes,
    },
    /// This account's profile, photo or names were saved.
    ProfileSaved,
    /// A new agent, its token and its 12 words, to be put in its `agent.toml`. Shown once: nothing
    /// here keeps the words.
    AgentCreated {
        account: Ulid,
        username: String,
        token: Secret,
        words: Secret,
    },
    /// The owner's agents and the permissions the owner can grant.
    Agents {
        agent_list: Vec<AgentItem>,
        capabilities: AgentCapabilities,
    },
    /// An agent's renewed token, shown once.
    AgentToken {
        agent: Ulid,
        token: Secret,
    },
    Typing {
        chat: Ulid,
        account: Ulid,
        on: bool,
        /// The topic typed in, none for General or a chat without topics.
        topic: Option<Ulid>,
        /// The thread typed in, by the seq of the message that opened it.
        thread: Option<u64>,
    },
    /// The chat a `StartChat` asked for, with its id, so the platform can open it. It may not be
    /// ready yet: `ChatReady` follows once this device is in it.
    Started {
        chat: Ulid,
        account: Ulid,
    },
    /// This device is in the chat and can send.
    ChatReady {
        chat: Ulid,
    },
    ChatLeft {
        chat: Ulid,
    },
    /// The directory's answer: accounts, and findable groups and channels, which can be asked to join.
    SearchResults {
        account_list: Vec<AccountBrief>,
        chat_list: Vec<FoundChat>,
    },
    /// What one read of the archive found for the search under way, and how far it has looked:
    /// `scanned` of `total` rows. `done` once this page of hits is full or the archive is
    /// through, and `more` while older rows are left for [`Command::SearchOlder`]. `text` is what
    /// was looked for, so a platform can drop what an earlier search still had on its way.
    MessageHits {
        text: Secret,
        hit_list: Vec<Hit>,
        scanned: u64,
        total: u64,
        done: bool,
        more: bool,
    },
    DeviceList {
        reply: DevicesReply,
    },
    Terminated {
        device: Ulid,
    },
    /// `done` of `total` chunks of the platform's `handle`, going up or coming down.
    Progress {
        handle: u64,
        done: u64,
        total: u64,
    },
    /// All of `handle` is written.
    Downloaded {
        handle: u64,
    },
    /// Progress and availability for a storage-bound file job. The byte store locates it by job.
    FileJob {
        job: Ulid,
        /// Upload message when this is an upload.
        action: Option<Ulid>,
        /// Archived attachment when this is a download.
        attachment: Option<Attachment>,
        done: u64,
        total: u64,
        status: TransferStatus,
    },
    FilesMatched {
        handle: u64,
        seq: Option<u64>,
    },
    ArchiveSynced,
    /// An upload or download stopped for good. An upload's message is not sent.
    TransferFailed {
        handle: u64,
        code: String,
    },
    /// Something happened inside a live call or arrived during history sync.
    CallEvent {
        event: ShownCallEvent,
    },
    /// The rows opened on demand for the call detail.
    CallArchive {
        chat: Ulid,
        call_seq: u64,
        event_list: Vec<ShownCallEvent>,
    },
    /// Something the server wrote happened in a group or channel: a line every member sees, history
    /// for owners and moderators, or a line for this account alone.
    ChatEvent {
        event: ChatEvent,
        /// A delete's or edit's copies of the message and its edits as they were, oldest first,
        /// opened and their signatures checked. One this device cannot open or check is left out.
        #[serde(default)]
        copy_list: Vec<Shown>,
    },
    /// The answer to [`Command::Requests`].
    Requests {
        chat: Ulid,
        request_list: Vec<RequestItem>,
    },
    /// Someone's join request to a chat this account may let people into arrived or changed.
    JoinRequest {
        request: RequestItem,
    },
    /// This account's own join request, as its row in the chat list shows it: waiting, declined,
    /// let in, or gone, taken back on another device or expired. `name` is the chat's findable
    /// name, as `chats`' `asked_list` has it.
    Asked {
        chat: Ulid,
        name: Option<String>,
        state: RequestState,
        at: i64,
    },
    /// An invitation for this account, its name and BlurHash opened, or with none, gone: answered
    /// on another device or expired.
    Invitation {
        chat: Ulid,
        invitation: Option<InvitationShown>,
    },
    /// The answer to [`Command::Members`].
    Members {
        chat: Ulid,
        member_list: Vec<MemberItem>,
    },
    /// A group's or channel's topics changed, with their names as its profile has them.
    Topics {
        chat: Ulid,
        on: bool,
        topic_list: Vec<TopicName>,
    },
    /// A group's or channel's profile, opened.
    ChatProfile {
        chat: Ulid,
        profile: ShownChatProfile,
    },
    /// The JPEG of the photo a group's or channel's profile names, opened.
    ChatPhoto {
        chat: Ulid,
        photo: Ulid,
        bytes: Bytes,
    },
    ChatOptions {
        chat: Ulid,
        options: ChatOptions,
    },
    /// A topic's own options and moderators, General's under `GENERAL_TOPIC`. One hidden from
    /// this account comes as hidden with nothing else, and the platform leaves it out.
    TopicOptions {
        chat: Ulid,
        topic: Ulid,
        options: TopicOptionsBody,
        mod_list: Vec<Ulid>,
    },
    /// A topic's profile, opened.
    TopicProfile {
        chat: Ulid,
        topic: Ulid,
        profile: ShownTopicProfile,
    },
    /// The JPEG of the photo a topic's profile names, opened.
    TopicPhoto {
        chat: Ulid,
        topic: Ulid,
        photo: Ulid,
        bytes: Bytes,
    },
    /// Whether the directory lists a group or channel, with the name and bio it shows; none when it
    /// no longer does.
    Findable {
        chat: Ulid,
        findable: Option<FindableItem>,
    },
    /// Everything an [`Input::Tagged`] command asked has been answered: `seq` when it stored a
    /// message, and `code`, with `message` and a slow mode's `seconds`, when something refused it.
    Answered {
        tag: u64,
        seq: Option<u64>,
        code: Option<String>,
        message: Option<String>,
        seconds: Option<u64>,
    },
    Online,
    Offline,
    LoggedOut,
    Error {
        code: String,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<FailureScope>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tag: Option<u64>,
    },
}

/// A group's or channel's profile, opened, for the platform to show.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShownChatProfile {
    pub name: String,
    pub bio: Option<String>,
    pub link_list: Vec<ProfileLink>,
    pub rules: Option<String>,
    pub topic_list: Vec<TopicName>,
    /// What to draw while [`Command::ChatPhotoGet`] fetches it.
    pub photo: Option<ShownChatPhoto>,
    pub version: u64,
}

/// A topic's profile, opened, for the platform to show.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShownTopicProfile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub bio: Option<String>,
    pub link_list: Vec<ProfileLink>,
    pub rules: Option<String>,
    /// What to draw while [`Command::TopicPhotoGet`] fetches it.
    pub photo: Option<ShownChatPhoto>,
    pub version: u64,
}

/// The photo a group's or channel's profile names: its file, and its BlurHash.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShownChatPhoto {
    pub id: Ulid,
    pub blurhash: String,
}

/// An account's profile, for the platform to show.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShownProfile {
    pub account: Ulid,
    pub username: String,
    pub display_name: Option<String>,
    pub version: u64,
    pub bio: Option<String>,
    pub link_list: Vec<ProfileLink>,
    /// What to draw while [`Command::Photo`] fetches it.
    pub photo: Option<ShownPhoto>,
    /// An agent account, with its owner, for its badge.
    pub agent: bool,
    pub owner: Option<Ulid>,
}

#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShownPhoto {
    pub id: Ulid,
    pub blurhash: String,
}

/// What this device knows of an account's profile, kept in the shelf.
#[derive(Clone, Serialize, Deserialize)]
struct ProfileState {
    account: Ulid,
    version: u64,
    username: String,
    #[serde(default)]
    display_name: Option<String>,
    /// The server's sealed profile, kept until it opens: its key may come later.
    #[serde(default)]
    signed: Option<SignedProfile>,
    /// The photo the server holds. A sealed profile naming another one shows none.
    #[serde(default)]
    photo: Option<Ulid>,
    #[serde(default)]
    body: Option<ProfileBody>,
}

/// What a queued item does once it may go.
#[derive(Clone)]
enum Item {
    /// A text, a file message, an edit or a delete.
    Content {
        chat: Ulid,
        kind: Kind,
        content_kind: Option<ContentKind>,
        text: Option<Secret>,
        files: Vec<FileInfo>,
        remove: Vec<Ulid>,
        call: Option<CallBody>,
        fields: Option<Secret>,
        topic: Option<Ulid>,
        thread_seq: Option<u64>,
    },
    Typing {
        chat: Ulid,
        on: bool,
        topic: Option<Ulid>,
        thread_seq: Option<u64>,
    },
    Commit {
        chat: Ulid,
        plan: Plan,
    },
}

/// A change to a chat's group, built only when it may go, so it is built on the newest state.
#[derive(Clone, Serialize, Deserialize)]
enum Plan {
    /// A new group, then adding these devices. Not a commit, so it never enters the queue.
    Create {
        package_list: Vec<KeyPackageItem>,
    },
    /// Devices added. In a group or channel, `added` names each new account with its devices'
    /// packages, and the server is told of them; empty for devices of accounts already in.
    Add {
        package_list: Vec<KeyPackageItem>,
        added: Vec<(Ulid, Vec<Ulid>)>,
    },
    /// Devices taken out. `removed` names the accounts a group's or channel's member takes out, and
    /// the server is told of them; empty for devices that ended and accounts that already left.
    Remove {
        device_list: Vec<Ulid>,
        removed: Vec<Ulid>,
    },
    Rotate,
    /// Joining by external commit, with the invitation when this account is not in the group yet.
    Join {
        group_info: Vec<u8>,
        invite: Option<InviteStatement>,
    },
}

/// A group's or channel's photo sealed as one chunk under its own key, ready to go up.
#[derive(Serialize, Deserialize)]
struct PreparedPhoto {
    sealed: Vec<u8>,
    #[serde(with = "photo_key_bytes")]
    key: zeroize::Zeroizing<[u8; 16]>,
    size: u64,
    blurhash: String,
}

mod photo_key_bytes {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use zeroize::Zeroizing;

    pub(super) fn serialize<S: Serializer>(
        key: &Zeroizing<[u8; 16]>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        (**key).serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Zeroizing<[u8; 16]>, D::Error> {
        <[u8; 16]>::deserialize(deserializer).map(Zeroizing::new)
    }
}

/// Checks a photo and seals it under a new key, as an account's photo is.
fn prepare_photo(jpeg: &[u8], thumbnail: &Thumbnail) -> Result<PreparedPhoto, &'static str> {
    if jpeg.is_empty() || jpeg.len() as u64 > file::CHUNK {
        return Err("That photo is too large");
    }
    let Ok(blurhash) = file::blurhash_of(thumbnail.width, thumbnail.height, &thumbnail.rgba) else {
        return Err("That photo's thumbnail is not one");
    };
    let Ok(key) = file::new_key() else {
        return Err("Could not make the photo's key");
    };
    let Ok(sealed) = file::seal_chunk(key.as_ref(), 0, true, jpeg) else {
        return Err("Could not seal the photo");
    };
    Ok(PreparedPhoto {
        sealed,
        key,
        size: jpeg.len() as u64,
        blurhash,
    })
}

/// Accounts being added to a group or channel, their devices' packages claimed an account at a
/// time.
#[derive(Default, Serialize, Deserialize)]
struct AddClaim {
    account_list: Vec<Ulid>,
    package_list: Vec<KeyPackageItem>,
    added: Vec<(Ulid, Vec<Ulid>)>,
}

impl ArchiveRows {
    fn messages(message_list: Vec<MessageFrame>) -> Self {
        Self {
            message_list,
            ..Self::default()
        }
    }

    /// A signed delete arrives after the server wiped its target. Keep the tombstone too.
    fn append_archive_effects(
        &mut self,
        rows: &Self,
        delete_verified: impl Fn(&MessageFrame) -> bool,
    ) {
        self.message_list.extend(rows.message_list.iter().cloned());
        self.message_list
            .extend(rows.message_list.iter().filter_map(|message| {
                if message.kind != Some(Kind::Delete) || !delete_verified(message) {
                    return None;
                }
                Some(MessageFrame {
                    chat: message.chat,
                    seq: message.pointer_seq?,
                    hidden: false,
                    device: None,
                    kind: None,
                    content_kind: None,
                    encrypted: None,
                    epoch: None,
                    pointer_seq: None,
                    topic: None,
                    thread_seq: None,
                    client_sent_at: None,
                    server_saved_at: message.server_saved_at,
                    body: None,
                    signature: None,
                })
            }));
        self.call_list.extend(rows.call_list.iter().cloned());
        self.chat_event_list
            .extend(rows.chat_event_list.iter().cloned());
    }
}

/// What a tagged command asked that is answered later: a frame by its `ref`, a REST request or a
/// save by its id, an upload by its id, or a message by its local id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum TagKey {
    Frame(Ulid),
    Request(u64),
    Opening,
    Save(u64),
    Rows(u64),
    Upload(u64),
    Local(u64),
}

/// A tagged command not yet answered: how much it still waits for, and what was answered so far.
#[derive(Default)]
struct TagState {
    open: usize,
    seq: Option<u64>,
    code: Option<String>,
    message: Option<String>,
    seconds: Option<u64>,
}

/// One thing a step's outputs say about tagged commands.
enum Tagging {
    Open(TagKey),
    Sent(u64, u64),
    Failed(u64, String, Option<u64>),
    Error(String, String),
}

/// What a REST request was for.
/// A login that found its account and waits for the platform to load that account's slots.
struct Opening {
    account: Ulid,
    credentials: Credentials,
    challenge: Bytes,
}

/// What an owner does to an agent's token, each ending its device first.
#[derive(Clone, Copy, Serialize, Deserialize)]
enum AgentEnd {
    Renew,
    Revoke,
    Disable,
}

/// The account an agent's token names, read from its claims without checking them: the server does.
pub fn agent_of_token(token: &str) -> Option<Ulid> {
    let payload = token.split('.').nth(1)?;
    let bytes = Base64UrlUnpadded::decode_vec(payload).ok()?;
    let claims: AgentClaims = serde_json::from_slice(&bytes).ok()?;
    Some(claims.sub)
}

/// What a login proves itself with: a person's password, or an agent's token.
#[derive(Clone)]
enum Credentials {
    Password {
        username: String,
        password: Secret,
        captcha: Option<CaptchaAnswer>,
    },
    Agent {
        token: Secret,
    },
}

#[derive(Serialize, Deserialize)]
enum Asked {
    #[serde(skip)]
    Register {
        username: String,
        password: Secret,
        captcha: Option<CaptchaAnswer>,
    },
    #[serde(skip)]
    Setup {
        password: Secret,
        captcha: Option<CaptchaAnswer>,
    },
    Captcha,
    #[serde(skip)]
    Challenge {
        credentials: Credentials,
    },
    #[serde(skip)]
    Login {
        credentials: Credentials,
        with_device: bool,
    },
    /// This account's own info. `signed_in` holds the login's device while [`Event::SignedIn`] is
    /// still owed, as an agent's login does not know its username until here.
    Me {
        signed_in: Option<Option<Ulid>>,
    },
    Account {
        account: Ulid,
    },
    AccountKeys,
    /// Whether the keys the server already holds are these words' own.
    KeysCheck,
    DeviceId {
        restore: bool,
    },
    #[serde(skip)]
    RegisterDevice {
        device: Box<Device>,
        restore: bool,
    },
    KeyPackageCount,
    KeyPackageUpload,
    CreateChat {
        account: Ulid,
    },
    DirectPackages {
        peer: Ulid,
        own: bool,
        packages: Vec<KeyPackageItem>,
    },
    PublishDirect {
        peer: Ulid,
        candidate: Ulid,
    },
    /// A chat or topic photo: its file made, then its one chunk put.
    ChatPhotoFile {
        chat: Ulid,
        topic: Option<Ulid>,
        photo: Box<PreparedPhoto>,
    },
    ChatPhotoChunk {
        chat: Ulid,
        topic: Option<Ulid>,
        file: Ulid,
        photo: Box<PreparedPhoto>,
    },
    ChatPhotoGet {
        chat: Ulid,
        topic: Option<Ulid>,
        photo: Ulid,
    },
    Requests {
        chat: Ulid,
    },
    StartInfo {
        chat: Ulid,
    },
    Claim {
        chat: Ulid,
        account: Ulid,
        account_list: Vec<Ulid>,
        package_list: Vec<KeyPackageItem>,
    },
    /// One account's packages, for adding it to a group or channel.
    AddClaim {
        chat: Ulid,
        account: Ulid,
        claim: AddClaim,
    },
    JoinInfo {
        chat: Ulid,
    },
    ChatDevices {
        chat: Ulid,
        /// How many of the chat's messages waiting for a device this list decides.
        judged: usize,
    },
    Wraps {
        chat: Ulid,
    },
    Search,
    Devices,
    Terminate {
        device: Ulid,
    },
    LogOut,
    /// The new agent's account and words, shown once after its device and keys are saved.
    #[serde(skip)]
    CreateAgent {
        account: Ulid,
        username: String,
        words: Secret,
    },
    Agents,
    /// An agent was changed, so the list is asked again.
    AgentChanged,
    /// The list, to find the agent's device a renew, revoke or disable must end.
    #[serde(skip)]
    AgentDevice {
        agent: Ulid,
        words: Secret,
        end: AgentEnd,
    },
    AgentEnded {
        agent: Ulid,
        end: AgentEnd,
    },
    OutboxAgentTarget {
        target: AgentItem,
        end: AgentEnd,
        statement: Option<AgentStatement>,
    },
    OutboxProbe {
        local: u64,
        attempt: Ulid,
    },
    CreateFile {
        upload: u64,
    },
    UploadStatus {
        upload: u64,
    },
    PutChunk {
        upload: u64,
        n: u64,
    },
    GetChunk {
        handle: u64,
        n: u64,
    },
    Features,
    Stickers,
    StickerImage {
        sticker: Ulid,
    },
    Profile {
        account: Ulid,
    },
    PutProfile {
        account: Ulid,
        body: Box<ProfileBody>,
    },
    AddPhoto {
        account: Ulid,
        #[serde(with = "photo_key_bytes")]
        key: zeroize::Zeroizing<[u8; 16]>,
        size: u64,
        blurhash: String,
    },
    Photo {
        account: Ulid,
        photo: Ulid,
    },
    Names,
}

/// A REST request, kept until it is answered, to go again if nothing answered.
#[derive(Serialize, Deserialize)]
struct Request {
    method: String,
    path: String,
    body: Option<Secret>,
    /// A chunk to PUT, as raw bytes.
    bytes: Option<Vec<u8>>,
    /// The reply is raw bytes: a chunk.
    raw: bool,
    asked: Asked,
    attempt: usize,
}

/// What a content item carries, beside its chat, kind and target.
#[derive(Default)]
struct Content {
    content_kind: Option<ContentKind>,
    text: Option<Secret>,
    files: Vec<FileInfo>,
    remove: Vec<Ulid>,
    /// A call's start body.
    call: Option<CallBody>,
    /// More of the plaintext's fields, as a JSON object: a sticker, a question's tree or an answer.
    fields: Option<Secret>,
    /// The platform's handles for `files`, for its pending message.
    handles: Vec<u64>,
    /// A sticker message's sticker, for its pending message.
    sticker: Option<Ulid>,
    /// A reaction's emoji, for its pending message.
    emoji: Option<String>,
    /// An answer or an answer's edit, for its pending message.
    answer: Option<Answer>,
    /// An ack, for its pending message.
    ack: Option<Ack>,
    /// A group's or channel's topic, signed in the header. None for General.
    topic: Option<Ulid>,
    /// The main-list message whose thread this goes in, signed in the header.
    thread_seq: Option<u64>,
}

/// An ack waiting for the server to take the arrangement it accepted.
struct WaitingAck {
    folders: ChatFolders,
    chat: Ulid,
    ack: Ack,
}

/// The call this device has joined.
struct ActiveCall {
    chat: Ulid,
    call_seq: u64,
    epoch: u64,
    consent: bool,
    recording: bool,
    recording_n: u64,
    saved_keys: HashSet<u64>,
    pending_keys: HashMap<u64, CallText>,
}

/// A file message's files going up, one at a time, before the message joins the queue.
#[derive(Serialize, Deserialize)]
struct Upload {
    chat: Ulid,
    content_kind: ContentKind,
    text: Option<Secret>,
    files: Vec<UpFile>,
    /// The file going up now.
    current: usize,
    /// The message it answers.
    reply: Option<Pointer>,
    topic: Option<Ulid>,
    thread_seq: Option<u64>,
    #[serde(skip)]
    retained: bool,
    #[serde(default)]
    ready: bool,
}

#[derive(Serialize, Deserialize)]
struct UpFile {
    handle: u64,
    allocation: Ulid,
    info: FileInfo,
    /// The next chunk to read and put.
    next: u64,
}

/// A file coming down into the platform's handle.
struct Download {
    info: FileInfo,
    retained: bool,
    next: u64,
}

/// The source and its public message metadata, sealed as part of the outgoing intent.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachmentSource {
    pub source: Secret,
    pub spec: FileSpec,
}

#[derive(Clone, Serialize, Deserialize)]
struct UploadFile {
    job: Ulid,
    allocation: Ulid,
    info: FileInfo,
    staged: bool,
    digests: Vec<[u8; 32]>,
    received: u64,
}

/// Volatile upload work is rebuilt from the saved job and the server's acknowledged count.
struct ActiveUpload {
    local: u64,
    index: usize,
    phase: UploadPhase,
    verifying: Vec<[u8; 32]>,
    staging_only: bool,
}

enum UploadPhase {
    Prepare,
    VerifyExpired,
    Check,
    Send,
    Wait,
}

enum UploadHttp {
    Create,
    Status,
    Put(u64),
}

enum FileStoreWait {
    Stage(u64),
    UploadRead { local: u64, n: u64, preparing: bool },
    DownloadWrite { job: Ulid, n: u64 },
    Finalize(Ulid),
    Promote(Ulid),
    Remove(Ulid),
    Clear,
}

#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadRecord {
    pub id: Ulid,
    pub order: u64,
    pub sealed: Bytes,
}

#[derive(Serialize, Deserialize)]
struct DownloadPayload {
    order: u64,
    attachment: Attachment,
    topic: Option<Ulid>,
    info: FileInfo,
    written: std::collections::BTreeSet<u64>,
    status: TransferStatus,
    retry: usize,
    #[serde(default)]
    reuse_upload: bool,
}

impl DownloadPayload {
    fn event(&self, job: Ulid) -> Event {
        Event::FileJob {
            job,
            action: None,
            attachment: Some(self.attachment),
            done: self.written.len() as u64,
            total: self.info.chunks,
            status: self.status.clone(),
        }
    }
}

impl FileStoreWait {
    fn upload(&self) -> Option<u64> {
        match self {
            Self::Stage(local) | Self::UploadRead { local, .. } => Some(*local),
            _ => None,
        }
    }

    fn file(&self) -> Option<Ulid> {
        match self {
            Self::DownloadWrite { job, .. }
            | Self::Finalize(job)
            | Self::Promote(job)
            | Self::Remove(job) => Some(*job),
            _ => None,
        }
    }
}

enum TransferHttp {
    Upload { local: u64, request: UploadHttp },
    Download { job: Ulid, n: u64 },
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum Which {
    Received,
    Seen,
}

/// What a frame's `ref` waits for.
#[derive(Clone, Serialize, Deserialize)]
enum Waiting {
    CreatedDirect {
        peer: Ulid,
        candidate: Ulid,
    },
    CreatedGroup {
        chat: Ulid,
        chat_type: ChatType,
        profile: Box<ChatProfileItem>,
    },
    ScriptClaim {
        chat: Ulid,
        seq: u64,
    },
    Content {
        chat: Ulid,
        local: u64,
    },
    Commit {
        chat: Ulid,
        local: u64,
        plan: Plan,
    },
    /// A `sync` page, of every chat or only `chat`.
    Sync {
        chat: Option<Ulid>,
    },
    Range {
        chat: Ulid,
        first_seq: u64,
        last_seq: u64,
    },
    GroupInfo {
        chat: Ulid,
        epoch: u64,
    },
    Wraps {
        chat: Ulid,
        epoch: u64,
    },
    Position {
        chat: Ulid,
        which: Which,
        up_to: u64,
    },
    /// A new folder's id.
    FolderId,
    /// A new folder's id for the suggestion at `seq` being accepted.
    SuggestionFolder {
        chat: Ulid,
        seq: u64,
        folder: FolderSuggestion,
    },
    /// A `chat_folders` frame: kept until the server takes this arrangement.
    Folders {
        folders: ChatFolders,
    },
    /// A `kv` frame: this account's settings.
    Kv,
    /// A `kv_set` frame: the change in flight.
    KvSet,
    /// A new topic's id.
    OutboxId {
        draft: Ulid,
    },
    /// A chat's members.
    Members,
    /// This device left: once the server took it, the chat goes.
    Left {
        chat: Ulid,
    },
    /// A `topics` frame from this device: once the server took it, this device is shown the new
    /// topics and a chat that lost a topic is synced, as the push of it goes to every device but
    /// this one.
    TopicsSaved {
        chat: Ulid,
        on: bool,
        topic_list: Vec<TopicName>,
        removed: bool,
    },
    /// A `chat_options` frame from this device: once the server took it, this device is shown
    /// them, as their push goes to every device but this one.
    OptionsSaved {
        chat: Ulid,
        options: ChatOptions,
    },
    /// A `findable` frame from this device, shown to it once the server took it, the same way.
    FindableSaved {
        chat: Ulid,
        findable: Option<FindableItem>,
    },
    /// This account's answer to an invitation: accepted, its device joins.
    InviteAnswer {
        chat: Ulid,
        accept: bool,
    },
    RecordingKey {
        chat: Ulid,
        call_seq: u64,
        epoch: u64,
    },
    Transient,
    Presence,
    Done,
}

/// A `sync` under way: one at a time, of every chat or only `chat`.
struct SyncRun {
    chat: Option<Ulid>,
    /// A scoped sync from the beginning can refresh rows after a visibility change.
    full: bool,
    /// Its first page carries the chats list.
    first: bool,
}

/// Rows handed to the platform to keep. Once kept, `since` moves to `last`, and a `sync` page goes
/// on to its next one or ends.
struct RowsSave {
    rows: ArchiveRows,
    last: Option<SyncPosition>,
    page: Option<PageSaved>,
    inbox: Option<InboxRecord>,
    live: bool,
}

/// The saved data needed to process received server input again after restart.
#[derive(PartialEq, Eq, Serialize, Deserialize)]
enum InboxPayload {
    Rows {
        rows: ArchiveRows,
        last: Option<SyncPosition>,
        live: bool,
    },
    Frame(Box<ServerFrame>),
    Rest {
        job: Ulid,
        attempt: Ulid,
        status: u16,
        body: Secret,
    },
}

struct InboxSave {
    record: InboxRecord,
    payload: InboxPayload,
    page: Option<PageSaved>,
}

struct Revocation {
    account: Ulid,
    ended: Ulid,
    statement: Vec<u8>,
    inbox: Option<InboxRecord>,
}

struct Revoking {
    record: InboxRecord,
    device: Ulid,
    chats: Vec<Ulid>,
}

impl InboxSave {
    fn rows(&self) -> &[MessageFrame] {
        match &self.payload {
            InboxPayload::Rows { rows, .. } => &rows.message_list,
            InboxPayload::Frame(frame) => match frame.as_ref() {
                ServerFrame::Chats { message_list, .. } => message_list,
                _ => &[],
            },
            InboxPayload::Rest { .. } => &[],
        }
    }
}

#[derive(PartialEq, Eq)]
enum StorageStatus {
    Unloaded,
    Loading,
    Ready,
    Paused,
    Closed,
}

enum EventStoreWait {
    Load {
        resume: bool,
        token: Option<Secret>,
    },
    OutboxDependency {
        id: Ulid,
    },
    Read,
    Scan,
    #[cfg(feature = "script")]
    ScriptScan {
        action: Ulid,
    },
    Attachment(Attachment),
    Previews,
}

enum EventWriteFor {
    Inbox(u64),
    Outbox(u64),
    Snapshot(u64),
    Clear,
}

struct EventWrite {
    what: EventWriteFor,
    request: Box<EventStoreRequest>,
}

struct Storage {
    scope: StorageScope,
    limits: DownloadLimits,
    status: StorageStatus,
    order: u64,
    waiting: HashMap<u64, EventStoreWait>,
    /// Serialize transactions even when the platform runs requests on independent tasks.
    writes: VecDeque<EventWrite>,
    writing: Option<(u64, EventWrite)>,
    write_paused: bool,
    retry_at: Option<i64>,
    attempts: usize,
    inserting: HashMap<u64, InboxSave>,
    ready: Vec<InboxSave>,
    revoking: Vec<Revoking>,
    problems: HashMap<(Ulid, u64), Option<Problem>>,
    verified_deletes: HashSet<(Ulid, u64)>,
    /// Inbox data already dispatched to the consumer, awaiting durable completion.
    consumed: BTreeMap<u64, (InboxRecord, ArchiveRows)>,
    preview_list: Option<Vec<ChatItem>>,
    outbox: BTreeMap<u64, OutboxEntry>,
    outbox_changes: BTreeMap<u64, bool>,
    rules_seen: Vec<RulesSeen>,
    submissions: VecDeque<OutboxSubmission>,
    reading_dependency: bool,
    outbox_synced: bool,
    file_waiting: HashMap<u64, FileStoreWait>,
    transfer_http: HashMap<u64, TransferHttp>,
    active_upload: Option<ActiveUpload>,
    downloads: HashMap<Ulid, DownloadPayload>,
    download_changes: HashSet<Ulid>,
    download_remove: Vec<Ulid>,
    /// Chunk slots stay occupied until the file store has answered.
    download_chunks: HashMap<Ulid, HashSet<u64>>,
    file_cleanup: HashSet<Ulid>,
    cleanup_retry_at: Option<i64>,
    clear_files: bool,
}

struct LoadedStore {
    last_order: u64,
    inbox: Vec<InboxRecord>,
    outbox: Vec<OutboxRecord>,
    downloads: Vec<DownloadRecord>,
}

struct OutboxSubmission {
    id: Ulid,
    intent: OutboxIntent,
    chat: Option<Ulid>,
    pointer: Option<Pointer>,
    depends_on: Vec<Ulid>,
    receipts: HashMap<Ulid, Option<OutboxEntry>>,
}

#[derive(Default)]
struct ResolvedDependencies {
    pending: Vec<Ulid>,
    pointer_seq: Option<u64>,
    allocated: BTreeMap<Ulid, Ulid>,
}

fn same_intent(first: &OutboxIntent, second: &OutboxIntent) -> bool {
    let encode = |intent| serde_json::to_vec(intent).map(zeroize::Zeroizing::new);
    matches!((encode(first), encode(second)), (Ok(a), Ok(b)) if a == b)
}

fn message_intent(command: &Command) -> Option<(Ulid, Option<Pointer>)> {
    match command {
        Command::SendText { chat, reply, .. }
        | Command::SendScriptText { chat, reply, .. }
        | Command::SendAttachments { chat, reply, .. }
        | Command::SendSticker { chat, reply, .. }
        | Command::SendGraph { chat, reply, .. }
        | Command::SendScriptRequest { chat, reply, .. }
        | Command::SendQuestion { chat, reply, .. }
        | Command::SendSuggestion { chat, reply, .. } => Some((*chat, *reply)),
        Command::Edit { chat, target, .. }
        | Command::EditAnswer { chat, target, .. }
        | Command::Delete { chat, target, .. }
        | Command::SendReaction {
            chat, on: target, ..
        } => Some((*chat, Some(*target))),
        Command::SendAnswer { chat, .. }
        | Command::SendActivity { chat, .. }
        | Command::SendScriptResult { chat, .. }
        | Command::SendOwnershipOffer { chat, .. }
        | Command::RequestScriptCapabilities { chat }
        | Command::ReplyScriptCapabilities { chat, .. }
        | Command::DeclineSuggestion { chat, .. } => Some((*chat, None)),
        _ => None,
    }
}

fn durable_rest(asked: &Asked) -> bool {
    matches!(
        asked,
        Asked::CreateChat { .. }
            | Asked::DirectPackages { .. }
            | Asked::PublishDirect { .. }
            | Asked::PutProfile { .. }
            | Asked::AddPhoto { .. }
            | Asked::Names
            | Asked::Terminate { .. }
            | Asked::AgentChanged
            | Asked::AgentEnded {
                end: AgentEnd::Revoke | AgentEnd::Disable,
                ..
            }
            | Asked::ChatPhotoFile { .. }
            | Asked::ChatPhotoChunk { .. }
            | Asked::AddClaim { .. }
            | Asked::JoinInfo { .. }
            | Asked::OutboxAgentTarget { .. }
    )
}

fn durable_frame(frame: &ClientFrame) -> bool {
    matches!(
        frame,
        ClientFrame::CreateGroup { .. }
            | ClientFrame::CreateDirect { .. }
            | ClientFrame::CreateTopic { .. }
            | ClientFrame::Seen { .. }
            | ClientFrame::Draft { .. }
            | ClientFrame::ChatFolders { .. }
            | ClientFrame::FolderId { .. }
            | ClientFrame::KvSet { .. }
            | ClientFrame::ChatRemove { .. }
            | ClientFrame::ChatRemovePair { .. }
            | ClientFrame::Leave { .. }
            | ClientFrame::ChatRole { .. }
            | ClientFrame::JoinRequest { .. }
            | ClientFrame::JoinCancel { .. }
            | ClientFrame::JoinDecline { .. }
            | ClientFrame::Invite { .. }
            | ClientFrame::InviteAnswer { .. }
            | ClientFrame::Topics { .. }
            | ClientFrame::ChatProfile { .. }
            | ClientFrame::ChatOptions { .. }
            | ClientFrame::Findable { .. }
            | ClientFrame::TopicProfile { .. }
            | ClientFrame::TopicOptions { .. }
            | ClientFrame::TopicRole { .. }
    )
}

fn management_scope(command: &Command) -> Option<Option<Ulid>> {
    match command {
        Command::Seen { chat, .. }
        | Command::Draft { chat, .. }
        | Command::ChatPhoto { chat, .. }
        | Command::AddMembers { chat, .. }
        | Command::RemoveMembers { chat, .. }
        | Command::LetIn { chat, .. }
        | Command::SetRole { chat, .. }
        | Command::Leave { chat }
        | Command::RemoveChat { chat }
        | Command::RemoveOwnedPair { chat, .. }
        | Command::AskToJoin { chat, .. }
        | Command::CancelAsk { chat }
        | Command::DeclineAsk { chat, .. }
        | Command::AnswerInvite { chat, .. }
        | Command::Topics { chat, .. }
        | Command::CreateTopic { chat, .. }
        | Command::ChatProfile { chat, .. }
        | Command::TopicProfile { chat, .. }
        | Command::TopicPhoto { chat, .. }
        | Command::TopicOptions { chat, .. }
        | Command::TopicRole { chat, .. }
        | Command::ChatOptions { chat, .. }
        | Command::Findable { chat, .. }
        | Command::AcceptSuggestion { chat, .. } => Some(Some(*chat)),
        Command::StartChat { .. }
        | Command::CreateChat { .. }
        | Command::SaveProfile { .. }
        | Command::SetPhoto { .. }
        | Command::RemovePhoto
        | Command::SetNames { .. }
        | Command::Kv { .. }
        | Command::Folders { .. }
        | Command::UpdateAgent { .. }
        | Command::AgentProfile { .. }
        | Command::AgentPhoto { .. } => Some(None),
        _ => None,
    }
}

impl Command {
    /// Whether this command can be submitted durably, and its chat when it has one.
    pub fn outbox_scope(&self) -> Option<Option<Ulid>> {
        if let Some((chat, _)) = message_intent(self) {
            return Some(Some(chat));
        }
        if matches!(
            self,
            Self::Terminate { .. } | Self::RevokeAgentToken { .. } | Self::DisableAgent { .. }
        ) {
            return Some(None);
        }
        management_scope(self)
    }
}

/// What follows a kept page if its connection is still current.
enum PageSaved {
    Sync {
        chat: Option<Ulid>,
        more: bool,
        generation: u64,
    },
    Range {
        chat: Ulid,
        generation: u64,
    },
}

/// What the platform can show for a durable action.
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum OutboxStatus {
    Queued,
    Attempting,
    Retrying { at: i64, code: String },
    WaitingForInvitation,
    NeedsPassword,
    AttachmentPaused { code: String },
    Discarded,
    Failed { code: String },
    OutcomeUnknown,
    Succeeded { seq: Option<u64> },
    Unsaved { error: StorageError },
}

#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OutboxCommand(pub Box<Command>);

impl PartialEq for OutboxCommand {
    fn eq(&self, other: &Self) -> bool {
        let encode = |command| serde_json::to_vec(command).map(zeroize::Zeroizing::new);
        matches!((encode(&self.0), encode(&other.0)), (Ok(a), Ok(b)) if a == b)
    }
}

impl Eq for OutboxCommand {}

/// What was supplied at submission, before any dependencies or attempts were resolved.
#[derive(Clone, Serialize, Deserialize)]
enum OutboxIntent {
    User {
        command: Box<Command>,
        depends_on: Vec<Ulid>,
        new_ids: Vec<Ulid>,
    },
    Keys(Plan),
    Terminate {
        device: Ulid,
        signature: Bytes,
    },
    AgentEnd {
        target: AgentItem,
        end: AgentEnd,
        statement: Option<AgentStatement>,
    },
}

#[derive(Clone, Serialize, Deserialize)]
enum ManagementAttempt {
    Frame {
        id: Ulid,
        frame: Box<ClientFrame>,
        waiting: Waiting,
        base: Option<serde_json::Value>,
    },
    Rest {
        id: Ulid,
        request: Secret,
        password: bool,
    },
}

enum Recovery {
    Confirmed,
    Retry,
    Restart,
    Failed(&'static str),
    Unknown,
}

fn check_evidence(
    base: Option<serde_json::Value>,
    current: Option<serde_json::Value>,
    wanted: Option<serde_json::Value>,
) -> Recovery {
    let (Some(current), Some(wanted)) = (current, wanted) else {
        return Recovery::Unknown;
    };
    if current == wanted {
        Recovery::Confirmed
    } else if base.as_ref() == Some(&current) {
        Recovery::Retry
    } else {
        Recovery::Failed("conflict")
    }
}

fn check_changed_fields<T: Serialize + DeserializeOwned>(
    base: Option<serde_json::Value>,
    current: Option<serde_json::Value>,
    wanted: &mut T,
) -> Recovery {
    use serde_json::Value::Object;
    let (Some(Object(base)), Some(Object(mut current)), Ok(Object(desired))) =
        (base, current, serde_json::to_value(&*wanted))
    else {
        return Recovery::Unknown;
    };
    let keys: HashSet<_> = base.keys().chain(desired.keys()).cloned().collect();
    let mut changed = false;
    for key in keys {
        let previous = base.get(&key);
        let desired = desired.get(&key);
        let found = current.get(&key);
        if desired == previous || desired == found {
            continue;
        }
        if previous != found {
            return Recovery::Failed("conflict");
        }
        if let Some(desired) = desired {
            current.insert(key, desired.clone());
        } else {
            current.remove(&key);
        }
        changed = true;
    }
    if !changed {
        return Recovery::Confirmed;
    }
    let Ok(rebased) = serde_json::from_value(Object(current)) else {
        return Recovery::Unknown;
    };
    *wanted = rebased;
    Recovery::Retry
}

impl ManagementAttempt {
    fn id(&self) -> Ulid {
        match self {
            Self::Frame { id, .. } => *id,
            Self::Rest { id, .. } => *id,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum ChatSuggestionStep {
    Create,
    AddMember,
    Invite,
    WaitForInvitation,
    SetModerator,
    Acknowledge,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct ChatSuggestionProgress {
    group: Ulid,
    agent: Ulid,
    step: ChatSuggestionStep,
}

#[derive(Clone, Serialize, Deserialize)]
struct OutboxPayload {
    order: u64,
    priority: OutboxPriority,
    chat: Option<Ulid>,
    intent: OutboxIntent,
    pending: Vec<Ulid>,
    pointer_seq: Option<u64>,
    status: OutboxStatus,
    signed: Option<SignedAttempt>,
    management: VecDeque<ManagementAttempt>,
    allocated: BTreeMap<Ulid, Ulid>,
    key_plan: Option<Plan>,
    after_folders: Option<(Ulid, Ack)>,
    #[serde(default)]
    chat_suggestion: Option<ChatSuggestionProgress>,
    retry: usize,
    reconcile_at: Option<i64>,
    #[serde(default)]
    uploads: Vec<UploadFile>,
    #[serde(default)]
    uploads_ready: bool,
}

struct OutboxEntry {
    record: OutboxRecord,
    payload: OutboxPayload,
    inserting: bool,
}

struct OutboxSaved {
    local: u64,
    status: OutboxStatus,
    launch: bool,
}

impl OutboxEntry {
    fn action_chat(&self) -> Option<Ulid> {
        match self.payload.chat_suggestion {
            Some(progress)
                if matches!(
                    progress.step,
                    ChatSuggestionStep::AddMember
                        | ChatSuggestionStep::Invite
                        | ChatSuggestionStep::WaitForInvitation
                        | ChatSuggestionStep::SetModerator
                ) =>
            {
                Some(progress.group)
            }
            _ => self.record.chat,
        }
    }

    fn open(device: &Device, hostname: &str, record: OutboxRecord) -> Option<Self> {
        let plain = device
            .outbox_payload(hostname, record.id, &record.sealed.0, true)
            .ok()?;
        let payload: OutboxPayload = serde_json::from_slice(&plain).ok()?;
        if payload.order != record.order
            || payload.priority != record.priority
            || payload.chat != record.chat
            || record.completed
                != matches!(
                    payload.status,
                    OutboxStatus::Succeeded { .. } | OutboxStatus::Discarded
                )
        {
            return None;
        }
        Some(Self {
            record,
            payload,
            inserting: false,
        })
    }

    fn seal(&mut self, device: &Device, hostname: &str) -> Result<(), StorageError> {
        let plain = serde_json::to_vec(&self.payload)
            .map(zeroize::Zeroizing::new)
            .map_err(|_| StorageError::Corrupt)?;
        let sealed = device
            .outbox_payload(hostname, self.record.id, &plain, false)
            .map_err(|_| StorageError::Io)?;
        self.record.sealed = Bytes(sealed.to_vec());
        self.record.completed = matches!(
            self.payload.status,
            OutboxStatus::Succeeded { .. } | OutboxStatus::Discarded
        );
        Ok(())
    }

    fn event(&self) -> Event {
        let command = match &self.payload.intent {
            OutboxIntent::User { command, .. } => Some(OutboxCommand(command.clone())),
            OutboxIntent::Keys(_)
            | OutboxIntent::Terminate { .. }
            | OutboxIntent::AgentEnd { .. } => None,
        };
        Event::Outbox {
            id: self.record.id,
            chat: self.record.chat,
            status: self.payload.status.clone(),
            command,
            allocated: if matches!(self.payload.status, OutboxStatus::Succeeded { .. }) {
                self.payload.allocated.clone()
            } else {
                BTreeMap::new()
            },
        }
    }
}

/// What a save is for.
enum Saving {
    State {
        agent_activation: bool,
        received: HashMap<Ulid, u64>,
        welcomes: HashSet<Ulid>,
        inbox_left: Vec<(u64, Vec<MessageFrame>)>,
        outbox: Vec<OutboxSaved>,
        downloads: Vec<Event>,
        removed_downloads: Vec<Ulid>,
        #[cfg(feature = "script")]
        script_revisions: Vec<(Ulid, u64, u64)>,
        #[cfg(feature = "script")]
        script_cleanup_pending: bool,
    },
    Commit {
        chat: Ulid,
        local: u64,
        frame: Box<SendFrame>,
        plan: Plan,
    },
}

enum AgentActivation {
    AwaitingWords(AgentBootstrap),
    Saving,
    Proving,
}

/// A signed frame is recovered from sync by signature, using the bookmark saved before it went.
#[derive(Clone, Serialize, Deserialize)]
struct SignedAttempt {
    frame: Box<SendFrame>,
    plan: Option<Plan>,
    since: Option<i64>,
}

impl SignedAttempt {
    fn waiting(&self, local: u64) -> Waiting {
        let chat = self.frame.chat;
        match &self.plan {
            Some(plan) => Waiting::Commit {
                chat,
                local,
                plan: plan.clone(),
            },
            None => Waiting::Content { chat, local },
        }
    }

    fn matches(&self, row: &MessageFrame) -> bool {
        let frame = &self.frame;
        row.chat == frame.chat
            && !row.hidden
            && row.kind == Some(frame.kind)
            && row.content_kind == frame.content_kind
            && row.encrypted == Some(frame.encrypted)
            && row.epoch == frame.epoch
            && row.pointer_seq == frame.pointer_seq
            && row.topic == frame.topic
            && row.thread_seq == frame.thread_seq
            && row.client_sent_at == Some(frame.client_sent_at)
            && row.body.as_ref() == Some(&frame.body)
            && row.signature.as_ref() == Some(&frame.signature)
    }
}

/// A device whose stamp has been checked.
#[derive(Clone, Copy)]
struct KnownDevice {
    account: Ulid,
    public: [u8; 32],
    master: [u8; 32],
}

/// What the snapshot's shelf holds, as JSON: enough to show the chat list, its previews and every
/// opened message with no network. Everything in it is checked again when the server answers.
#[derive(Default, Serialize, Deserialize)]
struct Shelf {
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    chat_list: Vec<ChatItem>,
    /// Contiguous archive rows that this snapshot's state has processed.
    #[serde(default)]
    received: HashMap<Ulid, u64>,
    #[serde(default)]
    account_list: Vec<AccountInfo>,
    #[serde(default)]
    device_list: Vec<ShelfDevice>,
    #[serde(default)]
    profile_list: Vec<ProfileState>,
    /// The server's last arrangement of folders, so a start with no network shows it.
    #[serde(default)]
    folders: Option<ChatFolders>,
    /// An arrangement the server has not taken yet.
    #[serde(default)]
    folders_out: Option<ChatFolders>,
    /// This account's settings, still sealed, with any change of this device's own on top.
    #[serde(default)]
    kv: Vec<KvItem>,
    #[serde(default)]
    kv_version: Option<u64>,
    /// A change the server has not taken yet.
    #[serde(default)]
    kv_out: Option<KvChange>,
    /// This account's own join requests and invitations as last shown, so the next `chats` list
    /// that leaves one out shows it gone, after a restart too.
    #[serde(default)]
    asked_list: Vec<RequestItem>,
    #[serde(default)]
    invitation_list: Vec<InvitationItem>,
    /// Shares received before this device has joined the chat that carries them.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    profile_keys_waiting: HashMap<Ulid, Vec<ProfileKeyItem>>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    archive_refresh: HashMap<Ulid, HashSet<Ulid>>,
    /// A fresh copy of one of these rows can open after this device gets more history keys.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    reopen_rows: HashMap<Ulid, HashSet<u64>>,
    #[serde(default, skip_serializing_if = "HashSet::is_empty")]
    file_cleanup: HashSet<Ulid>,
    #[cfg(feature = "script")]
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    script_policies: HashMap<Ulid, crate::script::Policy>,
    #[cfg(feature = "script")]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    script_runs: Vec<crate::script::Journal>,
    #[cfg(feature = "script")]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    script_completions: Vec<crate::script::Completion>,
    /// The other snapshot slot can still contain the journal until the next save.
    #[cfg(feature = "script")]
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    script_cleanup_pending: bool,
}

#[derive(Serialize, Deserialize)]
struct ShelfDevice {
    device: Ulid,
    account: Ulid,
    public: Bytes,
    master: Bytes,
}

/// How far this device has received or seen a chat, and what the server has confirmed.
#[derive(Default)]
struct Position {
    wanted: u64,
    acked: u64,
    at: i64,
    asked: bool,
}

/// What can happen to a message waiting to be sealed.
enum Seal {
    Now,
    Wait,
    /// A rotation was just planned, so plans run again before sending.
    Planned,
    Fail(&'static str),
}

/// What applying one commit did.
enum Applied {
    Nothing,
    Changed,
}

#[derive(Default)]
struct ChatState {
    chat_type: Option<ChatType>,
    /// The accounts in it, this one included.
    member_list: Vec<Ulid>,
    /// The last sequence id handled with nothing missing below it, once known.
    known: Option<u64>,
    /// The server time of `known`'s message, where a `sync` of this chat alone starts.
    known_at: Option<i64>,
    oldest_seq: Option<u64>,
    /// Sync, then match what was in flight before resending it.
    verify: bool,
    /// Live frames kept while busy, handled in order after.
    buffer: Vec<MessageFrame>,
    /// Saved rows waiting for a missing predecessor.
    saved_ahead: BTreeMap<u64, MessageFrame>,
    latest_seq: u64,
    /// A range request is on the wire or its page is being saved.
    repairing: bool,
    /// A refused or unsuccessful repair waits for the next sync.
    repair_failed: bool,
    /// Messages waiting for their epoch or for the chat to be joined.
    waiting: Vec<MessageFrame>,
    /// Commits whose group has to rejoin before their outcome is final.
    commit_waiting: Vec<(MessageFrame, Problem)>,
    /// Messages waiting for their device's key, oldest first.
    unknown: Vec<MessageFrame>,
    /// Call text waiting for its device's key, the same way.
    unknown_calls: Vec<CallEvent>,
    fetching_devices: bool,
    /// Plans waiting for the members' keys.
    plan_list: Vec<Plan>,
    /// Retried after catching up, having lost to another commit.
    retry: Option<Plan>,
    /// Starting, joining or rejoining is under way.
    joining: bool,
    /// A rotation is planned or in flight.
    rotating: bool,
    /// Something was refused as sealed under an older key, and a `sync` brings the commits it
    /// missed before anything is sealed again.
    catching_up: bool,
    join_attempt: usize,
    join_at: Option<i64>,
    received: Position,
    received_durable: u64,
    seen: Position,
    group_info_out: Option<(u64, Vec<u8>)>,
    wraps_out: Option<(u64, Vec<WrapItem>)>,
    /// A group info or wraps frame is waiting for its answer.
    uploading: bool,
    /// A started chat's devices to add, once its first group info and wraps are up.
    start_packages: Option<Vec<KeyPackageItem>>,
    /// The server's list of its members' devices has come at least once, so a group's or
    /// channel's commits wrap to everyone in it.
    members_known: bool,
    /// A group's or channel's profile, opened, and its version.
    profile: Option<(ChatProfilePlain, u64)>,
    /// Whether its topics show, and its live topics in order.
    topics: Option<TopicsBody>,
    /// A profile sealed at an epoch this device could not open yet, tried again once it is ready.
    profile_waiting: Option<ChatProfileItem>,
    /// Each topic's own settings this account may see, General's under `GENERAL_TOPIC`.
    topic_settings: HashMap<Ulid, TopicItem>,
    /// Topics hidden from this account, whose messages the server withheld until they show again.
    hidden_topics: HashSet<Ulid>,
    /// Topics shown again, whose withheld messages the next `sync` of this chat opens though they
    /// sit below `known`, with every edit, since an edit's topic is its target's.
    refill: HashSet<Ulid>,
    refresh_archive: bool,
    reopen_rows: HashSet<u64>,
    /// Topics' profiles, opened, and their versions.
    topic_profiles: HashMap<Ulid, (TopicProfilePlain, u64)>,
}

#[derive(PartialEq, Eq)]
enum Socket {
    Down,
    Connecting,
    Up,
}

/// One device's client. See the module's documentation.
pub struct Client {
    auth: Auth,
    platform: Platform,
    storage: Option<Storage>,
    token: Option<Secret>,
    account: Option<Ulid>,
    username: Option<String>,
    device: Option<Device>,
    /// The words' keys, only while setting up or restoring, so a running device cannot unwrap
    /// history or add a device.
    keys: Option<AccountKeys>,
    /// Chats still restoring with the words' keys.
    restoring: HashSet<Ulid>,
    next_id: u64,
    /// The tag of the [`Input::Tagged`] command this step works for, taken from the input or from
    /// what the input answers.
    tagging: Option<u64>,
    failure_scope: Option<FailureScope>,
    /// What tagged commands asked and wait for, each with its command's tag.
    tag_keys: HashMap<TagKey, u64>,
    /// Each tagged command not yet answered.
    tagged: HashMap<u64, TagState>,
    asked: HashMap<u64, Request>,
    /// Background requests to send again, with when.
    later: Vec<(i64, Request)>,
    saving: HashMap<u64, Saving>,
    welcome_acks: HashSet<Ulid>,
    save_failing: bool,
    save_attempt: usize,
    save_at: Option<i64>,
    socket: Socket,
    /// No reconnecting: the session is gone or the device is over its limit.
    stopped: bool,
    /// Asked to log in again, and not since logged in.
    session_lost: bool,
    /// An agent's token, so a lost session logs in again by itself.
    agent_token: Option<Secret>,
    agent_activation: Option<AgentActivation>,
    /// Over the device limit, until a device is terminated.
    limited: bool,
    /// A device registration refused at the limit, to try again once one is terminated.
    register_restore: Option<bool>,
    /// Accounts whose chat is being started.
    starting: HashSet<Ulid>,
    retry: usize,
    retry_at: Option<i64>,
    woken_at: Option<i64>,
    last_heard: i64,
    /// When the unanswered `ping` went, if one did.
    ping_sent_at: Option<i64>,
    /// `ping_after`, `ping_every` and `ping_timeout`, in milliseconds.
    ping: Option<(i64, i64, i64)>,
    waiting: HashMap<Ulid, Waiting>,
    queue: Queue<Item>,
    /// What has been sent and not answered, by queue id, to match or resend after a reconnect.
    in_flight: HashMap<u64, SignedAttempt>,
    /// The durable action whose command is being built in this step.
    building_outbox: Option<u64>,
    outbox_http: HashMap<u64, (u64, Ulid)>,
    outbox_reconciled: HashSet<Ulid>,
    outbox_passwords: HashMap<Ulid, Secret>,
    known_agents: HashMap<Ulid, AgentItem>,
    commit_busy: bool,
    /// Chats still matching what was in flight after a reconnect. Nothing new goes meanwhile.
    verifying: usize,
    chats: HashMap<Ulid, ChatState>,
    accounts: HashMap<Ulid, AccountInfo>,
    asked_accounts: HashSet<Ulid>,
    #[cfg(feature = "script")]
    script_policies: HashMap<(Ulid, Ulid), crate::script::Policy>,
    #[cfg(feature = "script")]
    script_default_policy: Option<crate::script::Policy>,
    #[cfg(feature = "script")]
    script_claims: HashSet<(Ulid, u64)>,
    #[cfg(feature = "script")]
    script_runs: BTreeMap<(Ulid, u64), (crate::script::Journal, u64)>,
    #[cfg(feature = "script")]
    script_completions: BTreeMap<(Ulid, u64), crate::script::Completion>,
    #[cfg(feature = "script")]
    script_cleanup_pending: bool,
    /// Invitations waiting for their account's keys, which their name is sealed to.
    inviting: Vec<(Ulid, Ulid)>,
    /// The note an add's invitations carry, by chat and account, until each is sealed.
    invite_notes: HashMap<(Ulid, Ulid), String>,
    /// Every device whose stamp has been checked.
    devices: HashMap<Ulid, KnownDevice>,
    /// The last chat list the server sent, previews included, kept in the snapshot's shelf.
    chat_cache: Vec<ChatItem>,
    /// The server's last arrangement of folders, still sealed.
    folders: Option<ChatFolders>,
    /// An arrangement the server has not taken yet, sent on every connection until it is.
    folders_out: Option<ChatFolders>,
    /// Acks of accepted suggestions, each sent once the server takes its arrangement. Memory only,
    /// like the queue: one lost costs a second tap, which changes nothing more.
    acks_waiting: Vec<WaitingAck>,
    /// Whether the app is on screen, as the platform last said, sent as `presence`.
    in_app: bool,
    agent_busy: bool,
    /// Having trouble, and its text, as the platform last said, sent with `in_app`.
    trouble: bool,
    presence_text: Option<String>,
    /// This account's settings, still sealed, sorted by name, with this device's changes on top.
    kv: Vec<KvItem>,
    /// The server's version of them, once it has said.
    kv_version: Option<u64>,
    /// Changes not yet sent, which go once the server's version is known on this connection.
    kv_out: Option<KvChange>,
    /// The change sent and not yet answered.
    kv_flight: Option<KvChange>,
    /// This connection's `kv` has been answered, so a change can be based on its version.
    kv_ready: bool,
    /// Ending statements waiting for their account's master key.
    revocations: Vec<Revocation>,
    uploads: HashMap<u64, Upload>,
    next_upload: u64,
    downloads: HashMap<u64, Download>,
    call: Option<ActiveCall>,
    /// Call events already shown, since one can come over the WebSocket and on the call's track.
    call_events_shown: HashSet<(Ulid, u64, u64)>,
    /// Only the latest call detail waiting for device identities, with its rows still encrypted.
    opening_call: Option<(Ulid, u64, Vec<CallEvent>)>,
    /// Each call's outcome and end time, from its `end` row, by chat and call.
    call_ends: HashMap<(Ulid, u64), (CallOutcome, i64)>,
    /// Where the next `sync` starts, as the device's snapshot keeps it.
    since: Option<i64>,
    sync_run: Option<SyncRun>,
    /// `sync` scopes and timestamps asked for while one ran.
    sync_next: Vec<(Option<Ulid>, Option<i64>)>,
    /// A reconnect's archive is ready after its sequence repairs.
    archive_sync_pending: bool,
    /// Counts connections, so a page kept after its connection closed asks for nothing more.
    sync_generation: u64,
    /// Chats the list said were at a newer epoch than this device, checked once a `sync` ends.
    behind: Vec<(Ulid, u64)>,
    rows_saving: HashMap<u64, RowsSave>,
    /// Archive reads under way: the chat, and whether it is older messages.
    reading: HashMap<u64, Ulid>,
    /// The search through the archive, while one is under way or can go on.
    scan: Option<Scan>,
    #[cfg(feature = "script")]
    script_scans: HashMap<Ulid, (Scan, Vec<crate::script::SearchHit>)>,
    /// This account's devices, as handed to the platform.
    own_devices: Vec<Ulid>,
    profiles: HashMap<Ulid, ProfileState>,
    /// Profiles asked for and not yet answered.
    profile_asked: HashSet<Ulid>,
    /// Photos asked for and not yet answered.
    photo_asked: HashSet<Ulid>,
    /// This account's own profile key shared by a frame, by chat and epoch, so a list that has not
    /// caught up yet does not send it again.
    profile_shared: HashSet<(Ulid, u64)>,
    /// Keys pushed for a chat this device has not joined yet, opened once it is ready.
    profile_keys_waiting: HashMap<Ulid, Vec<ProfileKeyItem>>,
    /// This account's invitations, by chat, kept for the signature its join carries.
    invitations: HashMap<Ulid, InvitationItem>,
    /// This account's own join requests, waiting or declined, by chat, so one the server stops
    /// listing is shown gone.
    own_requests: HashMap<Ulid, RequestItem>,
    /// A login waiting for [`Input::Opened`], once [`Output::Open`] went out.
    opening: Option<Opening>,
    dirty: bool,
    now: i64,
    out: Vec<Output>,
}

fn attachment_kind<'a>(
    mut specs: impl ExactSizeIterator<Item = &'a FileSpec>,
) -> Result<ContentKind, &'static str> {
    const SHAPE: &str = "A message holds one file, or up to 20 images and videos";
    let count = specs.len();
    let first = specs.next().ok_or(SHAPE)?;
    if count > 1 {
        return (count <= file::BUNDLE_FILES
            && matches!(first.kind, ContentKind::Image | ContentKind::Video)
            && specs.all(|spec| matches!(spec.kind, ContentKind::Image | ContentKind::Video)))
        .then_some(ContentKind::MediaBundle)
        .ok_or(SHAPE);
    }
    match first.kind {
        ContentKind::Voice
        | ContentKind::Image
        | ContentKind::Video
        | ContentKind::Doc
        | ContentKind::File => Ok(first.kind),
        ContentKind::Music if first.mime == file::MUSIC_TYPE => Ok(first.kind),
        ContentKind::Music => Err("Music is an MP3 only, of type audio/mpeg"),
        _ => Err(SHAPE),
    }
}

fn upload_info(spec: &FileSpec) -> Result<FileInfo, file::FileError> {
    let key = file::new_key()?;
    let blurhash = spec.thumbnail.as_ref().and_then(|thumbnail| {
        file::blurhash_of(thumbnail.width, thumbnail.height, &thumbnail.rgba).ok()
    });
    let music = spec.kind == ContentKind::Music;
    let voice = spec.kind == ContentKind::Voice;
    Ok(FileInfo {
        id: Ulid::ZERO,
        kind: spec.kind,
        name: spec.name.clone(),
        mime: spec.mime.clone(),
        size: spec.size,
        key: Bytes(key.to_vec()),
        chunks: file::chunks_for(spec.size),
        width: spec.width,
        height: spec.height,
        blurhash,
        description: spec.description.clone(),
        title: spec.title.clone().filter(|_| music),
        artist: spec.artist.clone().filter(|_| music),
        duration: spec.duration.filter(|_| music || voice),
        waveform: spec
            .waveform
            .clone()
            .filter(|samples| voice && samples.len() == file::VOICE_SAMPLES),
    })
}

/// A REST reply's wrapper.
#[derive(Deserialize)]
struct Wrapped<T> {
    data: T,
}

fn transfer_code(status: u16, body: &str) -> String {
    if status == 0 {
        return "offline".to_string();
    }
    match serde_json::from_str::<RefusedReply>(body) {
        Ok(refused) => refused.code,
        Err(_) => format!("http_{status}"),
    }
}

fn rest_reply_is<T: DeserializeOwned>(body: &str) -> bool {
    serde_json::from_str::<Wrapped<T>>(body).is_ok()
}

fn reference() -> Ulid {
    match Ulid::new() {
        Ok(id) => id,
        Err(_) => Ulid::from_bytes([0; 16]),
    }
}

/// When to try again after `attempt` earlier tries, with a little randomness so clients spread out.
fn backoff(now: i64, attempt: usize) -> i64 {
    let wait = RETRY_MS[attempt.min(RETRY_MS.len() - 1)];
    let mut random = [0u8; 1];
    let jitter = match getrandom::fill(&mut random) {
        Ok(()) => wait * i64::from(random[0]) / 1280,
        Err(_) => 0,
    };
    now + wait + jitter
}

/// Whether a bio and links are within the limits, and each link's address is a web one.
/// A group's or channel's profile trimmed and checked by an account's limits, with a name.
/// An invitation's note, trimmed, with an empty one dropped, as the server takes a join request's.
fn checked_note(note: Option<String>) -> Result<Option<String>, &'static str> {
    let Some(note) = note else {
        return Ok(None);
    };
    let note = note.trim().to_string();
    if note.chars().count() > INVITE_NOTE_CHARS {
        return Err("An invitation's note is at most 500 characters");
    }
    Ok((!note.is_empty()).then_some(note))
}

fn checked_chat_profile(mut profile: ChatProfilePlain) -> Result<ChatProfilePlain, &'static str> {
    profile.name = profile.name.trim().to_string();
    let length = profile.name.chars().count();
    if length == 0 || length > CHAT_NAME_CHARS {
        return Err("A name is 1 to 64 characters");
    }
    profile.bio = profile
        .bio
        .map(|bio| bio.trim().to_string())
        .filter(|bio| !bio.is_empty());
    profile.link_list = profile
        .link_list
        .into_iter()
        .map(|link| ProfileLink {
            name: link.name.trim().to_string(),
            url: link.url.trim().to_string(),
        })
        .collect();
    profile.rules = checked_rules(profile.rules)?;
    check_profile(&ProfileBody {
        bio: profile.bio.clone(),
        link_list: profile.link_list.clone(),
        photo: None,
    })?;
    Ok(profile)
}

/// A topic's bio, links and rules, trimmed and checked as a chat's are.
fn checked_topic_profile(
    mut profile: TopicProfilePlain,
) -> Result<TopicProfilePlain, &'static str> {
    if let Some(name) = profile.name.as_mut() {
        *name = name.trim().to_string();
        if !(1..=TOPIC_NAME_CHARS).contains(&name.chars().count()) {
            return Err("A topic's name is 1 to 32 characters");
        }
    }
    profile.bio = profile
        .bio
        .map(|bio| bio.trim().to_string())
        .filter(|bio| !bio.is_empty());
    profile.link_list = profile
        .link_list
        .into_iter()
        .map(|link| ProfileLink {
            name: link.name.trim().to_string(),
            url: link.url.trim().to_string(),
        })
        .collect();
    profile.rules = checked_rules(profile.rules)?;
    check_profile(&ProfileBody {
        bio: profile.bio.clone(),
        link_list: profile.link_list.clone(),
        photo: None,
    })?;
    Ok(profile)
}

/// Rules trimmed, none when empty, and at most 2,000 characters.
fn checked_rules(rules: Option<String>) -> Result<Option<String>, &'static str> {
    let rules = rules
        .map(|rules| rules.trim().to_string())
        .filter(|rules| !rules.is_empty());
    if rules
        .as_ref()
        .is_some_and(|rules| rules.chars().count() > RULES_CHARS)
    {
        return Err("Rules are at most 2,000 characters");
    }
    Ok(rules)
}

fn check_profile(body: &ProfileBody) -> Result<(), &'static str> {
    if body
        .bio
        .as_ref()
        .is_some_and(|bio| bio.chars().count() > BIO_CHARS)
    {
        return Err("A bio is at most 140 characters");
    }
    if body.link_list.len() > LINKS {
        return Err("A profile has at most 3 links");
    }
    for link in &body.link_list {
        let name = link.name.chars().count();
        if name == 0 || name > LINK_NAME_CHARS {
            return Err("A link's name is 1 to 32 characters");
        }
        if link.url.chars().count() > LINK_URL_CHARS {
            return Err("A link's address is at most 512 characters");
        }
        let lower = link.url.to_ascii_lowercase();
        let rest = lower
            .strip_prefix("https://")
            .or_else(|| lower.strip_prefix("http://"));
        if rest.is_none_or(str::is_empty) {
            return Err("A link's address starts with https:// or http://");
        }
    }
    Ok(())
}

/// Whether the client sent this by itself, so it retries rather than telling the person.
fn background(asked: &Asked) -> bool {
    !matches!(
        asked,
        Asked::Register { .. }
            | Asked::Setup { .. }
            | Asked::Captcha
            | Asked::Challenge { .. }
            | Asked::Login { .. }
            | Asked::Search
            | Asked::Devices
            | Asked::Terminate { .. }
            | Asked::LogOut
            | Asked::Stickers
            | Asked::StickerImage { .. }
            | Asked::PutProfile { .. }
            | Asked::AddPhoto { .. }
            | Asked::ChatPhotoFile { .. }
            | Asked::ChatPhotoChunk { .. }
            | Asked::Names
            | Asked::CreateAgent { .. }
            | Asked::Agents
            | Asked::AgentChanged
            | Asked::AgentDevice { .. }
            | Asked::AgentEnded { .. }
    )
}

/// A commit refused for what it is, not for the state of this device. Rejoining past it would
/// accept what it brought in.
fn refused_for_safety(error: &MlsError) -> bool {
    matches!(
        error,
        MlsError::JoinRefused { .. }
            | MlsError::BadStamp { .. }
            | MlsError::MasterKeyChanged { .. }
            | MlsError::Credential
    )
}

/// A search through the archive: what it looks for, folded, how far it has read, and which
/// messages it has already judged by their newest text.
struct Scan {
    text: Secret,
    needle: Vec<char>,
    /// The archive read under way, whose answer is the only one taken.
    reading: Option<u64>,
    before: Option<ScanAt>,
    scanned: u64,
    /// Hits in the page under way.
    found: usize,
    /// Messages already judged, by a newer edit or a delete.
    edited: HashSet<(Ulid, u64)>,
    more: bool,
}

impl Scan {
    fn new(text: Secret) -> Option<Self> {
        let (needle, _) = fold(text.0.trim());
        (!needle.is_empty()).then(|| Self {
            text,
            needle,
            reading: None,
            before: None,
            scanned: 0,
            found: 0,
            edited: HashSet::new(),
            more: true,
        })
    }
}

/// Text as a search compares it, chosen by the author: lower case, Arabic ي, ى and ك as Persian ی
/// and ک, Persian and Arabic digits as ASCII ones, and no ZWNJ or short vowel marks. Each folded
/// character carries the index of the character it came from.
fn fold(text: &str) -> (Vec<char>, Vec<usize>) {
    let mut folded = Vec::with_capacity(text.len());
    let mut from = Vec::with_capacity(text.len());
    for (at, character) in text.chars().enumerate() {
        let one = match character {
            '\u{200C}' | '\u{064B}'..='\u{065F}' | '\u{0670}' => continue,
            '\u{064A}' | '\u{0649}' => '\u{06CC}',
            '\u{0643}' => '\u{06A9}',
            '\u{0660}'..='\u{0669}' => {
                char::from_digit(u32::from(character) - 0x0660, 10).unwrap_or(character)
            }
            '\u{06F0}'..='\u{06F9}' => {
                char::from_digit(u32::from(character) - 0x06F0, 10).unwrap_or(character)
            }
            other => other,
        };
        for lower in one.to_lowercase() {
            folded.push(lower);
            from.push(at);
        }
    }
    (folded, from)
}

/// A folder's name as accepting a suggestion matches it: trimmed, then folded as search folds. A
/// client asks it to see which folder accepting will choose, before it does.
pub fn fold_name(name: &str) -> String {
    fold(name.trim()).0.into_iter().collect()
}

/// The field split around the first place it holds `needle`, both folded, or nothing.
fn found_in(field: &str, needle: &[char]) -> Option<(String, String, String)> {
    let (folded, from) = fold(field);
    let start = folded
        .windows(needle.len())
        .position(|window| window == needle)?;
    let first = from[start];
    let last = from[start + needle.len() - 1] + 1;
    let characters: Vec<char> = field.chars().collect();
    Some((
        characters[..first].iter().collect(),
        characters[first..last].iter().collect(),
        characters[last..].iter().collect(),
    ))
}

/// What a message holds once opened.
#[derive(Default)]
struct Opened {
    text: Option<Secret>,
    files: Vec<FileInfo>,
    call: Option<CallBody>,
    reply: Option<u64>,
    sticker: Option<Ulid>,
    emoji: Option<String>,
    on: Option<u64>,
    question: Option<Question>,
    answer: Option<Answer>,
    graph: Option<Box<Graph>>,
    script_request: Option<Box<ScriptRequest>>,
    script_result: Option<Box<ScriptResult>>,
    script_capability: Option<Box<ScriptCapability>>,
    ownership_offer: Vec<OwnershipOfferChat>,
    ai_generated: bool,
    suggestion: Option<Suggestion>,
    ack: Option<Ack>,
    mentions: Vec<Ulid>,
    problem: Option<Problem>,
}

/// A message's text and files, `{"text": "...", "files": [...]}`, each optional, a call's start,
/// `{"video": ..., "voice": ...}`, a sticker, `{"sticker": "..."}`, a reaction, `{"emoji", "on"}`,
/// a question's tree, `{"text"?, "first", "nodes"}`, or an answer, `{"question", "answers",
/// "skipped"?}`. A tree that does not hold together is left out, and so is a reaction whose emoji the
/// `emojis` crate does not know. A suggestion's action, `{"text"?, <action>}`, and an ack,
/// `{"suggestion", "accepted", "created"?, "left"?}`, are read by `content_kind`, and left out when
/// they do not hold together.
fn content_of(plaintext: &[u8], content_kind: Option<ContentKind>) -> Opened {
    #[derive(Deserialize)]
    struct Plain {
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        files: Vec<FileInfo>,
        #[serde(default)]
        video: Option<bool>,
        #[serde(default)]
        voice: Option<bool>,
        #[serde(default)]
        record: bool,
        #[serde(default)]
        reply: Option<u64>,
        #[serde(default)]
        sticker: Option<Ulid>,
        #[serde(default)]
        emoji: Option<String>,
        #[serde(default)]
        on: Option<u64>,
        #[serde(default)]
        first: Option<String>,
        #[serde(default)]
        nodes: Option<Vec<crate::protocol::QuestionNode>>,
        #[serde(default)]
        question: Option<u64>,
        #[serde(default)]
        answers: Vec<crate::protocol::AnswerItem>,
        #[serde(default)]
        skipped: bool,
        #[serde(default)]
        mentions: Vec<Ulid>,
        #[serde(default)]
        graph: Option<serde_json::Value>,
        #[serde(default)]
        ai_generated: bool,
        #[serde(default)]
        ownership_offer: Vec<OwnershipOfferChat>,
    }
    match serde_json::from_slice::<Plain>(plaintext) {
        Ok(plain) => {
            let question = match (plain.first, plain.nodes) {
                (Some(first), Some(nodes)) => {
                    let question = Question { first, nodes };
                    match question.check() {
                        Ok(()) => Some(question),
                        Err(_) => None,
                    }
                }
                _ => None,
            };
            let answer = match plain.question {
                Some(seq) => Some(Answer {
                    question: seq,
                    answers: plain.answers,
                    skipped: plain.skipped,
                }),
                None => None,
            };
            // Written as the crate writes it, so a chip is one per emoji however it was typed.
            let (emoji, on) = match (plain.emoji.as_deref().and_then(emojis::get), plain.on) {
                (Some(emoji), Some(on)) => (Some(emoji.as_str().to_string()), Some(on)),
                _ => (None, None),
            };
            // An activity's text is 1 to 140 characters, or it is left out.
            let mut text = plain.text;
            if content_kind == Some(ContentKind::Activity)
                && let Some(activity) = &text
                && !(1..=ACTIVITY_CHARS).contains(&activity.chars().count())
            {
                text = None;
            }
            let graph = match (content_kind, plain.graph) {
                (Some(ContentKind::Graph), Some(value)) => serde_json::from_value::<Graph>(value)
                    .ok()
                    .filter(|graph| graph.check().is_ok())
                    .map(Box::new),
                _ => None,
            };
            let script_request = if content_kind == Some(ContentKind::ScriptRequest) {
                serde_json::from_slice::<Box<ScriptRequest>>(plaintext)
                    .ok()
                    .filter(|request| request.valid())
            } else {
                None
            };
            let script_result = if content_kind == Some(ContentKind::ScriptResult) {
                serde_json::from_slice::<Box<ScriptResult>>(plaintext)
                    .ok()
                    .filter(|result| result.request > 0 && !result.status.trim().is_empty())
            } else {
                None
            };
            let script_capability = if content_kind == Some(ContentKind::ScriptCapability) {
                serde_json::from_slice::<Box<ScriptCapability>>(plaintext)
                    .ok()
                    .filter(|capability| capability.valid())
            } else {
                None
            };
            let ownership_offer = if content_kind == Some(ContentKind::OwnershipOffer)
                && (1..=2).contains(&plain.ownership_offer.len())
                && plain.ownership_offer.iter().all(|item| {
                    item.chat_type.username_base(&item.username).is_some()
                        && !item.sealed.0.is_empty()
                        && item.signature.0.len() == 64
                }) {
                plain.ownership_offer
            } else {
                Vec::new()
            };
            let problem = if content_kind == Some(ContentKind::Graph) && graph.is_none() {
                Some(Problem::BadGraph)
            } else if (content_kind == Some(ContentKind::OwnershipOffer)
                && ownership_offer.is_empty())
                || (content_kind == Some(ContentKind::ScriptRequest) && script_request.is_none())
                || (content_kind == Some(ContentKind::ScriptResult) && script_result.is_none())
                || (content_kind == Some(ContentKind::ScriptCapability)
                    && script_capability.is_none())
            {
                Some(Problem::Malformed)
            } else {
                None
            };
            Opened {
                reply: plain.reply,
                text: text.map(Secret),
                files: plain.files,
                call: match (plain.video, plain.voice) {
                    (Some(video), Some(voice)) => Some(CallBody {
                        video,
                        voice,
                        record: plain.record,
                    }),
                    _ => None,
                },
                sticker: plain.sticker,
                emoji,
                on,
                question,
                answer,
                graph,
                script_request,
                script_result,
                script_capability,
                ownership_offer,
                ai_generated: content_kind == Some(ContentKind::Text) && plain.ai_generated,
                suggestion: match content_kind {
                    Some(ContentKind::Suggestion) => Suggestion::from_plaintext(plaintext),
                    _ => None,
                },
                ack: match content_kind {
                    Some(ContentKind::Ack) => serde_json::from_slice::<Ack>(plaintext)
                        .ok()
                        .filter(|ack| ack.check().is_ok()),
                    _ => None,
                },
                mentions: plain.mentions,
                problem,
            }
        }
        Err(_) if content_kind == Some(ContentKind::Graph) => Opened {
            problem: Some(Problem::BadGraph),
            ..Opened::default()
        },
        Err(_) => Opened {
            problem: Some(Problem::Malformed),
            ..Opened::default()
        },
    }
}

fn fixed<const N: usize>(bytes: &[u8]) -> Option<[u8; N]> {
    bytes.try_into().ok()
}

fn account_key(info: &AccountInfo) -> Option<AccountKey> {
    let (Some(master), Some(public), Some(stamp)) = (
        &info.master_public,
        &info.account_public,
        &info.account_stamp,
    ) else {
        return None;
    };
    Some(AccountKey {
        account: info.id,
        account_public: fixed(&public.0)?,
        master_public: fixed(&master.0)?,
        stamp: fixed(&stamp.0)?,
    })
}

/// `end` is the call's outcome and end time, for a call's message whose `end` row this client has.
fn shown(
    message: &MessageFrame,
    account: Option<Ulid>,
    mine: bool,
    opened: Opened,
    end: Option<(CallOutcome, i64)>,
) -> Shown {
    let Opened {
        text,
        files,
        call,
        reply,
        sticker,
        emoji,
        on,
        question,
        answer,
        graph,
        script_request,
        script_result,
        script_capability,
        ownership_offer,
        ai_generated,
        suggestion,
        ack,
        mentions,
        problem,
    } = opened;
    Shown {
        chat: message.chat,
        seq: message.seq,
        account,
        mine,
        device: message.device,
        content_kind: message.content_kind,
        encrypted: message.encrypted == Some(true),
        ai_generated: ai_generated && message.encrypted == Some(true),
        sent_at: message.client_sent_at.unwrap_or(0),
        saved_at: message.server_saved_at.unwrap_or(0),
        text,
        reply,
        files,
        call,
        call_outcome: end.map(|(outcome, _)| outcome),
        call_ended_at: end.map(|(_, at)| at),
        sticker,
        emoji,
        on,
        question,
        answer,
        graph,
        script_request,
        script_result,
        script_capability,
        ownership_offer,
        suggestion: suggestion.map(Box::new),
        ack: ack.map(Box::new),
        topic: message.topic,
        thread_seq: message.thread_seq,
        mentions,
        problem,
    }
}

impl Client {
    pub fn new(auth: Auth, platform: Platform) -> Self {
        Self {
            auth,
            platform,
            storage: None,
            token: None,
            account: None,
            username: None,
            device: None,
            keys: None,
            restoring: HashSet::new(),
            next_id: 0,
            asked: HashMap::new(),
            later: Vec::new(),
            saving: HashMap::new(),
            welcome_acks: HashSet::new(),
            save_failing: false,
            save_attempt: 0,
            save_at: None,
            socket: Socket::Down,
            stopped: false,
            session_lost: false,
            agent_token: None,
            agent_activation: None,
            limited: false,
            register_restore: None,
            starting: HashSet::new(),
            retry: 0,
            retry_at: None,
            woken_at: None,
            last_heard: 0,
            ping_sent_at: None,
            ping: None,
            waiting: HashMap::new(),
            tagging: None,
            failure_scope: None,
            tag_keys: HashMap::new(),
            tagged: HashMap::new(),
            queue: Queue::default(),
            in_flight: HashMap::new(),
            building_outbox: None,
            outbox_http: HashMap::new(),
            outbox_reconciled: HashSet::new(),
            outbox_passwords: HashMap::new(),
            known_agents: HashMap::new(),
            commit_busy: false,
            verifying: 0,
            chats: HashMap::new(),
            accounts: HashMap::new(),
            asked_accounts: HashSet::new(),
            #[cfg(feature = "script")]
            script_policies: HashMap::new(),
            #[cfg(feature = "script")]
            script_default_policy: None,
            #[cfg(feature = "script")]
            script_claims: HashSet::new(),
            #[cfg(feature = "script")]
            script_runs: BTreeMap::new(),
            #[cfg(feature = "script")]
            script_completions: BTreeMap::new(),
            #[cfg(feature = "script")]
            script_cleanup_pending: false,
            inviting: Vec::new(),
            invite_notes: HashMap::new(),
            devices: HashMap::new(),
            chat_cache: Vec::new(),
            folders: None,
            folders_out: None,
            acks_waiting: Vec::new(),
            in_app: false,
            agent_busy: false,
            trouble: false,
            presence_text: None,
            kv: Vec::new(),
            kv_version: None,
            kv_out: None,
            kv_flight: None,
            kv_ready: false,
            revocations: Vec::new(),
            uploads: HashMap::new(),
            next_upload: 0,
            downloads: HashMap::new(),
            call: None,
            call_events_shown: HashSet::new(),
            opening_call: None,
            call_ends: HashMap::new(),
            since: None,
            sync_run: None,
            sync_next: Vec::new(),
            archive_sync_pending: false,
            sync_generation: 0,
            behind: Vec::new(),
            rows_saving: HashMap::new(),
            reading: HashMap::new(),
            scan: None,
            #[cfg(feature = "script")]
            script_scans: HashMap::new(),
            own_devices: Vec::new(),
            profiles: HashMap::new(),
            profile_asked: HashSet::new(),
            photo_asked: HashSet::new(),
            profile_shared: HashSet::new(),
            profile_keys_waiting: HashMap::new(),
            invitations: HashMap::new(),
            own_requests: HashMap::new(),
            opening: None,
            dirty: false,
            now: 0,
            out: Vec::new(),
        }
    }

    /// Starts an account-bound worker. The platform holds exclusive ownership for `scope` and
    /// sends [`Input::StartStorage`] when ready to open its store.
    pub fn with_storage(auth: Auth, platform: Platform, scope: StorageScope) -> Self {
        Self::with_storage_and_limits(auth, platform, scope, DownloadLimits::default())
    }

    /// Starts a storage-bound worker with the platform's per-account transfer limits.
    pub fn with_storage_and_limits(
        auth: Auth,
        platform: Platform,
        scope: StorageScope,
        limits: DownloadLimits,
    ) -> Self {
        let mut client = Self::new(auth, platform);
        client.storage = Some(Storage {
            scope,
            status: StorageStatus::Unloaded,
            order: 0,
            waiting: HashMap::new(),
            writes: VecDeque::new(),
            writing: None,
            write_paused: false,
            retry_at: None,
            attempts: 0,
            inserting: HashMap::new(),
            ready: Vec::new(),
            revoking: Vec::new(),
            problems: HashMap::new(),
            verified_deletes: HashSet::new(),
            consumed: BTreeMap::new(),
            preview_list: None,
            outbox: BTreeMap::new(),
            outbox_changes: BTreeMap::new(),
            rules_seen: Vec::new(),
            submissions: VecDeque::new(),
            reading_dependency: false,
            outbox_synced: false,
            limits,
            file_waiting: HashMap::new(),
            transfer_http: HashMap::new(),
            active_upload: None,
            downloads: HashMap::new(),
            download_changes: HashSet::new(),
            download_remove: Vec::new(),
            download_chunks: HashMap::new(),
            file_cleanup: HashSet::new(),
            cleanup_retry_at: None,
            clear_files: false,
        });
        client
    }

    /// Supplies the host's built-in functions before the account's first sync.
    #[cfg(feature = "script")]
    pub fn with_script_policy(mut self, policy: crate::script::Policy) -> Self {
        self.script_default_policy = Some(policy);
        self
    }

    /// This device, once it has one. For tests and tools that need to sign by hand.
    pub fn device(&self) -> Option<&Device> {
        self.device.as_ref()
    }

    /// Gives up this client for its device, for tests and tools that carry on by hand.
    pub fn into_device(self) -> Option<Device> {
        self.device
    }

    pub fn account(&self) -> Option<Ulid> {
        self.account
    }

    /// The one door in: what happened, and the time in Unix milliseconds. Returns what to do.
    pub fn step(&mut self, input: Input, now: i64) -> Vec<Output> {
        if let Some(storage) = &self.storage {
            match &input {
                Input::StartStorage { .. }
                | Input::RetryStorage
                | Input::EventStoreResult { .. }
                | Input::FileStoreResult { .. }
                | Input::Submit { .. } => {}
                Input::Timer if storage.status == StorageStatus::Closed => {}
                Input::Loaded { .. }
                | Input::Opened { .. }
                | Input::Saved { .. }
                | Input::SaveFailed { .. }
                | Input::RowsSaved { .. }
                | Input::RowsSaveFailed { .. }
                | Input::RowsRead { .. }
                | Input::RowsScanned { .. } => return Vec::new(),
                _ if storage.status != StorageStatus::Ready => return Vec::new(),
                _ => {}
            }
        }
        self.now = now;
        self.failure_scope = match &input {
            Input::Command { command } | Input::Tagged { command, .. } => match command {
                Command::SignUp { .. }
                | Command::LogIn { .. }
                | Command::LogInAgent { .. }
                | Command::Setup { .. }
                | Command::Captcha => Some(FailureScope::Account),
                Command::Restore { .. }
                | Command::SetWords { .. }
                | Command::GenerateWords { .. } => Some(FailureScope::Recovery),
                Command::PresenceOf { .. } => Some(FailureScope::Presence),
                _ => None,
            },
            Input::Opened { .. } => Some(FailureScope::Account),
            _ => None,
        };
        self.tagging = match &input {
            Input::Tagged { tag, .. } => {
                self.tagged.entry(*tag).or_default();
                Some(*tag)
            }
            Input::Reply { id, .. } | Input::Fetched { id, .. } => self.untag(TagKey::Request(*id)),
            Input::Opened { .. } => self.untag(TagKey::Opening),
            Input::Saved { id } | Input::SaveFailed { id } => self.untag(TagKey::Save(*id)),
            Input::RowsSaved { id } | Input::RowsSaveFailed { id } => self.untag(TagKey::Rows(*id)),
            _ => None,
        };
        match input {
            Input::Command { command } | Input::Tagged { command, .. } => self.command(command),
            #[cfg(feature = "script")]
            Input::SetScriptPolicy { agent, policy } => {
                if let Some(account) = self.account {
                    let key = (account, agent);
                    if let Some(policy) = policy {
                        if policy.mode == crate::script::Mode::Auto
                            && self
                                .accounts
                                .get(&agent)
                                .is_none_or(|info| info.owner != Some(account))
                        {
                            self.error("no_permission", "Only the agent's owner can choose Auto");
                        } else {
                            self.script_policies.insert(key, *policy);
                            self.dirty = true;
                        }
                    } else if self.script_policies.remove(&key).is_some() {
                        self.dirty = true;
                    }
                }
            }
            #[cfg(feature = "script")]
            Input::SaveScriptRun { journal } => 'save: {
                let Ok(journal) = serde_json::from_str::<crate::script::Journal>(&journal.0) else {
                    self.error("bad_script_journal", "The script checkpoint is invalid");
                    break 'save;
                };
                let key = journal.key();
                let revision = journal.revision();
                let id = (key.chat, key.request);
                if self
                    .device
                    .as_ref()
                    .is_none_or(|device| device.record().device != key.device)
                    || key.request == 0
                {
                    self.error(
                        "bad_script_journal",
                        "The script checkpoint belongs to a different device",
                    );
                    break 'save;
                }
                let saved = match self.script_runs.get(&id) {
                    Some((current, saved)) if journal == *current => {
                        if *saved == revision {
                            self.event(Event::ScriptRunSaved {
                                chat: key.chat,
                                request: key.request,
                                revision,
                            });
                        }
                        break 'save;
                    }
                    Some((current, saved))
                        if current.revision() == *saved
                            && current.revision().checked_add(1) == Some(revision) =>
                    {
                        *saved
                    }
                    None if revision == 1
                        && self.script_claims.contains(&id)
                        && !self.script_completions.contains_key(&id) =>
                    {
                        0
                    }
                    _ => {
                        self.error(
                            "bad_script_journal",
                            "The script checkpoint has no matching claim or previous revision",
                        );
                        break 'save;
                    }
                };
                self.script_runs.insert(id, (journal, saved));
                self.dirty = true;
            }
            #[cfg(feature = "script")]
            Input::ReadScriptRuns => self.event(Event::ScriptRuns {
                default_policy: self.script_default_policy.clone().map(Box::new),
                completion_list: self.script_completions.values().cloned().collect(),
                policy_list: self
                    .script_policies
                    .iter()
                    .filter(|&((account, _), _)| self.account == Some(*account))
                    .map(|((_, agent), policy)| (*agent, policy.clone()))
                    .collect(),
                journal_list: self
                    .script_runs
                    .values()
                    .filter_map(|(journal, saved)| {
                        (journal.revision() == *saved)
                            .then(|| serde_json::to_string(journal).ok().map(Secret))
                            .flatten()
                    })
                    .collect(),
            }),
            #[cfg(feature = "script")]
            Input::ScriptSearch { id, text } => {
                if self.storage.is_some() && self.device.is_some() {
                    if let Some(scan) = Scan::new(text) {
                        if let std::collections::hash_map::Entry::Vacant(entry) =
                            self.script_scans.entry(id)
                        {
                            entry.insert((scan, Vec::new()));
                            self.script_scan_page(id);
                        }
                    } else {
                        self.script_search_error(id, "bad_search");
                    }
                } else {
                    self.script_search_error(id, "unavailable");
                }
            }
            Input::Submit {
                id,
                command,
                depends_on,
                new_ids,
            } => self.submit_outbox(id, command, depends_on, new_ids),
            Input::OutboxPassword { id, password } => {
                if let Some(local) = self.outbox_local(id)
                    && self
                        .outbox(local)
                        .is_some_and(|entry| entry.payload.status == OutboxStatus::NeedsPassword)
                {
                    self.outbox_passwords.insert(id, password);
                    self.set_outbox_status(local, OutboxStatus::Queued);
                }
            }
            Input::StartStorage { resume, token } => {
                if let Some(storage) = self.storage.as_mut()
                    && storage.status == StorageStatus::Unloaded
                {
                    storage.status = StorageStatus::Loading;
                    let id = self.next_id;
                    self.next_id += 1;
                    self.read_store(
                        id,
                        EventStoreRequest::Load,
                        EventStoreWait::Load { resume, token },
                    );
                }
            }
            Input::RetryStorage => {
                if let Some(storage) = self.storage.as_mut() {
                    storage.write_paused = false;
                    storage.retry_at = None;
                }
                self.read_previews();
            }
            Input::EventStoreResult { id, result } => self.event_store_result(id, *result),
            Input::Loaded {
                first,
                second,
                resume,
                token,
            } => self.loaded(first, second, resume, token, None),
            Input::Opened { first, second } => self.opened(first, second),
            Input::DownloadAttachment { attachment } => self.request_download(attachment),
            Input::RetryFile { job } => self.retry_file(job),
            Input::DiscardUpload { id } => self.discard_upload(id),
            Input::FileStoreResult { id, result } => self.file_store_result(id, result),
            Input::Saved { id } => self.saved(id),
            Input::SaveFailed { id } => self.save_failed(id),
            Input::Connected => self.connected(),
            Input::Closed { code, reason } => self.closed(code, &reason),
            Input::ConnectFailed { status } if self.socket == Socket::Connecting => {
                if status == Some(401) {
                    self.session_gone();
                } else {
                    self.closed(1006, "");
                }
            }
            Input::ConnectFailed { .. } => {}
            Input::Frame { text } => {
                self.last_heard = now;
                self.ping_sent_at = None;
                match serde_json::from_str::<ServerFrame>(&text) {
                    Ok(frame) => self.receive_frame(frame),
                    Err(_) => self.error(
                        "bad_frame",
                        "The server sent a frame this client cannot read",
                    ),
                }
            }
            Input::Reply { id, status, body } => {
                if let Some(transfer) = self.take_transfer_http(id) {
                    self.transfer_replied(transfer, status, &body);
                } else if let Some((local, attempt)) = self.outbox_http.remove(&id) {
                    self.asked.remove(&id);
                    if let Some(entry) = self.outbox(local) {
                        self.save_inbox(
                            InboxPayload::Rest {
                                job: entry.record.id,
                                attempt,
                                status,
                                body: Secret(body),
                            },
                            InboxPriority::Result,
                            entry.record.chat,
                            None,
                        );
                    }
                } else {
                    self.replied(id, status, &body);
                }
            }
            Input::Timer
                if self
                    .storage
                    .as_ref()
                    .is_some_and(|store| store.status == StorageStatus::Closed) =>
            {
                self.woken_at = None
            }
            Input::Timer => self.timer(),
            Input::ChunkRead { handle, n, bytes } => self.chunk_read(handle, n, bytes),
            Input::ChunkWritten { handle, n, saved } => {
                if !saved {
                    self.download_failed(handle, "write_failed");
                } else if self
                    .downloads
                    .get(&handle)
                    .is_some_and(|file| file.next == n)
                {
                    self.chunk_written(handle, n);
                }
            }
            Input::TransferSaved { id, upload, saved } => {
                if upload {
                    match self.uploads.get(&id) {
                        Some(_) if !saved => self.upload_stopped(id, "save_failed"),
                        Some(going) if going.current == going.files.len() => self.send_uploaded(id),
                        Some(_) => self.read_next(id),
                        None => {}
                    }
                } else if saved {
                    self.fetch(id, 0);
                } else {
                    self.download_failed(id, "save_failed");
                }
            }
            Input::Fetched { id, status, bytes } => {
                if let Some(transfer) = self.take_transfer_http(id) {
                    self.transfer_fetched(transfer, status, &bytes);
                } else {
                    self.fetched(id, status, &bytes);
                }
            }
            Input::CallEvent { event } => self.call_row(event, true),
            Input::RowsSaved { id } => self.rows_saved(id),
            Input::RowsSaveFailed { id } => self.rows_save_failed(id),
            Input::RowsRead {
                id,
                message_list,
                call_list,
                chat_event_list,
            } => self.rows_read(
                id,
                ArchiveRows {
                    message_list,
                    call_list,
                    chat_event_list,
                    ..ArchiveRows::default()
                },
            ),
            Input::RowsScanned {
                id,
                message_list,
                total,
            } => self.rows_scanned(id, message_list, total),
        }
        self.drain_inbox();
        self.finish_revocations();
        self.prepare_outbox();
        self.recover_outbox();
        loop {
            if self
                .storage
                .as_ref()
                .is_some_and(|store| store.status != StorageStatus::Ready)
            {
                break;
            }
            self.run_plans();
            if !self.flush_outbox() && !self.flush() {
                break;
            }
        }
        self.pump_file_queues();
        for state in self.chats.values_mut() {
            let mut processed = state.known.unwrap_or(0);
            for message in state
                .waiting
                .iter()
                .chain(&state.unknown)
                .chain(state.commit_waiting.iter().map(|(row, _)| row))
            {
                if message.seq > state.received.wanted {
                    processed = processed.min(message.seq - 1);
                }
            }
            if processed > state.received.wanted {
                state.received.wanted = processed;
                state.received.at = now;
                self.dirty = true;
            }
        }
        let save_due = match self.save_at {
            Some(at) => now >= at,
            None => true,
        };
        let can_save = self
            .storage
            .as_ref()
            .is_none_or(|store| store.status == StorageStatus::Ready && self.saving.is_empty());
        if self.dirty && !self.commit_busy && save_due && can_save {
            self.save_state();
        }
        self.pump_event_writes();
        self.rekey_call();
        self.schedule();
        self.tag_outputs();
        std::mem::take(&mut self.out)
    }

    /// Takes what a tagged command waited for off its list, and gives its tag.
    fn untag(&mut self, key: TagKey) -> Option<u64> {
        let tag = self.tag_keys.remove(&key)?;
        if let Some(state) = self.tagged.get_mut(&tag) {
            state.open = state.open.saturating_sub(1);
        }
        Some(tag)
    }

    /// Puts what this step asked on its tagged command's list.
    fn tag_open(&mut self, key: TagKey) {
        if let Some(tag) = self.tagging
            && let Some(state) = self.tagged.get_mut(&tag)
        {
            state.open += 1;
            self.tag_keys.insert(key, tag);
        }
    }

    /// Reads this step's outputs for what tagged commands asked and how they were answered, then
    /// tells each command whose list is empty.
    fn tag_outputs(&mut self) {
        let mut found = Vec::new();
        for output in &self.out {
            match output {
                Output::Request { id, .. }
                | Output::PutChunk { id, .. }
                | Output::GetChunk { id, .. } => found.push(Tagging::Open(TagKey::Request(*id))),
                Output::Open { .. } => found.push(Tagging::Open(TagKey::Opening)),
                Output::Save { id, .. } => found.push(Tagging::Open(TagKey::Save(*id))),
                Output::SaveRows { id, .. } => found.push(Tagging::Open(TagKey::Rows(*id))),
                Output::Event { event } => match event.as_ref() {
                    Event::Pending { local, .. } => {
                        found.push(Tagging::Open(TagKey::Local(*local)));
                    }
                    Event::Sent { local, seq, .. } => found.push(Tagging::Sent(*local, *seq)),
                    Event::Failed {
                        local,
                        code,
                        seconds,
                        ..
                    } => found.push(Tagging::Failed(*local, code.clone(), *seconds)),
                    Event::Error { code, message, .. } => {
                        found.push(Tagging::Error(code.clone(), message.clone()));
                    }
                    Event::TransferFailed { code, .. } => {
                        found.push(Tagging::Error(code.clone(), String::new()));
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        for item in found {
            match item {
                Tagging::Open(key) => self.tag_open(key),
                Tagging::Sent(local, seq) => {
                    if let Some(tag) = self.untag(TagKey::Local(local))
                        && let Some(state) = self.tagged.get_mut(&tag)
                    {
                        state.seq = Some(seq);
                    }
                }
                Tagging::Failed(local, code, seconds) => {
                    if let Some(tag) = self.untag(TagKey::Local(local))
                        && let Some(state) = self.tagged.get_mut(&tag)
                        && state.code.is_none()
                    {
                        state.code = Some(code);
                        state.seconds = seconds;
                    }
                }
                Tagging::Error(code, message) => {
                    if let Some(tag) = self.tagging
                        && let Some(state) = self.tagged.get_mut(&tag)
                        && state.code.is_none()
                    {
                        state.code = Some(code);
                        state.message = Some(message).filter(|message| !message.is_empty());
                    }
                }
            }
        }
        self.tagging = None;
        let mut answered: Vec<u64> = Vec::new();
        for (tag, state) in &self.tagged {
            if state.open == 0 {
                answered.push(*tag);
            }
        }
        answered.sort_unstable();
        for tag in answered {
            if let Some(state) = self.tagged.remove(&tag) {
                self.event(Event::Answered {
                    tag,
                    seq: state.seq,
                    code: state.code,
                    message: state.message,
                    seconds: state.seconds,
                });
            }
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Plumbing
    // ---------------------------------------------------------------------------------------------

    fn event(&mut self, event: Event) {
        self.out.push(Output::Event {
            event: Box::new(event),
        });
    }

    fn error(&mut self, code: &str, message: &str) {
        if let Some(local) = self.building_outbox
            && self.outbox(local).is_some_and(|entry| {
                entry.payload.management.is_empty()
                    && entry.payload.signed.is_none()
                    && matches!(
                        entry.payload.status,
                        OutboxStatus::Queued
                            | OutboxStatus::Retrying { .. }
                            | OutboxStatus::Attempting
                    )
            })
        {
            self.set_outbox_status(
                local,
                OutboxStatus::Failed {
                    code: code.to_string(),
                },
            );
        }
        self.event(Event::Error {
            code: code.to_string(),
            message: message.to_string(),
            scope: self.failure_scope,
            tag: self.tagging,
        });
    }

    fn bearer(&self) -> Option<Secret> {
        match self.auth {
            Auth::Cookie => None,
            Auth::Token => self.token.clone(),
        }
    }

    fn request<B: Serialize>(
        &mut self,
        method: &str,
        path: String,
        body: Option<&B>,
        asked: Asked,
    ) {
        let mut text = None;
        if let Some(body) = body {
            match serde_json::to_string(body) {
                Ok(body) => text = Some(Secret(body)),
                Err(_) => return self.error("internal", "Could not write a request"),
            }
        }
        self.issue(Request {
            method: method.to_string(),
            path,
            body: text,
            bytes: None,
            raw: false,
            asked,
            attempt: 0,
        });
    }

    fn issue(&mut self, request: Request) {
        if let Some(local) = self.building_outbox
            && durable_rest(&request.asked)
        {
            let password = matches!(request.asked, Asked::Names)
                && self.outbox(local).is_some_and(|entry| matches!(&entry.payload.intent,
                    OutboxIntent::User { command, .. } if matches!(command.as_ref(), Command::SetNames { username: Some(_), .. })));
            let Ok(request) = serde_json::to_string(&request) else {
                return self.error("internal", "Could not prepare the durable request");
            };
            return self.prepare_management(
                local,
                ManagementAttempt::Rest {
                    id: reference(),
                    request: Secret(request),
                    password,
                },
            );
        }
        self.issue_request(request);
    }

    fn issue_request(&mut self, request: Request) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let bearer = self.bearer();
        let path = request.path.clone();
        self.out.push(match (&request.bytes, request.raw) {
            (Some(bytes), _) => Output::PutChunk {
                id,
                method: request.method.clone(),
                path,
                bearer,
                bytes: bytes.clone(),
            },
            (None, true) => Output::GetChunk { id, path, bearer },
            (None, false) => Output::Request {
                id,
                method: request.method.clone(),
                path,
                body: request.body.clone(),
                bearer,
            },
        });
        self.asked.insert(id, request);
        id
    }

    fn get(&mut self, path: String, asked: Asked) {
        self.request::<EmptyReply>("GET", path, None, asked);
    }

    fn send(&mut self, frame: &ClientFrame) -> bool {
        if self.socket != Socket::Up {
            return false;
        }
        match serde_json::to_string(frame) {
            Ok(text) => {
                self.out.push(Output::Send { text: Secret(text) });
                true
            }
            Err(_) => {
                self.error("internal", "Could not write a frame");
                false
            }
        }
    }

    /// Sends a frame that is answered, and remembers what for. False if the socket is down.
    fn ask(&mut self, frame: ClientFrame, reference: Ulid, waiting: Waiting) -> bool {
        if let Some(local) = self.building_outbox
            && durable_frame(&frame)
        {
            let base = self.frame_evidence(&frame);
            self.prepare_management(
                local,
                ManagementAttempt::Frame {
                    id: reference,
                    frame: Box::new(frame),
                    waiting,
                    base,
                },
            );
            return true;
        }
        let sent = self.send(&frame);
        if sent {
            self.waiting.insert(reference, waiting);
            self.tag_open(TagKey::Frame(reference));
        }
        sent
    }

    fn chat(&mut self, chat: Ulid) -> &mut ChatState {
        self.chats.entry(chat).or_default()
    }

    fn update_cached_chat(&mut self, chat: Ulid, update: impl FnOnce(&mut ChatItem)) {
        if self.storage.is_some()
            && let Some(item) = self.chat_cache.iter_mut().find(|item| item.chat == chat)
        {
            update(item);
            self.dirty = true;
        }
    }

    fn read_store(&mut self, id: u64, request: EventStoreRequest, waiting: EventStoreWait) {
        let Some(storage) = self.storage.as_mut() else {
            return;
        };
        storage.waiting.insert(id, waiting);
        self.out.push(Output::EventStore {
            id,
            request: Box::new(request),
        });
    }

    fn write_store(&mut self, what: EventWriteFor, request: EventStoreRequest) {
        if let Some(storage) = self.storage.as_mut() {
            storage.writes.push_back(EventWrite {
                what,
                request: Box::new(request),
            });
        }
    }

    fn pump_event_writes(&mut self) {
        let Some(storage) = self.storage.as_mut() else {
            return;
        };
        if !matches!(storage.status, StorageStatus::Ready | StorageStatus::Closed)
            || storage.writing.is_some()
            || storage.write_paused
            || storage.retry_at.is_some_and(|at| self.now < at)
        {
            return;
        }
        let Some(write) = storage.writes.pop_front() else {
            return;
        };
        let id = self.next_id;
        self.next_id += 1;
        storage.retry_at = None;
        self.out.push(Output::EventStore {
            id,
            request: write.request.clone(),
        });
        storage.writing = Some((id, write));
    }

    fn storage_failed(&mut self, error: StorageError) {
        if error == StorageError::Corrupt
            && let Some(storage) = self.storage.as_mut()
        {
            storage.status = StorageStatus::Paused;
            storage.retry_at = None;
            storage.waiting.clear();
            self.retry_at = None;
            if self.socket != Socket::Down {
                self.socket = Socket::Down;
                self.out.push(Output::Disconnect);
            }
        }
        self.event(Event::StorageFailed { error });
    }

    fn submit_outbox(
        &mut self,
        id: Ulid,
        mut command: Box<Command>,
        mut depends_on: Vec<Ulid>,
        new_ids: Vec<Ulid>,
    ) {
        let (chat, pointer) = if let Some((chat, pointer)) = message_intent(&command) {
            (Some(chat), pointer)
        } else if let Some(chat) = management_scope(&command) {
            (chat, None)
        } else if matches!(
            *command,
            Command::Terminate { .. }
                | Command::RevokeAgentToken { .. }
                | Command::DisableAgent { .. }
        ) {
            (None, None)
        } else {
            return self.outbox_submission_failed(id, "not_durable");
        };
        if let Some(Pointer::Queued(target)) = pointer {
            depends_on.push(target);
        }
        if matches!(pointer, Some(Pointer::Local(_)))
            || id == Ulid::ZERO
            || depends_on.contains(&id)
        {
            return self.outbox_submission_failed(id, "bad_dependency");
        }
        depends_on.sort_unstable();
        depends_on.dedup();
        let Some(storage) = self.storage.as_ref() else {
            return self.outbox_submission_failed(id, "storage_unavailable");
        };
        if self.device.is_none() || storage.status != StorageStatus::Ready {
            return self.outbox_submission_failed(id, "storage_unavailable");
        }
        if let Command::SendAttachments { files, .. } = command.as_ref()
            && (attachment_kind(files.iter().map(|entry| &entry.spec)).is_err()
                || files.iter().any(|entry| {
                    entry.source.0.is_empty()
                        || file::checked_sealed_size(entry.spec.size).is_none()
                }))
        {
            return self.outbox_submission_failed(id, "bad_files");
        }
        let intent = match command.as_mut() {
            Command::Terminate { device, words } => {
                let Some(own) = self.device.as_ref().map(Device::record) else {
                    return self.outbox_submission_failed(id, "no_device");
                };
                if *device == own.device {
                    return self.outbox_submission_failed(id, "not_durable");
                }
                let Ok(keys) = seed::derive(&words.0) else {
                    return self.outbox_submission_failed(id, "bad_words");
                };
                OutboxIntent::Terminate {
                    device: *device,
                    signature: Bytes(sign_revocation(&keys, &own.account, device).to_vec()),
                }
            }
            Command::RevokeAgentToken { agent, words } | Command::DisableAgent { agent, words } => {
                let Some(target) = self.known_agents.get(agent).cloned() else {
                    return self.outbox_submission_failed(id, "refresh_agent");
                };
                let statement = if let Some(device) = target.device {
                    let Ok(keys) = seed::derive(&words.0) else {
                        return self.outbox_submission_failed(id, "bad_words");
                    };
                    Some(AgentStatement {
                        device,
                        signature: Bytes(sign_revocation(&keys, agent, &device).to_vec()),
                    })
                } else {
                    None
                };
                let end = if matches!(*command, Command::DisableAgent { .. }) {
                    AgentEnd::Disable
                } else {
                    AgentEnd::Revoke
                };
                OutboxIntent::AgentEnd {
                    target,
                    end,
                    statement,
                }
            }
            _ => {
                if let Command::SetNames { password, .. } = command.as_mut() {
                    *password = None;
                }
                OutboxIntent::User {
                    command,
                    depends_on: depends_on.clone(),
                    new_ids,
                }
            }
        };
        if let Some(storage) = self.storage.as_mut() {
            storage.submissions.push_back(OutboxSubmission {
                id,
                intent,
                chat,
                pointer,
                depends_on,
                receipts: HashMap::new(),
            });
        }
    }

    fn outbox_submission_failed(&mut self, id: Ulid, code: &str) {
        self.event(Event::Outbox {
            id,
            chat: None,
            status: OutboxStatus::Failed {
                code: code.to_string(),
            },
            command: None,
            allocated: BTreeMap::new(),
        });
    }

    fn prepare_outbox(&mut self) {
        while let Some(storage) = self
            .storage
            .as_mut()
            .filter(|store| store.status == StorageStatus::Ready && !store.reading_dependency)
            && let Some(submission) = storage.submissions.front()
        {
            if storage
                .outbox
                .values()
                .any(|entry| entry.inserting && submission.depends_on.contains(&entry.record.id))
            {
                return;
            }
            if let Some(&dependency) = submission.depends_on.iter().find(|dependency| {
                !submission.receipts.contains_key(dependency)
                    && !storage
                        .outbox
                        .values()
                        .any(|entry| entry.record.id == **dependency)
            }) {
                storage.reading_dependency = true;
                let id = self.next_id;
                self.next_id += 1;
                self.read_store(
                    id,
                    EventStoreRequest::ReadOutbox { id: dependency },
                    EventStoreWait::OutboxDependency { id: dependency },
                );
                return;
            }
            let Some(submission) = storage.submissions.pop_front() else {
                return;
            };
            let chat = submission.chat;
            let target = submission.pointer;
            if let Some(entry) = storage
                .outbox
                .values()
                .find(|entry| entry.record.id == submission.id)
            {
                if !same_intent(&entry.payload.intent, &submission.intent) {
                    self.event(Event::Outbox {
                        id: submission.id,
                        chat,
                        status: OutboxStatus::Unsaved {
                            error: StorageError::ConflictingId,
                        },
                        command: None,
                        allocated: BTreeMap::new(),
                    });
                } else if !entry.inserting && !self.dirty && self.saving.is_empty() {
                    let event = entry.event();
                    self.event(event);
                }
                continue;
            }
            let mut resolved = ResolvedDependencies {
                pointer_seq: target.and_then(|target| match target {
                    Pointer::Seq(seq) => Some(seq),
                    _ => None,
                }),
                ..ResolvedDependencies::default()
            };
            let mut bad_dependency = false;
            for &dependency in &submission.depends_on {
                let entry = storage
                    .outbox
                    .values()
                    .find(|entry| entry.record.id == dependency)
                    .or_else(|| {
                        submission
                            .receipts
                            .get(&dependency)
                            .and_then(Option::as_ref)
                    });
                let Some(entry) = entry else {
                    bad_dependency = true;
                    break;
                };
                let pointer = target == Some(Pointer::Queued(dependency));
                if pointer && entry.record.chat != chat {
                    bad_dependency = true;
                    break;
                }
                match entry.payload.status {
                    OutboxStatus::Succeeded { seq } if !pointer || seq.is_some() => {
                        if pointer {
                            resolved.pointer_seq = seq;
                        }
                        if entry.record.chat == chat {
                            resolved.allocated.extend(&entry.payload.allocated);
                        }
                    }
                    OutboxStatus::Succeeded { .. }
                    | OutboxStatus::Failed { .. }
                    | OutboxStatus::Discarded => {
                        bad_dependency = true;
                        break;
                    }
                    _ => resolved.pending.push(dependency),
                }
            }
            if bad_dependency {
                self.outbox_submission_failed(submission.id, "bad_dependency");
                continue;
            }
            let priority = match &submission.intent {
                OutboxIntent::User { command, .. }
                    if matches!(
                        command.as_ref(),
                        Command::AddMembers { .. }
                            | Command::RemoveMembers { .. }
                            | Command::LetIn { .. }
                            | Command::AnswerInvite { accept: true, .. }
                    ) =>
                {
                    OutboxPriority::Keys
                }
                _ => OutboxPriority::Action,
            };
            self.insert_outbox(submission.id, chat, priority, submission.intent, resolved);
        }
    }

    fn insert_outbox(
        &mut self,
        id: Ulid,
        chat: Option<Ulid>,
        priority: OutboxPriority,
        intent: OutboxIntent,
        resolved: ResolvedDependencies,
    ) {
        let (Some(device), Some(storage)) = (&self.device, &mut self.storage) else {
            return;
        };
        let Some(order) = storage.order.checked_add(1) else {
            return self.storage_failed(StorageError::Corrupt);
        };
        let mut uploads = Vec::new();
        if let OutboxIntent::User { command, .. } = &intent
            && let Command::SendAttachments { files, .. } = command.as_ref()
        {
            for source in files {
                let Ok(info) = upload_info(&source.spec) else {
                    return self.outbox_submission_failed(id, "seal_failed");
                };
                let Ok(job) = Ulid::new() else {
                    return self.outbox_submission_failed(id, "internal");
                };
                uploads.push(UploadFile {
                    job,
                    allocation: job,
                    info,
                    staged: false,
                    digests: Vec::new(),
                    received: 0,
                });
            }
        }
        let mut entry = OutboxEntry {
            record: OutboxRecord {
                id,
                order,
                chat,
                priority,
                completed: false,
                sealed: Bytes(Vec::new()),
            },
            payload: OutboxPayload {
                order,
                chat,
                priority,
                intent,
                pending: resolved.pending,
                pointer_seq: resolved.pointer_seq,
                status: OutboxStatus::Queued,
                signed: None,
                management: VecDeque::new(),
                allocated: resolved.allocated,
                key_plan: None,
                after_folders: None,
                chat_suggestion: None,
                retry: 0,
                reconcile_at: None,
                uploads,
                uploads_ready: false,
            },
            inserting: true,
        };
        if let Err(error) = entry.seal(device, &storage.scope.hostname) {
            self.event(Event::Outbox {
                id,
                chat,
                status: OutboxStatus::Unsaved { error },
                command: None,
                allocated: BTreeMap::new(),
            });
            return self.storage_failed(error);
        }
        storage.order = order;
        let record = entry.record.clone();
        let local = self.queue.reserve_id();
        storage.outbox.insert(local, entry);
        self.write_store(
            EventWriteFor::Outbox(local),
            EventStoreRequest::Commit {
                transaction: Box::new(EventTransaction {
                    outbox_insert: Some(record),
                    ..EventTransaction::default()
                }),
            },
        );
    }

    fn event_store_result(&mut self, id: u64, result: EventStoreResult) {
        let Some(storage) = self.storage.as_mut() else {
            return;
        };
        if let Some(waiting) = storage.waiting.remove(&id) {
            match (waiting, result) {
                (
                    EventStoreWait::Load { resume, token },
                    EventStoreResult::Loaded {
                        first,
                        second,
                        last_order,
                        inbox,
                        outbox,
                        downloads,
                    },
                ) => {
                    self.loaded(
                        first.map(|bytes| bytes.0),
                        second.map(|bytes| bytes.0),
                        resume,
                        token,
                        Some(LoadedStore {
                            last_order,
                            inbox,
                            outbox,
                            downloads,
                        }),
                    );
                }
                (EventStoreWait::Attachment(attachment), EventStoreResult::Archive { rows }) => {
                    self.download_from_archive(attachment, rows);
                }
                (EventStoreWait::Read, EventStoreResult::Archive { rows }) => {
                    self.rows_read(id, rows)
                }
                (EventStoreWait::Previews, EventStoreResult::Previews { rows }) => {
                    self.show_previews(rows);
                }
                (EventStoreWait::OutboxDependency { id }, EventStoreResult::Outbox { record }) => {
                    storage.reading_dependency = false;
                    let record = match (self.device.as_ref(), record) {
                        (Some(device), Some(record)) if record.id == id => {
                            let Some(entry) =
                                OutboxEntry::open(device, &storage.scope.hostname, record)
                            else {
                                return self.storage_failed(StorageError::Corrupt);
                            };
                            Some(entry)
                        }
                        (_, None) => None,
                        _ => return self.storage_failed(StorageError::Corrupt),
                    };
                    if let Some(submission) = storage.submissions.front_mut() {
                        submission.receipts.insert(id, record);
                    }
                }
                (
                    EventStoreWait::Scan,
                    EventStoreResult::Scanned {
                        message_list,
                        total,
                    },
                ) => self.rows_scanned(id, message_list, total),
                #[cfg(feature = "script")]
                (
                    EventStoreWait::ScriptScan { action },
                    EventStoreResult::Scanned { message_list, .. },
                ) => {
                    self.script_scanned(action, id, message_list);
                }

                (waiting, EventStoreResult::Failed { error }) => {
                    match waiting {
                        EventStoreWait::Load { .. } => storage.status = StorageStatus::Unloaded,
                        EventStoreWait::OutboxDependency { .. } => {
                            storage.reading_dependency = false;
                            if let Some(submission) = storage.submissions.pop_front() {
                                self.event(Event::Outbox {
                                    id: submission.id,
                                    chat: None,
                                    status: OutboxStatus::Unsaved { error },
                                    command: None,
                                    allocated: BTreeMap::new(),
                                });
                            }
                        }
                        EventStoreWait::Attachment(attachment) => {
                            self.download_error(attachment, error.code());
                        }
                        EventStoreWait::Read => {
                            self.reading.remove(&id);
                        }
                        EventStoreWait::Scan
                            if self
                                .scan
                                .as_ref()
                                .is_some_and(|scan| scan.reading == Some(id)) =>
                        {
                            self.scan = None
                        }
                        EventStoreWait::Scan => {}
                        #[cfg(feature = "script")]
                        EventStoreWait::ScriptScan { action } => {
                            self.script_search_error(action, error.code());
                        }

                        EventStoreWait::Previews if storage.preview_list.is_none() => return,
                        EventStoreWait::Previews => {}
                    }
                    self.storage_failed(error);
                }
                _ => self.storage_failed(StorageError::Corrupt),
            }
            return;
        }
        if storage
            .writing
            .as_ref()
            .is_none_or(|(active, _)| *active != id)
        {
            return;
        }
        let Some((_, write)) = storage.writing.take() else {
            return;
        };
        if storage.status == StorageStatus::Paused
            || (storage.status == StorageStatus::Closed
                && !matches!(write.what, EventWriteFor::Clear))
        {
            return;
        }
        if let EventStoreResult::Failed { error } = result {
            let initial_user_write = if let EventWriteFor::Outbox(local) = write.what {
                storage
                    .outbox
                    .get(&local)
                    .is_some_and(|entry| match &entry.payload.intent {
                        OutboxIntent::Keys(_) => false,
                        OutboxIntent::User { command, .. } => {
                            !matches!(command.as_ref(), Command::ReplyScriptCapabilities { .. })
                        }
                        _ => true,
                    })
                    .then_some(local)
            } else {
                None
            };
            let unsaved = match write.what {
                EventWriteFor::Outbox(local) => {
                    storage.outbox.get(&local).map(|entry| Event::Outbox {
                        id: entry.record.id,
                        chat: entry.record.chat,
                        status: OutboxStatus::Unsaved { error },
                        command: None,
                        allocated: BTreeMap::new(),
                    })
                }
                _ => None,
            };
            match error {
                StorageError::Busy | StorageError::Io => {
                    storage.retry_at = Some(backoff(self.now, storage.attempts));
                    storage.attempts += 1;
                }
                _ => storage.write_paused = true,
            }
            if let Some(local) = initial_user_write {
                storage.outbox.remove(&local);
            } else {
                storage.writes.push_front(write);
            }
            if let Some(event) = unsaved {
                self.event(event);
            }
            self.storage_failed(error);
            return;
        }
        storage.attempts = 0;
        match (write.what, result) {
            (EventWriteFor::Inbox(row_id), EventStoreResult::Committed) => {
                if let Some(save) = storage.inserting.remove(&row_id) {
                    storage.ready.push(save);
                }
            }
            (EventWriteFor::Inbox(row_id), EventStoreResult::Duplicate { existing }) => {
                let Some(save) = storage.inserting.remove(&row_id) else {
                    return;
                };
                let same = save.record.id == existing.id
                    && save.record.order == existing.order
                    && save.record.priority == existing.priority
                    && save.record.chat == existing.chat
                    && self
                        .device
                        .as_ref()
                        .and_then(|device| {
                            device
                                .inbox_payload(
                                    &storage.scope.hostname,
                                    existing.id,
                                    &existing.sealed.0,
                                    true,
                                )
                                .ok()
                        })
                        .and_then(|plain| serde_json::from_slice::<InboxPayload>(&plain).ok())
                        .is_some_and(|payload| payload == save.payload);
                if same {
                    storage.ready.push(save);
                } else {
                    self.fail_rows(save.page);
                    self.storage_failed(StorageError::ConflictingId);
                }
            }
            (EventWriteFor::Snapshot(save_id), EventStoreResult::Committed) => self.saved(save_id),
            (EventWriteFor::Outbox(local), EventStoreResult::Committed) => {
                if let Some(entry) = storage.outbox.get_mut(&local) {
                    entry.inserting = false;
                    let event = entry.event();
                    self.event(event);
                }
            }
            (EventWriteFor::Outbox(local), EventStoreResult::DuplicateOutbox { existing }) => {
                let Some(inserted) = storage.outbox.remove(&local) else {
                    return;
                };
                let Some(entry) = self.device.as_ref().and_then(|device| {
                    OutboxEntry::open(device, &storage.scope.hostname, existing)
                }) else {
                    return self.storage_failed(StorageError::Corrupt);
                };
                if entry.record.id != inserted.record.id
                    || !same_intent(&entry.payload.intent, &inserted.payload.intent)
                {
                    return self.event(Event::Outbox {
                        id: inserted.record.id,
                        chat: inserted.record.chat,
                        status: OutboxStatus::Unsaved {
                            error: StorageError::ConflictingId,
                        },
                        command: None,
                        allocated: BTreeMap::new(),
                    });
                }
                let event = entry.event();
                if !entry.record.completed {
                    storage.outbox.insert(local, entry);
                }
                self.event(event);
            }
            (EventWriteFor::Clear, EventStoreResult::Cleared) => {}
            _ => self.storage_failed(StorageError::Corrupt),
        }
    }

    fn joined(&self, chat: Ulid) -> bool {
        match self.device.as_ref() {
            Some(device) => device.epoch(chat).is_ok(),
            None => false,
        }
    }

    fn save_state(&mut self) {
        let shelf = Shelf {
            username: self.username.clone(),
            chat_list: self.chat_cache.clone(),
            received: self
                .chats
                .iter()
                .filter(|(_, state)| state.received.wanted > 0)
                .map(|(chat, state)| (*chat, state.received.wanted))
                .collect(),
            account_list: self.accounts.values().cloned().collect(),
            device_list: self
                .devices
                .iter()
                .map(|(device, known)| ShelfDevice {
                    device: *device,
                    account: known.account,
                    public: Bytes(known.public.to_vec()),
                    master: Bytes(known.master.to_vec()),
                })
                .collect(),
            profile_list: self.profiles.values().cloned().collect(),
            folders: self.folders.clone(),
            folders_out: self.folders_out.clone(),
            kv: self.kv.clone(),
            kv_version: self.kv_version,
            kv_out: match (self.kv_flight.clone(), self.kv_out.clone()) {
                (flight, Some(out)) => Some(merge_change(flight, out)),
                (flight, None) => flight,
            },
            asked_list: self.own_requests.values().cloned().collect(),
            invitation_list: self.invitations.values().cloned().collect(),
            profile_keys_waiting: if self.storage.is_some() {
                self.profile_keys_waiting.clone()
            } else {
                HashMap::new()
            },
            archive_refresh: self
                .chats
                .iter()
                .filter(|(_, state)| state.refresh_archive)
                .map(|(chat, state)| (*chat, state.refill.clone()))
                .collect(),
            file_cleanup: self
                .storage
                .as_ref()
                .map_or_else(HashSet::new, |store| store.file_cleanup.clone()),
            #[cfg(feature = "script")]
            script_policies: self
                .script_policies
                .iter()
                .filter(|&((account, _), _)| self.account == Some(*account))
                .map(|((_, agent), policy)| (*agent, policy.clone()))
                .collect(),
            #[cfg(feature = "script")]
            script_runs: self
                .script_runs
                .values()
                .map(|(journal, _)| journal.clone())
                .collect(),
            #[cfg(feature = "script")]
            script_completions: self.script_completions.values().cloned().collect(),
            #[cfg(feature = "script")]
            script_cleanup_pending: self.script_cleanup_pending,
            reopen_rows: self
                .chats
                .iter()
                .filter(|(_, state)| !state.reopen_rows.is_empty())
                .map(|(chat, state)| (*chat, state.reopen_rows.clone()))
                .collect(),
        };
        let Some(device) = self.device.as_mut() else {
            return;
        };
        if let Ok(bytes) = serde_json::to_vec(&shelf) {
            device.set_shelf(bytes);
        }
        match device.export() {
            Ok(snapshot) => {
                let id = self.next_id;
                self.next_id += 1;
                let mut inbox_left = Vec::new();
                let mut outbox = Vec::new();
                let mut downloads = Vec::new();
                let mut removed_downloads = Vec::new();
                if let Some(storage) = &mut self.storage {
                    let mut outbox_update = Vec::new();
                    let mut confirmed_rows = HashSet::new();
                    for (&local, &launch) in &storage.outbox_changes {
                        let Some(entry) = storage.outbox.get_mut(&local) else {
                            continue;
                        };
                        if let Err(error) = entry.seal(device, &storage.scope.hostname) {
                            return self.storage_failed(error);
                        }
                        outbox.push(OutboxSaved {
                            local,
                            status: entry.payload.status.clone(),
                            launch,
                        });
                        if let OutboxStatus::Succeeded { seq: Some(seq) } = entry.payload.status
                            && let Some(chat) = entry.record.chat
                        {
                            confirmed_rows.insert((chat, seq));
                        }
                        outbox_update.push(entry.record.clone());
                    }
                    let mut inbox_complete = Vec::new();
                    let mut inbox_update = Vec::new();
                    let mut archive = ArchiveRows::default();
                    for (&order, (record, rows)) in &storage.consumed {
                        let (ready, left): (Vec<_>, Vec<_>) =
                            rows.message_list.iter().cloned().partition(|row| {
                                shelf
                                    .received
                                    .get(&row.chat)
                                    .is_some_and(|seq| row.seq <= *seq)
                                    || confirmed_rows.contains(&(row.chat, row.seq))
                            });
                        if !rows.message_list.is_empty()
                            && ready.is_empty()
                            && rows.call_list.is_empty()
                            && rows.chat_event_list.is_empty()
                        {
                            continue;
                        }
                        if left.is_empty() {
                            inbox_complete.push(record.id);
                        } else {
                            let remaining = InboxPayload::Rows {
                                rows: ArchiveRows::messages(left.clone()),
                                last: None,
                                live: false,
                            };
                            let Ok(plain) =
                                serde_json::to_vec(&remaining).map(zeroize::Zeroizing::new)
                            else {
                                return self.storage_failed(StorageError::Corrupt);
                            };
                            let Ok(sealed) = device.inbox_payload(
                                &storage.scope.hostname,
                                record.id,
                                &plain,
                                false,
                            ) else {
                                return self.storage_failed(StorageError::Io);
                            };
                            inbox_update.push(InboxRecord {
                                sealed: Bytes(sealed.to_vec()),
                                ..record.clone()
                            });
                        }
                        archive.append_archive_effects(
                            &ArchiveRows {
                                message_list: ready,
                                call_list: rows.call_list.clone(),
                                chat_event_list: rows.chat_event_list.clone(),
                                ..ArchiveRows::default()
                            },
                            |row| storage.verified_deletes.contains(&(row.chat, row.seq)),
                        );
                        inbox_left.push((order, left));
                    }
                    for row in &archive.message_list {
                        let key = (row.chat, row.seq);
                        let problem = storage.problems.remove(&key);
                        storage.verified_deletes.remove(&key);
                        if row.kind.is_none() || problem.is_some() {
                            archive.message_problem_list.push(ArchiveProblem {
                                chat: row.chat,
                                seq: row.seq,
                                problem: problem.flatten().filter(|_| row.kind.is_some()),
                            });
                        }
                    }
                    let archive = (!archive.message_list.is_empty()
                        || !archive.call_list.is_empty()
                        || !archive.chat_event_list.is_empty())
                    .then_some(archive);
                    let mut download_update = Vec::new();
                    for &job in &storage.download_changes {
                        let Some(payload) = storage.downloads.get(&job) else {
                            continue;
                        };
                        let Ok(plain) = serde_json::to_vec(payload).map(zeroize::Zeroizing::new)
                        else {
                            return self.storage_failed(StorageError::Corrupt);
                        };
                        let Ok(sealed) =
                            device.download_payload(&storage.scope.hostname, job, &plain, false)
                        else {
                            return self.storage_failed(StorageError::Io);
                        };
                        downloads.push(payload.event(job));
                        download_update.push(DownloadRecord {
                            id: job,
                            order: payload.order,
                            sealed: Bytes(sealed.to_vec()),
                        });
                    }
                    storage.download_changes.clear();
                    removed_downloads = std::mem::take(&mut storage.download_remove);
                    storage.outbox_changes.clear();
                    let rules_seen = std::mem::take(&mut storage.rules_seen);
                    self.write_store(
                        EventWriteFor::Snapshot(id),
                        EventStoreRequest::Commit {
                            transaction: Box::new(EventTransaction {
                                inbox_insert: None,
                                inbox_update,
                                archive,
                                inbox_complete,
                                outbox_update,
                                download_update,
                                download_remove: removed_downloads.clone(),
                                rules_seen,
                                snapshot: Some(SnapshotWrite {
                                    slot: snapshot.slot,
                                    bytes: Bytes(snapshot.bytes.to_vec()),
                                }),
                                ..EventTransaction::default()
                            }),
                        },
                    );
                } else {
                    self.out.push(Output::Save {
                        id,
                        slot: snapshot.slot,
                        bytes: snapshot.bytes.to_vec(),
                    });
                }
                self.saving.insert(
                    id,
                    Saving::State {
                        agent_activation: matches!(
                            self.agent_activation,
                            Some(AgentActivation::Saving)
                        ),
                        received: shelf.received,
                        welcomes: self.welcome_acks.clone(),
                        inbox_left,
                        outbox,
                        downloads,
                        removed_downloads,
                        #[cfg(feature = "script")]
                        script_revisions: self
                            .script_runs
                            .iter()
                            .filter_map(|(&(chat, request), (journal, saved))| {
                                (journal.revision() > *saved).then_some((
                                    chat,
                                    request,
                                    journal.revision(),
                                ))
                            })
                            .collect(),
                        #[cfg(feature = "script")]
                        script_cleanup_pending: std::mem::take(&mut self.script_cleanup_pending),
                    },
                );
                self.dirty = false;
            }
            Err(error) => self.error("save_failed", &error.to_string()),
        }
    }

    /// One `WakeAt` for the earliest of: retrying the connection, the next ping or giving up on
    /// one, a request to send again, a join to retry and a save to try again.
    fn schedule(&mut self) {
        let mut time_list = Vec::new();
        if let Some(at) = self.storage.as_ref().and_then(|storage| storage.retry_at) {
            time_list.push(at);
        }
        if let Some(storage) = self.storage.as_ref() {
            time_list.extend(storage.cleanup_retry_at.filter(|at| self.now < *at));
            time_list.extend(
                storage
                    .downloads
                    .values()
                    .filter_map(|file| match file.status {
                        TransferStatus::Retrying { at, .. } if self.now < at => Some(at),
                        _ => None,
                    }),
            );
            time_list.extend(storage.outbox.values().filter_map(
                |entry| match entry.payload.status {
                    OutboxStatus::Retrying { at, .. } if self.now < at => Some(at),
                    _ => None,
                },
            ));
            time_list.extend(
                storage
                    .outbox
                    .values()
                    .filter_map(|entry| entry.payload.reconcile_at.filter(|at| self.now < *at)),
            );
        }
        if let Some(at) = self.retry_at {
            time_list.push(at);
        }
        if self.socket == Socket::Up
            && let Some((_, every, timeout)) = self.ping
        {
            time_list.push(match self.ping_sent_at {
                Some(sent_at) => sent_at + timeout,
                None => self.last_heard + every,
            });
        }
        for (at, _) in &self.later {
            time_list.push(*at);
        }
        for state in self.chats.values() {
            if let Some(at) = state.join_at {
                time_list.push(at);
            }
        }
        if self.dirty
            && let Some(at) = self.save_at
        {
            time_list.push(at);
        }
        let Some(at) = time_list.into_iter().min() else {
            return;
        };
        if self.woken_at != Some(at) {
            self.woken_at = Some(at);
            self.out.push(Output::WakeAt { at });
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Commands
    // ---------------------------------------------------------------------------------------------

    fn command(&mut self, command: Command) {
        if matches!(&command, Command::CreateChat { .. })
            && self.storage.is_some()
            && self.building_outbox.is_none()
        {
            return self.submit_outbox(reference(), Box::new(command), Vec::new(), Vec::new());
        }
        let ai_generated = matches!(command, Command::SendScriptText { .. });
        match command {
            Command::SignUp {
                username,
                password,
                display_name,
                captcha,
            } => {
                let body = RegisterBody {
                    username: username.clone(),
                    password: password.0.clone(),
                    display_name,
                    captcha: captcha.clone(),
                };
                self.request(
                    "POST",
                    "/api/v1/register".to_string(),
                    Some(&body),
                    Asked::Register {
                        username,
                        password,
                        captcha,
                    },
                );
            }
            Command::LogIn {
                username,
                password,
                captcha,
            } => self.log_in(username, password, captcha),
            Command::LogInAgent { token } => self.log_in_agent(token),
            Command::CreateAgent {
                username,
                display_name,
                permission_list,
                admin,
            } => self.create_agent(username, display_name, permission_list, admin),
            Command::Agents => self.get("/api/v1/agents".to_string(), Asked::Agents),
            Command::UpdateAgent {
                agent,
                display_name,
                permission_list,
                admin,
            } => {
                let body = UpdateAgentBody {
                    display_name,
                    permission_list,
                    admin,
                };
                self.request(
                    "PUT",
                    format!("/api/v1/agents/{agent}"),
                    Some(&body),
                    Asked::AgentChanged,
                );
            }
            Command::RenewAgentToken { agent, words } => {
                self.end_agent(agent, words, AgentEnd::Renew);
            }
            Command::RevokeAgentToken { agent, words } => {
                self.end_agent(agent, words, AgentEnd::Revoke);
            }
            Command::DisableAgent { agent, words } => {
                self.end_agent(agent, words, AgentEnd::Disable);
            }
            Command::AgentProfile {
                agent,
                bio,
                link_list,
            } => {
                let Some(mut body) = self.profile_body(agent) else {
                    return;
                };
                body.bio = bio
                    .map(|bio| bio.trim().to_string())
                    .filter(|bio| !bio.is_empty());
                body.link_list = link_list
                    .into_iter()
                    .map(|link| ProfileLink {
                        name: link.name.trim().to_string(),
                        url: link.url.trim().to_string(),
                    })
                    .collect();
                if let Err(message) = check_profile(&body) {
                    return self.error("bad_profile", message);
                }
                self.put_profile(agent, body);
            }
            Command::AgentPhoto {
                agent,
                jpeg,
                thumbnail,
            } => self.set_photo(agent, &jpeg, &thumbnail),
            Command::Captcha => self.get("/api/v1/captcha".to_string(), Asked::Captcha),
            Command::Setup {
                token,
                password,
                captcha,
            } => {
                let body = SetupBody {
                    token: token.0.clone(),
                    password: password.0.clone(),
                };
                self.request(
                    "POST",
                    "/api/v1/setup".to_string(),
                    Some(&body),
                    Asked::Setup { password, captcha },
                );
            }
            Command::GenerateWords { count } => match seed::generate(count) {
                Ok(words) => self.event(Event::Words {
                    words: Secret(words.to_string()),
                }),
                Err(error) => self.error("bad_words", &error.to_string()),
            },
            Command::SetWords { words } => self.set_words(&words, false),
            Command::Restore { words } => self.set_words(&words, true),
            Command::ChatList => self.start_sync(None, self.since),
            Command::OpenChat { chat } => {
                self.open_chat(chat);
                self.devices_of(chat);
                if self.socket == Socket::Up
                    && !self.joined(chat)
                    && self
                        .chats
                        .get(&chat)
                        .is_some_and(|state| state.chat_type == Some(ChatType::Direct))
                {
                    self.rejoin(chat);
                }
            }
            Command::LoadOlder { chat } => self.load_older(chat),
            Command::StartChat { account } => {
                if self.building_outbox.is_none() && !self.starting.insert(account) {
                    return;
                }
                if !self.accounts.contains_key(&account) {
                    self.ask_account(account);
                }
                let body = CreateChatBody {
                    account: Some(account),
                    chat_type: None,
                    topics: None,
                    findable: None,
                    initial: None,
                };
                self.request(
                    "POST",
                    "/api/v1/chats".to_string(),
                    Some(&body),
                    Asked::CreateChat { account },
                );
            }
            Command::SearchMessages { text } => {
                self.scan = Scan::new(text);
                if self.scan.is_some() {
                    self.scan_rows();
                }
            }
            Command::SearchOlder => {
                if let Some(scan) = self.scan.as_mut()
                    && scan.reading.is_none()
                    && scan.more
                {
                    scan.found = 0;
                    self.scan_rows();
                }
            }
            Command::Search { text } => {
                let mut encoded = String::new();
                for byte in text.bytes() {
                    if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                        encoded.push(byte as char);
                    } else {
                        encoded.push_str(&format!("%{byte:02X}"));
                    }
                }
                self.get(format!("/api/v1/accounts?search={encoded}"), Asked::Search);
            }
            Command::SendText {
                chat,
                text,
                reply,
                topic,
                thread,
                mentions,
            }
            | Command::SendScriptText {
                chat,
                text,
                reply,
                topic,
                thread,
                mentions,
            } => {
                // Mentions and provenance stay inside the encryption.
                let mut fields = serde_json::Map::new();
                if ai_generated {
                    fields.insert("ai_generated".to_string(), serde_json::Value::Bool(true));
                }
                if !mentions.is_empty() {
                    let state = self.chat(chat);
                    if mentions
                        .iter()
                        .any(|account| !state.member_list.contains(account))
                    {
                        return self.error("not_member", "Someone mentioned is not in this chat");
                    }
                    fields.insert("mentions".to_string(), serde_json::json!(mentions));
                }
                self.push_content(
                    chat,
                    Kind::Content,
                    reply,
                    Content {
                        content_kind: Some(ContentKind::Text),
                        text: Some(text),
                        fields: (!fields.is_empty())
                            .then(|| Secret(serde_json::Value::Object(fields).to_string())),
                        topic,
                        thread_seq: thread,
                        ..Content::default()
                    },
                );
            }
            Command::SendAttachments { .. } => {
                self.error(
                    "storage_unavailable",
                    "Submit attachments to the durable outbox",
                );
            }
            Command::SendFiles {
                chat,
                files,
                text,
                topic,
                thread,
                reply,
            } => self.send_files(chat, files, text, reply, (topic, thread), false),
            Command::SendFilesRetained {
                chat,
                files,
                text,
                topic,
                thread,
                reply,
            } => {
                self.send_files(chat, files, text, reply, (topic, thread), true);
            }
            Command::ResumeUpload { handle, checkpoint } => {
                self.resume_upload(handle, &checkpoint.0)
            }
            Command::MatchFiles {
                handle,
                chat,
                files,
                rows,
            } => {
                let seq = rows.iter().find_map(|row| {
                    if row.chat != chat || row.kind != Some(Kind::Content) || files.is_empty() {
                        return None;
                    }
                    let opened = self.open_copy(row)?;
                    if opened.mine
                        && opened
                            .files
                            .iter()
                            .map(|file| file.id)
                            .eq(files.iter().copied())
                    {
                        Some(row.seq)
                    } else {
                        None
                    }
                });
                self.event(Event::FilesMatched { handle, seq });
            }
            Command::Download { file, handle } => self.download(file, handle, false, 0),
            Command::DownloadRetained { file, handle } => self.download(file, handle, true, 0),
            Command::ResumeDownload {
                handle,
                checkpoint,
                done,
            } => {
                let reopened = self
                    .device
                    .as_ref()
                    .and_then(|device| {
                        device
                            .attachment_checkpoint(false, handle, &checkpoint.0, true)
                            .ok()
                    })
                    .and_then(|bytes| serde_json::from_slice::<FileInfo>(&bytes).ok());
                match reopened {
                    Some(file) if done < file.chunks => self.download(file, handle, true, done),
                    _ => self.event(Event::TransferFailed {
                        handle,
                        code: "bad_checkpoint".to_string(),
                    }),
                }
            }
            Command::Edit {
                chat,
                target,
                text,
                files,
                remove,
            } => self.push_content(
                chat,
                Kind::Edit,
                Some(target),
                Content {
                    text: Some(text),
                    files,
                    remove,
                    ..Content::default()
                },
            ),
            Command::Delete {
                chat,
                target,
                remove,
            } => self.push_content(
                chat,
                Kind::Delete,
                Some(target),
                Content {
                    remove,
                    ..Content::default()
                },
            ),
            Command::Seen {
                chat,
                up_to_seq,
                topic,
                thread,
            } if topic.is_some() || thread.is_some() => {
                self.seen_in_place(chat, up_to_seq, topic, thread);
            }
            Command::Seen {
                chat, up_to_seq, ..
            } => {
                let now = self.now;
                let state = self.chat(chat);
                if up_to_seq > state.seen.wanted {
                    state.seen.wanted = up_to_seq;
                    state.seen.at = now;
                }
                self.report(chat);
            }
            Command::Typing {
                chat,
                on,
                topic,
                thread,
            } => {
                // Typing is stale by the time a connection comes back, so it is not kept.
                if self.socket == Socket::Up {
                    let item = Item::Typing {
                        chat,
                        on,
                        topic,
                        thread_seq: thread,
                    };
                    self.queue.push(Level::Typing, item, Target::None);
                }
            }
            Command::Draft { chat, draft } => self.keep_draft(chat, draft),
            Command::FolderId => {
                let reference = reference();
                let frame = ClientFrame::FolderId { reference };
                if !self.ask(frame, reference, Waiting::FolderId) {
                    self.error("offline", "A new folder needs a connection");
                }
            }
            Command::Folders {
                folder_list,
                default,
            } => {
                self.arrange(folder_list, default);
            }
            Command::InApp {
                in_app,
                trouble,
                text,
            } => {
                self.in_app = in_app;
                self.trouble = trouble;
                self.presence_text = text;
                if self.socket == Socket::Up {
                    self.send_presence();
                }
            }
            Command::AgentBusy { busy } => {
                if self.agent_busy != busy {
                    self.agent_busy = busy;
                    self.send_presence();
                }
            }
            Command::PresenceOf { account } => {
                let reference = reference();
                let frame = ClientFrame::PresenceOf { reference, account };
                if !self.ask(frame, reference, Waiting::Presence) {
                    self.error(
                        "offline",
                        "Not connected, so the presence could not be read",
                    );
                }
            }
            Command::Kv { set, remove } => {
                if set.iter().any(|setting| !setting_fits(setting))
                    || remove.iter().any(|key| !setting_name_fits(key))
                {
                    return self.error("bad_setting", "A setting is not one this client may keep");
                }
                let Some(device) = self.device.as_ref() else {
                    return;
                };
                let mut sealed_list = Vec::with_capacity(set.len());
                for setting in set {
                    let Ok(plain) = serde_json::to_vec(&setting.value) else {
                        return self.error("internal", "A setting could not be written");
                    };
                    if unsealed(&setting.key) {
                        sealed_list.push(KvItem {
                            key: setting.key,
                            value: Bytes(plain),
                        });
                        continue;
                    }
                    match device.seal_kv(&setting.key, &plain) {
                        Ok(sealed) => sealed_list.push(KvItem {
                            key: setting.key,
                            value: Bytes(sealed),
                        }),
                        Err(_) => return self.error("seal", "A setting could not be sealed"),
                    }
                }
                let change = KvChange {
                    version: 0,
                    set: sealed_list,
                    remove,
                };
                if self.building_outbox.is_some() {
                    let reference = reference();
                    let change = KvChange {
                        version: self.kv_version.unwrap_or(0),
                        ..change
                    };
                    self.ask(
                        ClientFrame::KvSet { reference, change },
                        reference,
                        Waiting::KvSet,
                    );
                    return;
                }
                apply_change(&mut self.kv, &change.set, &change.remove);
                self.kv_out = Some(merge_change(self.kv_out.take(), change));
                self.dirty = true;
                self.show_kv();
                self.send_kv();
            }
            Command::Times { chat, seq, after } => {
                let reference = reference();
                let frame = ClientFrame::Times {
                    reference,
                    chat,
                    seq,
                    after,
                };
                if !self.ask(frame, reference, Waiting::Transient) {
                    self.error("offline", "Not connected, so the times could not be read");
                }
            }
            Command::Devices => self.get("/api/v1/devices".to_string(), Asked::Devices),
            Command::SendSticker {
                chat,
                sticker,
                reply,
                topic,
                thread,
            } => {
                let fields = serde_json::json!({ "sticker": sticker }).to_string();
                self.push_content(
                    chat,
                    Kind::Content,
                    reply,
                    Content {
                        content_kind: Some(ContentKind::Sticker),
                        fields: Some(Secret(fields)),
                        sticker: Some(sticker),
                        topic,
                        thread_seq: thread,
                        ..Content::default()
                    },
                );
            }
            Command::SendActivity {
                chat,
                text,
                topic,
                thread,
            } => {
                let count = text.chars().count();
                if count == 0 || count > ACTIVITY_CHARS {
                    return self.error("bad_activity", "An activity is 1 to 140 characters");
                }
                let fields = serde_json::json!({ "text": text }).to_string();
                self.push_content(
                    chat,
                    Kind::Content,
                    None,
                    Content {
                        content_kind: Some(ContentKind::Activity),
                        fields: Some(Secret(fields)),
                        topic,
                        thread_seq: thread,
                        ..Content::default()
                    },
                );
            }
            Command::SendReaction {
                chat,
                emoji,
                on,
                topic,
                thread,
            } => {
                let Some(emoji) = emojis::get(&emoji) else {
                    return self.error("bad_emoji", "That is not an emoji a reaction can be");
                };
                let emoji = emoji.as_str().to_string();
                let fields = serde_json::json!({ "emoji": emoji }).to_string();
                self.push_content(
                    chat,
                    Kind::Content,
                    Some(on),
                    Content {
                        content_kind: Some(ContentKind::Reaction),
                        fields: Some(Secret(fields)),
                        emoji: Some(emoji),
                        topic,
                        thread_seq: thread,
                        ..Content::default()
                    },
                );
            }
            Command::Emoji => {
                let group_list = emojis::Group::iter()
                    .map(|group| EmojiGroup {
                        group: match group {
                            emojis::Group::SmileysAndEmotion => "smileys_and_emotion",
                            emojis::Group::PeopleAndBody => "people_and_body",
                            emojis::Group::AnimalsAndNature => "animals_and_nature",
                            emojis::Group::FoodAndDrink => "food_and_drink",
                            emojis::Group::TravelAndPlaces => "travel_and_places",
                            emojis::Group::Activities => "activities",
                            emojis::Group::Objects => "objects",
                            emojis::Group::Symbols => "symbols",
                            emojis::Group::Flags => "flags",
                        }
                        .to_string(),
                        emoji_list: group
                            .emojis()
                            .map(|emoji| EmojiItem {
                                emoji: emoji.as_str().to_string(),
                                name: emoji.name().to_string(),
                                shortcode_list: emoji.shortcodes().map(str::to_string).collect(),
                                tone_list: match emoji.skin_tones() {
                                    Some(tones) => tones
                                        .skip(1)
                                        .map(|tone| tone.as_str().to_string())
                                        .collect(),
                                    None => Vec::new(),
                                },
                            })
                            .collect(),
                    })
                    .collect();
                self.event(Event::Emoji { group_list });
            }
            Command::SendQuestion {
                chat,
                text,
                question,
                reply,
                topic,
                thread,
            } => {
                if let Err(error) = question.check() {
                    return self.error("bad_question", &error.to_string());
                }
                let fields = match serde_json::to_string(&question) {
                    Ok(fields) => fields,
                    Err(_) => return self.error("internal", "Could not write the question"),
                };
                self.push_content(
                    chat,
                    Kind::Content,
                    reply,
                    Content {
                        content_kind: Some(ContentKind::Question),
                        text,
                        fields: Some(Secret(fields)),
                        topic,
                        thread_seq: thread,
                        ..Content::default()
                    },
                );
            }
            Command::SendAnswer {
                chat,
                question,
                answer,
            } => self.answer(chat, None, &question, &answer),
            Command::SendScriptRequest {
                chat,
                request,
                reply,
            } => {
                if !request.valid() {
                    return self.error("bad_script", "The script request is invalid");
                }
                let Ok(fields) = serde_json::to_string(&request) else {
                    return self.error("internal", "Could not write the script request");
                };
                self.push_content(
                    chat,
                    Kind::Content,
                    reply,
                    Content {
                        content_kind: Some(ContentKind::ScriptRequest),
                        fields: Some(Secret(fields)),
                        ..Content::default()
                    },
                );
            }
            Command::SendScriptResult { chat, result } => {
                if result.request == 0 || result.status.trim().is_empty() {
                    return self.error("bad_script", "The script result is invalid");
                }
                let Ok(fields) = serde_json::to_string(&result) else {
                    return self.error("internal", "Could not write the script result");
                };
                self.push_content(
                    chat,
                    Kind::Content,
                    None,
                    Content {
                        content_kind: Some(ContentKind::ScriptResult),
                        fields: Some(Secret(fields)),
                        ..Content::default()
                    },
                );
            }
            command @ (Command::RequestScriptCapabilities { chat }
            | Command::ReplyScriptCapabilities { chat, .. }) => {
                let capability = match command {
                    Command::ReplyScriptCapabilities {
                        agent,
                        request,
                        api_version,
                        ..
                    } => {
                        #[cfg(feature = "script")]
                        let functions = self.account.and_then(|account| {
                            (api_version == SCRIPT_API_VERSION)
                                .then(|| {
                                    let saved = self.script_policies.get(&(account, agent));
                                    match (&self.script_default_policy, saved) {
                                        (Some(default), Some(saved)) => {
                                            let mut policy = saved.clone();
                                            policy.available.clone_from(&default.available);
                                            Some(policy.functions())
                                        }
                                        (Some(policy), None) | (None, Some(policy)) => {
                                            Some(policy.functions())
                                        }
                                        (None, None) => None,
                                    }
                                })
                                .flatten()
                        });
                        #[cfg(not(feature = "script"))]
                        let functions = {
                            let _ = agent;
                            None
                        };
                        let status = if functions.is_some() {
                            ScriptCapabilityStatus::Supported
                        } else {
                            ScriptCapabilityStatus::Unsupported
                        };
                        ScriptCapability::Response {
                            api_version,
                            request,
                            status,
                            function_list: functions.unwrap_or_default(),
                        }
                    }
                    _ => ScriptCapability::Request {
                        api_version: SCRIPT_API_VERSION,
                    },
                };
                if !capability.valid() {
                    return self.error("bad_script", "The capability message is invalid");
                }
                let Ok(fields) = serde_json::to_string(&capability) else {
                    return self.error("internal", "Could not write script capabilities");
                };
                self.push_content(
                    chat,
                    Kind::Content,
                    None,
                    Content {
                        content_kind: Some(ContentKind::ScriptCapability),
                        fields: Some(Secret(fields)),
                        ..Content::default()
                    },
                );
            }
            Command::SendOwnershipOffer {
                chat,
                account,
                chat_list,
            } => {
                self.send_ownership_offer(chat, account, chat_list);
            }
            Command::OwnershipOfferStatus { chat, seq } => {
                let reference = reference();
                self.ask_done(
                    ClientFrame::OwnershipOfferStatus {
                        reference,
                        chat,
                        seq,
                    },
                    reference,
                    Waiting::Done,
                );
            }
            Command::AnswerOwnershipOffer {
                chat,
                seq,
                accept,
                chat_list,
            } => {
                let reference = reference();
                self.ask_done(
                    ClientFrame::OwnershipOfferAnswer {
                        reference,
                        chat,
                        seq,
                        accept,
                        chat_list,
                    },
                    reference,
                    Waiting::Done,
                );
            }
            Command::RemoveOwnedPair { chat, chat_list } => {
                let reference = reference();
                self.ask_done(
                    ClientFrame::ChatRemovePair {
                        reference,
                        chat,
                        chat_list,
                    },
                    reference,
                    Waiting::Done,
                );
            }
            Command::ScriptClaim { chat, seq, action } => {
                let reference = reference();
                self.ask_done(
                    ClientFrame::ScriptClaim {
                        reference,
                        chat,
                        seq,
                        action,
                    },
                    reference,
                    Waiting::ScriptClaim { chat, seq },
                );
            }
            Command::ScriptClaimStatus { chat, seq } => {
                let reference = reference();
                self.ask_done(
                    ClientFrame::ScriptClaimStatus {
                        reference,
                        chat,
                        seq,
                    },
                    reference,
                    Waiting::ScriptClaim { chat, seq },
                );
            }
            Command::SendGraph {
                chat,
                graph,
                text,
                reply,
                topic,
                thread,
            } => {
                if let Err(error) = graph.check() {
                    return self.error("bad_graph", &error.to_string());
                }
                let fields = match serde_json::to_string(&HashMap::from([("graph", graph)])) {
                    Ok(fields) => fields,
                    Err(_) => return self.error("internal", "Could not write the graph"),
                };
                self.push_content(
                    chat,
                    Kind::Content,
                    reply,
                    Content {
                        content_kind: Some(ContentKind::Graph),
                        text,
                        fields: Some(Secret(fields)),
                        topic,
                        thread_seq: thread,
                        ..Content::default()
                    },
                );
            }
            Command::EditAnswer {
                chat,
                target,
                question,
                answer,
            } => self.answer(chat, Some(target), &question, &answer),
            Command::SendSuggestion {
                chat,
                text,
                suggestion,
                reply,
                topic,
                thread,
            } => {
                if let Some(text) = &text
                    && text.0.chars().count() > crate::protocol::SUGGESTION_TEXT
                {
                    return self.error("bad_suggestion", "A suggestion's text is too long");
                }
                if let Err(error) = suggestion.check() {
                    return self.error("bad_suggestion", &error.to_string());
                }
                if let Suggestion::CreateChat(request) = &suggestion {
                    let owner = self
                        .account
                        .and_then(|me| self.accounts.get(&me))
                        .and_then(|info| info.owner);
                    let direct = owner.is_some_and(|owner| {
                        self.chats.get(&chat).is_some_and(|state| {
                            state.chat_type == Some(ChatType::Direct)
                                && state.member_list.contains(&owner)
                        })
                    });
                    if !direct || topic.is_some() || thread.is_some() {
                        return self.error(
                            "no_permission",
                            "Send the creation suggestion to the agent's owner",
                        );
                    }
                    let profile = ChatProfilePlain {
                        name: request
                            .name
                            .clone()
                            .unwrap_or_else(|| request.username.clone()),
                        bio: request.bio.clone(),
                        rules: request.rules.clone(),
                        link_list: request.link_list.clone(),
                        ..ChatProfilePlain::default()
                    };
                    if let Err(message) = checked_chat_profile(profile) {
                        return self.error("bad_profile", message);
                    }
                }
                let fields = match serde_json::to_string(&suggestion) {
                    Ok(fields) => fields,
                    Err(_) => return self.error("internal", "Could not write the suggestion"),
                };
                self.push_content(
                    chat,
                    Kind::Content,
                    reply,
                    Content {
                        content_kind: Some(ContentKind::Suggestion),
                        text,
                        fields: Some(Secret(fields)),
                        topic,
                        thread_seq: thread,
                        ..Content::default()
                    },
                );
            }
            Command::AcceptSuggestion {
                chat,
                seq,
                suggestion,
            } => match suggestion {
                Suggestion::Folder(folder) => self.accept(chat, seq, folder, None),
                Suggestion::CreateChat(request) => self.accept_chat_suggestion(chat, seq, *request),
                Suggestion::Unknown => {
                    self.error("bad_suggestion", "This suggestion needs a newer keryx")
                }
            },
            Command::DeclineSuggestion { chat, seq } => self.send_ack(
                chat,
                Ack {
                    suggestion: seq,
                    accepted: false,
                    created: None,
                    left: None,
                    chat: None,
                },
            ),
            Command::Stickers => self.get("/api/v1/stickers".to_string(), Asked::Stickers),
            Command::StickerImage { sticker } => self.issue(Request {
                method: "GET".to_string(),
                path: format!("/api/v1/stickers/{sticker}"),
                body: None,
                bytes: None,
                raw: true,
                asked: Asked::StickerImage { sticker },
                attempt: 0,
            }),
            Command::StartCall {
                chat,
                video,
                voice,
                record,
            } => self.push_content(
                chat,
                Kind::Content,
                None,
                Content {
                    content_kind: Some(ContentKind::Call),
                    call: Some(CallBody {
                        video,
                        voice,
                        record,
                    }),
                    ..Content::default()
                },
            ),
            Command::DeclineCall { chat, call_seq } => {
                let reference = reference();
                let frame = ClientFrame::CallEvent {
                    reference,
                    chat,
                    call_seq,
                    kind: CallEventKind::Decline,
                    sealed: None,
                };
                if !self.ask(frame, reference, Waiting::Transient) {
                    self.error("offline", "Not connected, so the call was not declined");
                }
            }
            Command::JoinCall {
                chat,
                call_seq,
                record,
            } => self.join_call(chat, call_seq, record),
            Command::LeaveCall { chat } => {
                if self.call.as_ref().is_some_and(|call| call.chat == chat) {
                    self.call = None;
                    self.out.push(Output::LeaveCall { chat });
                }
            }
            Command::OpenCallArchive {
                chat,
                call_seq,
                call_list,
            } => self.open_call_archive(chat, call_seq, call_list),
            Command::CloseCallArchive => self.opening_call = None,
            Command::CallText {
                chat,
                call_seq,
                text,
            } => self.call_text(chat, call_seq, text),
            Command::Terminate { device, words } => {
                let Some(account) = self.account else {
                    return self.error("not_logged_in", "Log in first");
                };
                let keys = match seed::derive(&words.0) {
                    Ok(keys) => keys,
                    Err(error) => return self.error("bad_words", &error.to_string()),
                };
                let signature = sign_revocation(&keys, &account, &device);
                let body = SignedBody {
                    signature: Bytes(signature.to_vec()),
                };
                self.request(
                    "POST",
                    format!("/api/v1/devices/{device}/terminate"),
                    Some(&body),
                    Asked::Terminate { device },
                );
            }
            Command::LogOut => {
                let Some(device) = self.device.as_ref() else {
                    return self.error("no_device", "This client has no device");
                };
                let id = device.record().device;
                let signature = match device.sign_logout() {
                    Ok(signature) => signature,
                    Err(error) => return self.error("sign_failed", &error.to_string()),
                };
                let body = SignedBody {
                    signature: Bytes(signature.to_vec()),
                };
                self.request(
                    "POST",
                    format!("/api/v1/devices/{id}/logout"),
                    Some(&body),
                    Asked::LogOut,
                );
            }
            Command::Profile { account } => {
                if self.profiles.contains_key(&account) {
                    self.show_profile(account);
                } else {
                    self.ask_account(account);
                    self.ask_profile(account);
                }
            }
            Command::Photo { account } => self.ask_photo(account),
            Command::SaveProfile { bio, link_list } => {
                let Some(me) = self.account else {
                    return self.error("not_logged_in", "Log in first");
                };
                let Some(mut body) = self.profile_body(me) else {
                    return;
                };
                body.bio = bio
                    .map(|bio| bio.trim().to_string())
                    .filter(|bio| !bio.is_empty());
                body.link_list = link_list
                    .into_iter()
                    .map(|link| ProfileLink {
                        name: link.name.trim().to_string(),
                        url: link.url.trim().to_string(),
                    })
                    .collect();
                if let Err(message) = check_profile(&body) {
                    return self.error("bad_profile", message);
                }
                self.put_profile(me, body);
            }
            Command::SetPhoto { jpeg, thumbnail } => {
                let Some(me) = self.account else {
                    return self.error("not_logged_in", "Log in first");
                };
                self.set_photo(me, &jpeg, &thumbnail);
            }
            Command::RemovePhoto => {
                let Some(me) = self.account else {
                    return self.error("not_logged_in", "Log in first");
                };
                let Some(mut body) = self.profile_body(me) else {
                    return;
                };
                body.photo = None;
                self.put_profile(me, body);
            }
            Command::SetNames {
                display_name,
                username,
                password,
            } => {
                let Some(account) = self.account else {
                    return self.error("not_logged_in", "Log in first");
                };
                let body = NamesBody {
                    display_name,
                    username,
                    password: password.map(|password| password.0.clone()),
                };
                self.request(
                    "PUT",
                    format!("/api/v1/accounts/{account}/names"),
                    Some(&body),
                    Asked::Names,
                );
            }
            Command::CreateChat {
                chat_type,
                username,
                name,
                bio,
                link_list,
                rules,
                topics,
                findable,
                options,
            } => {
                let Some(base) = chat_type.username_base(&username) else {
                    return self.error(
                        "bad_username",
                        "Enter a valid username with the suffix for this chat",
                    );
                };
                let profile = ChatProfilePlain {
                    name: name
                        .filter(|name| !name.trim().is_empty())
                        .unwrap_or_else(|| base.to_string()),
                    bio,
                    link_list,
                    rules,
                    ..ChatProfilePlain::default()
                };
                self.create_group(chat_type, username, profile, options, topics, findable);
            }
            Command::ChatPhoto {
                chat,
                jpeg,
                thumbnail,
            } => match prepare_photo(&jpeg, &thumbnail) {
                Ok(photo) => self.upload_chat_photo(chat, None, photo),
                Err(message) => self.error("bad_files", message),
            },
            Command::ChatPhotoGet { chat } => self.ask_chat_photo(chat, None),
            Command::AddMembers {
                chat,
                account_list,
                note,
            } => {
                let note = match checked_note(note) {
                    Ok(note) => note,
                    Err(message) => return self.error("bad_note", message),
                };
                self.add_members(chat, account_list, note);
            }
            Command::LetIn { chat, account } => self.add_members(chat, vec![account], None),
            Command::RemoveMembers { chat, account_list } => {
                self.remove_members(chat, account_list)
            }
            Command::SetRole {
                chat,
                account,
                role,
            } => {
                let reference = reference();
                let frame = ClientFrame::ChatRole {
                    reference,
                    chat,
                    account,
                    role,
                };
                self.ask_done(frame, reference, Waiting::Done);
            }
            Command::Leave { chat } => {
                let reference = reference();
                let frame = ClientFrame::Leave { reference, chat };
                self.ask_done(frame, reference, Waiting::Left { chat });
            }
            Command::RemoveChat { chat } => {
                let reference = reference();
                let frame = ClientFrame::ChatRemove { reference, chat };
                self.ask_done(frame, reference, Waiting::Left { chat });
            }
            Command::AskToJoin { chat, note } => {
                let reference = reference();
                let frame = ClientFrame::JoinRequest {
                    reference,
                    chat,
                    note,
                };
                self.ask_done(frame, reference, Waiting::Done);
            }
            Command::CancelAsk { chat } => {
                let reference = reference();
                let frame = ClientFrame::JoinCancel { reference, chat };
                self.ask_done(frame, reference, Waiting::Done);
            }
            Command::DeclineAsk { chat, account } => {
                let reference = reference();
                let frame = ClientFrame::JoinDecline {
                    reference,
                    chat,
                    account,
                };
                self.ask_done(frame, reference, Waiting::Done);
            }
            Command::Requests { chat } => {
                self.get(
                    format!("/api/v1/chats/{chat}/requests"),
                    Asked::Requests { chat },
                );
            }
            Command::AnswerInvite { chat, accept } => {
                // The invitation holds the chat's profile key, which opens its profile with nobody
                // online, and which the join commit shares with this account's other devices.
                let sealed = self
                    .invitations
                    .get(&chat)
                    .map(|item| item.sealed.0.clone());
                if accept
                    && let (Some(sealed), Some(device)) = (sealed, self.device.as_mut())
                    && let Ok(opened) = device.open_invitation(chat, &sealed)
                    && let Ok(plain) = serde_json::from_slice::<InvitationPlain>(&opened)
                    && let Some(key) = fixed::<16>(&plain.key.0)
                {
                    device.set_chat_key(chat, key);
                    self.dirty = true;
                }
                let reference = reference();
                let frame = ClientFrame::InviteAnswer {
                    reference,
                    chat,
                    accept,
                };
                self.ask_done(frame, reference, Waiting::InviteAnswer { chat, accept });
            }
            Command::Members { chat } => {
                let reference = reference();
                let frame = ClientFrame::Members { reference, chat };
                self.ask_done(frame, reference, Waiting::Members);
            }
            Command::OpenHistory { chat, event_list } => {
                for event in event_list {
                    if event.chat == chat {
                        self.show_chat_event(event);
                    }
                }
            }
            Command::CreateTopic {
                chat,
                topic,
                name,
                bio,
                link_list,
                rules,
                options,
            } => {
                let profile = TopicProfilePlain {
                    name: Some(name),
                    bio,
                    link_list,
                    rules,
                    photo: None,
                };
                let profile = match checked_topic_profile(profile) {
                    Ok(profile) => profile,
                    Err(message) => return self.error("bad_topic", message),
                };
                if topic == GENERAL_TOPIC {
                    return self.error("bad_topic", "A new topic needs its own ID");
                }
                let Some(device) = self.device.as_ref() else {
                    return self.error("no_device", "This client has no device");
                };
                let Ok(plain) = serde_json::to_vec(&profile) else {
                    return self.error("bad_profile", "The topic could not be written");
                };
                let (sealed, signature) = match device.seal_chat_profile(chat, Some(topic), &plain)
                {
                    Ok(sealed) => sealed,
                    Err(error) => return self.error("seal_failed", &error.to_string()),
                };
                let reference = reference();
                self.ask_done(
                    ClientFrame::CreateTopic {
                        reference,
                        topic: Box::new(CreateTopicBody {
                            chat,
                            topic,
                            options,
                            profile: ChatProfileBody {
                                sealed: Bytes(sealed),
                                signature: Bytes(signature.to_vec()),
                                photo: None,
                            },
                        }),
                    },
                    reference,
                    Waiting::Done,
                );
            }
            Command::Topics {
                chat,
                on,
                topic_list,
                expected_topics,
            } => {
                self.set_topics(chat, on, topic_list, expected_topics);
            }
            Command::ChatProfile {
                chat,
                name,
                bio,
                link_list,
                rules,
            } => {
                let profile = ChatProfilePlain {
                    name,
                    bio,
                    link_list,
                    rules,
                    ..ChatProfilePlain::default()
                };
                self.edit_chat_profile(chat, profile);
            }
            Command::TopicProfile {
                chat,
                topic,
                bio,
                link_list,
                rules,
            } => {
                let mut profile = match checked_topic_profile(TopicProfilePlain {
                    name: self
                        .chats
                        .get(&chat)
                        .and_then(|state| state.topic_profiles.get(&topic))
                        .and_then(|(profile, _)| profile.name.clone()),
                    bio,
                    link_list,
                    photo: None,
                    rules,
                }) {
                    Ok(profile) => profile,
                    Err(message) => return self.error("bad_profile", message),
                };
                profile.photo = self
                    .chat(chat)
                    .topic_profiles
                    .get(&topic)
                    .and_then(|(current, _)| current.photo.clone());
                self.send_topic_profile(chat, topic, profile);
            }
            Command::TopicPhoto {
                chat,
                topic,
                jpeg,
                thumbnail,
            } => match prepare_photo(&jpeg, &thumbnail) {
                Ok(photo) => self.upload_chat_photo(chat, Some(topic), photo),
                Err(message) => self.error("bad_files", message),
            },
            Command::TopicPhotoGet { chat, topic } => self.ask_chat_photo(chat, Some(topic)),
            Command::TopicOptions {
                chat,
                topic,
                options,
            } => {
                let reference = reference();
                let frame = ClientFrame::TopicOptions {
                    reference,
                    chat,
                    topic,
                    options: Box::new(options),
                };
                self.ask_done(frame, reference, Waiting::Done);
            }
            Command::TopicRole {
                chat,
                topic,
                account,
                role,
            } => {
                let reference = reference();
                let frame = ClientFrame::TopicRole {
                    reference,
                    chat,
                    topic,
                    account,
                    role,
                };
                self.ask_done(frame, reference, Waiting::Done);
            }
            Command::ChatOptions { chat, options } => {
                let reference = reference();
                let frame = ClientFrame::ChatOptions {
                    reference,
                    chat,
                    options: options.clone(),
                };
                self.ask_done(frame, reference, Waiting::OptionsSaved { chat, options });
            }
            Command::Findable {
                chat,
                findable,
                name,
                bio,
            } => {
                let reference = reference();
                let shown = match (findable, &name) {
                    (true, Some(name)) => Some(FindableItem {
                        name: name.clone(),
                        bio: bio.clone(),
                    }),
                    _ => None,
                };
                let frame = ClientFrame::Findable {
                    reference,
                    chat,
                    findable: FindableBody {
                        findable,
                        name,
                        bio,
                    },
                };
                self.ask_done(
                    frame,
                    reference,
                    Waiting::FindableSaved {
                        chat,
                        findable: shown,
                    },
                );
            }
            Command::NetworkBack => {
                for (_, request) in std::mem::take(&mut self.later) {
                    self.issue(request);
                }
                if self.socket == Socket::Down && !self.stopped && self.device.is_some() {
                    self.retry = 0;
                    self.connect();
                }
                // A socket that outlived the network's loss: the platform's own state may have
                // moved off connected, so it hears it again, and one `sync` brings the list that
                // tells it the server answered, with anything the flap cost.
                if self.socket == Socket::Up {
                    self.event(Event::Online);
                    self.start_sync(None, self.since);
                }
            }
        }
    }

    /// Asks for a challenge first, even with no device loaded, since its answer names the account
    /// whose slots a platform keeps by account id.
    fn log_in(&mut self, username: String, password: Secret, captcha: Option<CaptchaAnswer>) {
        self.opening = None;
        self.untag(TagKey::Opening);
        let body = ChallengeBody {
            username: Some(username.clone()),
            account: None,
            purpose: "device_login".to_string(),
        };
        let credentials = Credentials::Password {
            username,
            password,
            captcha,
        };
        self.request(
            "POST",
            "/api/v1/challenge".to_string(),
            Some(&body),
            Asked::Challenge { credentials },
        );
    }

    /// An agent logs in with its token, asking its challenge by the account the token names. It is
    /// kept, so a lost session logs in again by itself.
    fn log_in_agent(&mut self, token: Secret) {
        if matches!(self.agent_activation, Some(AgentActivation::Saving)) {
            return;
        }
        self.opening = None;
        let Some(account) = agent_of_token(&token.0) else {
            return self.error("bad_token", "That is not an agent's token");
        };
        self.agent_token = Some(token.clone());
        let body = ChallengeBody {
            username: None,
            account: Some(account),
            purpose: "device_login".to_string(),
        };
        self.request(
            "POST",
            "/api/v1/challenge".to_string(),
            Some(&body),
            Asked::Challenge {
                credentials: Credentials::Agent { token },
            },
        );
    }

    /// Logs in proving the loaded device with the challenge, or with no device.
    fn prove_and_log_in(&mut self, credentials: Credentials, challenge: Bytes) {
        let Some(device) = self.device.as_ref() else {
            return self.post_login(credentials, None);
        };
        let Some(fixed_challenge) = fixed::<32>(&challenge.0) else {
            return self.error("bad_reply", "The challenge is not 32 bytes");
        };
        let signature = match device.sign_device_login(&fixed_challenge) {
            Ok(signature) => signature,
            Err(error) => return self.error("sign_failed", &error.to_string()),
        };
        let proof = DeviceProof {
            id: device.record().device,
            challenge,
            signature: Bytes(signature.to_vec()),
        };
        self.post_login(credentials, Some(proof));
    }

    /// The slots for the account a login found. A device that does not load is reported, and
    /// the login goes on without it, as a new device.
    fn opened(&mut self, first: Option<Vec<u8>>, second: Option<Vec<u8>>) {
        let Some(Opening {
            account,
            credentials,
            challenge,
        }) = self.opening.take()
        else {
            return;
        };
        if first.is_some() || second.is_some() {
            match Device::import(first.as_deref(), second.as_deref()) {
                Ok(mut imported) if imported.device.record().account == account => {
                    // The queue that held any commit still waiting is gone with the last run.
                    match imported.device.drop_pending_commits() {
                        Ok(dropped) => self.dirty = dropped,
                        Err(error) => self.error("load_failed", &error.to_string()),
                    }
                    self.account = Some(account);
                    self.since = imported.device.since();
                    self.device = Some(imported.device);
                    self.unshelve();
                }
                Ok(_) => self.error("wrong_account", "This device belongs to another account"),
                Err(error) => self.error("load_failed", &error.to_string()),
            }
        }
        self.prove_and_log_in(credentials, challenge);
    }

    fn post_login(&mut self, credentials: Credentials, device: Option<DeviceProof>) {
        let with_device = device.is_some();
        match &credentials {
            Credentials::Password {
                username,
                password,
                captcha,
            } => {
                let body = LoginBody {
                    username: username.clone(),
                    password: password.0.clone(),
                    captcha: captcha.clone(),
                    device,
                };
                let route = match self.auth {
                    Auth::Cookie => "/api/v1/login",
                    Auth::Token => "/api/v1/login/token",
                };
                self.request(
                    "POST",
                    route.to_string(),
                    Some(&body),
                    Asked::Login {
                        credentials,
                        with_device,
                    },
                );
            }
            Credentials::Agent { token } => {
                let body = AgentLoginBody {
                    token: token.0.clone(),
                    device,
                };
                self.request(
                    "POST",
                    "/api/v1/login/agent".to_string(),
                    Some(&body),
                    Asked::Login {
                        credentials,
                        with_device,
                    },
                );
            }
        }
    }

    /// Provisions the new agent's device with its account, so it can receive before it connects.
    fn create_agent(
        &mut self,
        username: String,
        display_name: String,
        permission_list: Vec<String>,
        admin: bool,
    ) {
        let words = match seed::generate(12) {
            Ok(words) => Secret(words.to_string()),
            Err(error) => return self.error("bad_words", &error.to_string()),
        };
        let Ok(account) = Ulid::new() else {
            return self.error("device_failed", "Could not generate the agent account ID");
        };
        let Ok(device_id) = Ulid::new() else {
            return self.error("device_failed", "Could not generate the agent device ID");
        };
        let keys = match seed::derive(&words.0) {
            Ok(keys) => keys,
            Err(error) => return self.error("bad_words", &error.to_string()),
        };
        let mut device = match Device::create(&keys, account, device_id) {
            Ok(device) => device,
            Err(error) => return self.error("device_failed", &error.to_string()),
        };
        let mut key_package_list = Vec::new();
        for _ in 0..KEY_PACKAGES {
            match device.key_package() {
                Ok(package) => key_package_list.push(Bytes(package)),
                Err(error) => return self.error("key_package_failed", &error.to_string()),
            }
        }
        let last_resort = match device.last_resort_key_package() {
            Ok(package) => Bytes(package),
            Err(error) => return self.error("key_package_failed", &error.to_string()),
        };
        let snapshot = match device.export() {
            Ok(snapshot) => snapshot,
            Err(error) => return self.error("save_failed", &error.to_string()),
        };
        let sealed =
            match agent_bootstrap_payload(&keys, account, device_id, &snapshot.bytes, false) {
                Ok(sealed) => Bytes(sealed.to_vec()),
                Err(error) => return self.error("device_failed", &error.to_string()),
            };
        let record = device.record();
        let body = CreateAgentBody {
            account,
            username: username.clone(),
            display_name,
            permission_list,
            admin,
            keys: self.keys_body(&keys, account),
            bootstrap: AgentProvision {
                snapshot: AgentBootstrap {
                    device: device_id,
                    sealed,
                },
                public_key: Bytes(record.device_public.to_vec()),
                stamp: Bytes(record.stamp.to_vec()),
                key_package_list,
                last_resort,
            },
        };
        self.request(
            "POST",
            "/api/v1/agents".to_string(),
            Some(&body),
            Asked::CreateAgent {
                account,
                username,
                words,
            },
        );
    }

    /// The agent and its device exist. Keep its profile key for editing its bio and photo.
    fn agent_made(&mut self, account: Ulid, username: String, token: Secret, words: Secret) {
        let keys = match seed::derive(&words.0) {
            Ok(keys) => keys,
            Err(error) => return self.error("bad_words", &error.to_string()),
        };
        if let Some(device) = self.device.as_mut() {
            device.keep_profile_key(account, keys.profile());
            self.dirty = true;
        }
        self.profiles.insert(
            account,
            ProfileState {
                account,
                version: 0,
                username: username.clone(),
                display_name: None,
                signed: None,
                photo: None,
                body: None,
            },
        );
        self.event(Event::AgentCreated {
            account,
            username,
            token,
            words,
        });
    }

    /// A renew, revoke or disable asks for the agent's device first. If it has one, the words
    /// sign its termination.
    fn end_agent(&mut self, agent: Ulid, words: Secret, end: AgentEnd) {
        self.get(
            "/api/v1/agents".to_string(),
            Asked::AgentDevice { agent, words, end },
        );
    }

    fn agent_device_known(
        &mut self,
        agent: Ulid,
        words: Secret,
        end: AgentEnd,
        agent_list: Vec<AgentItem>,
    ) {
        let Some(item) = agent_list.into_iter().find(|item| item.id == agent) else {
            return self.error("no_such_account", "That is not one of your agents");
        };
        let statement = match item.device {
            Some(device) => {
                let keys = match seed::derive(&words.0) {
                    Ok(keys) => keys,
                    Err(error) => return self.error("bad_words", &error.to_string()),
                };
                Some(AgentStatement {
                    device,
                    signature: Bytes(sign_revocation(&keys, &agent, &device).to_vec()),
                })
            }
            None => None,
        };
        let body = AgentEndBody {
            statement,
            target: None,
        };
        let (method, path) = match end {
            AgentEnd::Renew => ("POST", format!("/api/v1/agents/{agent}/token")),
            AgentEnd::Revoke => ("DELETE", format!("/api/v1/agents/{agent}/token")),
            AgentEnd::Disable => ("POST", format!("/api/v1/agents/{agent}/disable")),
        };
        self.request(method, path, Some(&body), Asked::AgentEnded { agent, end });
    }

    fn set_words(&mut self, words: &Secret, restore: bool) {
        let Some(account) = self.account else {
            return self.error("not_logged_in", "Log in first");
        };
        let keys = match seed::derive(&words.0) {
            Ok(keys) => keys,
            Err(error) => return self.error("bad_words", &error.to_string()),
        };
        if restore {
            let stored = match self.accounts.get(&account) {
                Some(info) => info.master_public.clone(),
                None => None,
            };
            if stored != Some(Bytes(keys.master_public().to_vec())) {
                return self.error("wrong_words", "Those are not this account's words");
            }
            if let Some(AgentActivation::AwaitingWords(bootstrap)) = &self.agent_activation {
                let device = bootstrap.device;
                let Ok(plain) =
                    agent_bootstrap_payload(&keys, account, device, &bootstrap.sealed.0, true)
                else {
                    return self.error(
                        "bad_agent_bootstrap",
                        "Could not open the agent's initial device",
                    );
                };
                let Ok(imported) = Device::import(Some(&plain), None) else {
                    return self.error(
                        "bad_agent_bootstrap",
                        "Could not read the agent's initial device",
                    );
                };
                let record = imported.device.record();
                if record.device != device
                    || record.account != account
                    || record.master_public != *keys.master_public()
                {
                    return self.error(
                        "bad_agent_bootstrap",
                        "The initial device belongs to a different account or device",
                    );
                }
                self.keys = Some(keys);
                self.keep_device(imported.device);
                self.agent_activation = Some(AgentActivation::Saving);
                return;
            }
            self.keys = Some(keys);
            self.request::<EmptyReply>(
                "POST",
                "/api/v1/devices/id".to_string(),
                None,
                Asked::DeviceId { restore: true },
            );
            return;
        }
        let body = self.keys_body(&keys, account);
        self.keys = Some(keys);
        self.request(
            "PUT",
            "/api/v1/account/keys".to_string(),
            Some(&body),
            Asked::AccountKeys,
        );
    }

    fn keys_body(&self, keys: &AccountKeys, account: Ulid) -> AccountKeysBody {
        AccountKeysBody {
            master_public: Bytes(keys.master_public().to_vec()),
            account_public: Bytes(keys.account_public().to_vec()),
            account_stamp: Bytes(stamp_account_key(keys, &account).to_vec()),
            invite_public: Bytes(keys.invite_public().to_vec()),
            invite_stamp: Bytes(stamp_invite_key(keys, &account).to_vec()),
        }
    }

    /// Asks for each account not known yet, so the platform can name the people a list shows.
    fn know(&mut self, account_list: impl IntoIterator<Item = Ulid>) {
        for account in account_list {
            if !self.accounts.contains_key(&account) {
                self.ask_account(account);
            }
        }
    }

    fn ask_account(&mut self, account: Ulid) {
        if self.asked_accounts.insert(account) {
            self.get(
                format!("/api/v1/accounts/{account}"),
                Asked::Account { account },
            );
        }
    }

    /// Reads the chat's newest messages from the archive, below `before` if given.
    fn read_rows(&mut self, chat: Ulid, before: Option<u64>) {
        let id = self.next_id;
        self.next_id += 1;
        self.reading.insert(id, chat);
        if self.storage.is_some() {
            self.read_store(
                id,
                EventStoreRequest::ReadRows {
                    chat,
                    before_seq: before,
                    limit: PAGE,
                },
                EventStoreWait::Read,
            );
        } else {
            self.out.push(Output::ReadRows {
                id,
                chat,
                before_seq: before,
                limit: PAGE,
            });
        }
    }

    fn open_chat(&mut self, chat: Ulid) {
        self.chat(chat).oldest_seq = None;
        self.read_rows(chat, None);
    }

    fn load_older(&mut self, chat: Ulid) {
        let before = self.chat(chat).oldest_seq;
        if matches!(before, Some(before) if before <= 1) {
            return self.event(Event::PageLoaded {
                chat,
                has_older: false,
            });
        }
        self.read_rows(chat, before);
    }

    /// The archive's answer to `read_rows`: call rows first, so their messages show their ends. The
    /// chat's events are shown as lines only, since what they changed is long applied.
    fn rows_read(&mut self, id: u64, rows: ArchiveRows) {
        let ArchiveRows {
            message_list,
            call_list,
            chat_event_list,
            message_problem_list,
        } = rows;
        let Some(chat) = self.reading.remove(&id) else {
            return;
        };
        for event in call_list {
            self.call_row(event, false);
        }
        for event in chat_event_list {
            self.know([event.actor].into_iter().chain(account_target(&event)));
            self.show_chat_event(event);
        }
        let state = self.chat(chat);
        if let Some(first) = message_list.first() {
            state.oldest_seq = Some(match state.oldest_seq {
                Some(oldest) => oldest.min(first.seq),
                None => first.seq,
            });
        }
        let has_older = match message_list.first() {
            Some(first) => first.seq > 1,
            None => false,
        };
        let problems: HashMap<_, _> = message_problem_list
            .into_iter()
            .filter_map(|entry| {
                entry
                    .problem
                    .map(|problem| ((entry.chat, entry.seq), problem))
            })
            .collect();
        self.open_list_with_problems(chat, message_list, true, true, false, &problems);
        self.event(Event::PageLoaded { chat, has_older });
    }

    /// Asks the archive for the next rows the search under way has not looked at.
    fn scan_rows(&mut self) {
        let id = self.next_id;
        self.next_id += 1;
        let Some(scan) = self.scan.as_mut() else {
            return;
        };
        scan.reading = Some(id);
        let before = scan.before;
        if self.storage.is_some() {
            self.read_store(
                id,
                EventStoreRequest::ScanRows {
                    before,
                    limit: SCAN_ROWS,
                },
                EventStoreWait::Scan,
            );
        } else {
            self.out.push(Output::ScanRows {
                id,
                before,
                limit: SCAN_ROWS,
            });
        }
    }

    /// The archive's answer to `scan_rows`. Each message is checked and opened as when shown, and
    /// matched by its newest text: an edit is met before what it edits, as rows come newest first.
    fn rows_scanned(&mut self, id: u64, message_list: Vec<MessageFrame>, total: u64) {
        let Some(mut scan) = self.scan.take() else {
            return;
        };
        if scan.reading != Some(id) {
            self.scan = Some(scan);
            return;
        }
        scan.reading = None;
        let (hit_list, done) = self.scan_page(&mut scan, &message_list);
        self.event(Event::MessageHits {
            text: scan.text.clone(),
            hit_list,
            scanned: scan.scanned,
            total: total.max(scan.scanned),
            done,
            more: scan.more,
        });
        self.scan = Some(scan);
        if !done {
            self.scan_rows();
        }
    }

    #[cfg(feature = "script")]
    fn script_scan_page(&mut self, action: Ulid) {
        let id = self.next_id;
        self.next_id += 1;
        let Some((scan, _)) = self.script_scans.get_mut(&action) else {
            return;
        };
        scan.reading = Some(id);
        let before = scan.before;
        self.read_store(
            id,
            EventStoreRequest::ScanRows {
                before,
                limit: SCAN_ROWS,
            },
            EventStoreWait::ScriptScan { action },
        );
    }

    #[cfg(feature = "script")]
    fn script_scanned(&mut self, action: Ulid, id: u64, message_list: Vec<MessageFrame>) {
        let Some((mut scan, mut hits)) = self.script_scans.remove(&action) else {
            return;
        };
        if scan.reading != Some(id) {
            self.script_scans.insert(action, (scan, hits));
            return;
        }
        let (page, done) = self.scan_page(&mut scan, &message_list);
        hits.extend(page.into_iter().map(crate::script::SearchHit::from));
        if done {
            self.event(Event::ScriptSearchHits {
                id: action,
                result: Some(crate::script::SearchPage {
                    hit_list: hits,
                    more: scan.more,
                }),
                code: None,
            });
        } else {
            self.script_scans.insert(action, (scan, hits));
            self.script_scan_page(action);
        }
    }

    #[cfg(feature = "script")]
    fn script_search_error(&mut self, id: Ulid, code: &str) {
        self.script_scans.remove(&id);
        self.event(Event::ScriptSearchHits {
            id,
            result: None,
            code: Some(code.to_string()),
        });
    }

    fn scan_page(&self, scan: &mut Scan, message_list: &[MessageFrame]) -> (Vec<Hit>, bool) {
        let read = message_list.len();
        let mut hit_list = Vec::new();
        let mut looked: usize = 0;
        for message in message_list {
            looked += 1;
            scan.before = Some(ScanAt {
                saved_at: message.server_saved_at.unwrap_or(0),
                chat: message.chat,
                seq: message.seq,
            });
            if let Some(hit) = self.scanned_one(scan, message) {
                hit_list.push(hit);
                scan.found += 1;
                if scan.found >= SEARCH_HITS {
                    break;
                }
            }
        }
        scan.scanned += u64::try_from(looked).unwrap_or(u64::MAX);
        scan.more = looked < read || u32::try_from(read).is_ok_and(|read| read >= SCAN_ROWS);
        let done = scan.found >= SEARCH_HITS || !scan.more;
        (hit_list, done)
    }

    /// One row of a search: a hit when its newest text, a caption or a file's name, description,
    /// title or artist holds what is looked for. Anything that does not check out is passed over.
    /// A delete passes over what it points at, which the archive may hold until a `sync` wipes it.
    fn scanned_one(&self, scan: &mut Scan, message: &MessageFrame) -> Option<Hit> {
        let kind = message.kind?;
        let shown = match (kind, message.pointer_seq) {
            (Kind::Content, None) => message.seq,
            (Kind::Edit, Some(target)) => target,
            (Kind::Delete, Some(target)) => {
                scan.edited.insert((message.chat, target));
                return None;
            }
            _ => return None,
        };
        if !scan.edited.insert((message.chat, shown)) {
            return None;
        }
        if !matches!(
            message.content_kind,
            None | Some(
                ContentKind::Text
                    | ContentKind::Activity
                    | ContentKind::Image
                    | ContentKind::Music
                    | ContentKind::Video
                    | ContentKind::Doc
                    | ContentKind::File
                    | ContentKind::MediaBundle
                    | ContentKind::Graph
                    | ContentKind::ScriptRequest
            )
        ) {
            return None;
        }
        let known = self.devices.get(&message.device?).copied()?;
        let signature = fixed::<64>(&message.signature.as_ref()?.0)?;
        let header = message.header()?;
        let body = message
            .body
            .as_ref()
            .map(|body| body.0.clone())
            .unwrap_or_default();
        verify_message(&header, &body, &signature, &known.public).ok()?;
        let opened = if header.encrypted {
            let plaintext = self
                .device
                .as_ref()?
                .open(&header, &body, &signature, &known.public)
                .ok()?;
            content_of(&plaintext, message.content_kind)
        } else {
            content_of(&body, message.content_kind)
        };
        let mut fields: Vec<&str> = Vec::new();
        if message.content_kind == Some(ContentKind::ScriptRequest) {
            fields.push(&opened.script_request.as_ref()?.title.0);
        } else if let Some(text) = &opened.text {
            fields.push(&text.0);
        }
        if let Some(graph) = &opened.graph
            && let Some(title) = graph.title()
        {
            fields.push(title);
        }
        for file in &opened.files {
            if file.kind == ContentKind::Voice {
                continue;
            }
            fields.push(&file.name);
            for extra in [&file.description, &file.title, &file.artist]
                .into_iter()
                .flatten()
            {
                fields.push(extra);
            }
        }
        let (before, matched, after) = fields
            .iter()
            .find_map(|field| found_in(field, &scan.needle))?;
        Some(Hit {
            chat: message.chat,
            seq: shown,
            account: Some(known.account),
            mine: self.account == Some(known.account),
            saved_at: message.server_saved_at.unwrap_or(0),
            before: Secret(before),
            matched: Secret(matched),
            after: Secret(after),
        })
    }

    /// Fetches the chat's device list, unless one is already coming. It decides every message
    /// waiting for a device so far.
    fn devices_of(&mut self, chat: Ulid) {
        let state = self.chat(chat);
        if state.fetching_devices {
            return;
        }
        state.fetching_devices = true;
        let judged = state.unknown.len();
        self.get(
            format!("/api/v1/chats/{chat}/devices"),
            Asked::ChatDevices { chat, judged },
        );
    }

    /// An answer, or an edit of one when `target` is set, once it follows its question.
    fn answer(
        &mut self,
        chat: Ulid,
        target: Option<Pointer>,
        question: &Question,
        answer: &Answer,
    ) {
        if let Err(error) = question.check_answer(answer) {
            return self.error("bad_answer", &error.to_string());
        }
        let fields = match serde_json::to_string(answer) {
            Ok(fields) => fields,
            Err(_) => return self.error("internal", "Could not write the answer"),
        };
        let (kind, content_kind) = match target {
            Some(_) => (Kind::Edit, None),
            None => (Kind::Content, Some(ContentKind::Answer)),
        };
        self.push_content(
            chat,
            kind,
            target,
            Content {
                content_kind,
                fields: Some(Secret(fields)),
                answer: Some(answer.clone()),
                ..Content::default()
            },
        );
    }

    fn push_content(&mut self, chat: Ulid, kind: Kind, target: Option<Pointer>, content: Content) {
        if self.device.is_none() {
            return self.error("no_device", "This client has no device");
        }
        if let Some(local) = self.building_outbox
            && let Some(entry) = self.outbox(local)
        {
            return self.send_content(
                local,
                chat,
                kind,
                entry.payload.pointer_seq.or({
                    match target {
                        Some(Pointer::Seq(seq)) => Some(seq),
                        _ => None,
                    }
                }),
                content,
            );
        }
        let queue_target = match target {
            Some(Pointer::Seq(seq)) => Target::Seq(seq),
            Some(Pointer::Local(local)) => Target::Pending(local),
            Some(Pointer::Queued(_)) => {
                return self.error(
                    "bad_dependency",
                    "A queued target needs a durable submission",
                );
            }
            None => Target::None,
        };
        let Content {
            content_kind,
            text,
            files,
            remove,
            call,
            fields,
            handles,
            sticker,
            emoji,
            answer,
            ack,
            topic,
            thread_seq,
        } = content;
        let item = Item::Content {
            chat,
            kind,
            content_kind,
            text: text.clone(),
            files,
            remove,
            call,
            fields,
            topic,
            thread_seq,
        };
        let local = self.queue.push(Level::Content, item, queue_target);
        self.event(Event::Pending {
            chat,
            local,
            kind,
            target,
            content_kind,
            text,
            handles,
            sticker,
            emoji,
            answer,
            ack,
            topic,
            thread: thread_seq,
        });
    }

    // ---------------------------------------------------------------------------------------------
    // Files
    // ---------------------------------------------------------------------------------------------

    fn file_request(&mut self, request: FileStoreRequest, waiting: FileStoreWait) {
        let Some(store) = self.storage.as_mut() else {
            return;
        };
        let id = self.next_id;
        self.next_id += 1;
        store.file_waiting.insert(id, waiting);
        self.out.push(Output::FileStore {
            id,
            request: Box::new(request),
        });
    }

    fn transfer_request(
        &mut self,
        method: &str,
        path: String,
        body: Option<Secret>,
        bytes: Option<Vec<u8>>,
        waiting: TransferHttp,
    ) {
        let Some(store) = self.storage.as_mut() else {
            return;
        };
        let id = self.next_id;
        self.next_id += 1;
        let raw = matches!(waiting, TransferHttp::Download { .. });
        store.transfer_http.insert(id, waiting);
        let bearer = self.bearer();
        let output = match (raw, bytes) {
            (_, Some(bytes)) => Output::PutChunk {
                id,
                method: method.to_string(),
                path,
                bearer,
                bytes,
            },
            (true, None) => Output::GetChunk { id, path, bearer },
            (false, None) => Output::Request {
                id,
                method: method.to_string(),
                path,
                bearer,
                body,
            },
        };
        self.out.push(output);
    }

    fn take_transfer_http(&mut self, id: u64) -> Option<TransferHttp> {
        self.storage.as_mut()?.transfer_http.remove(&id)
    }

    fn pump_file_queues(&mut self) {
        let Some(store) = self.storage.as_ref() else {
            return;
        };
        if store.status == StorageStatus::Closed {
            if store.clear_files
                && store.file_waiting.is_empty()
                && store.cleanup_retry_at.is_none_or(|at| at <= self.now)
            {
                self.file_request(FileStoreRequest::Clear, FileStoreWait::Clear);
            }
            return;
        }
        if store.status != StorageStatus::Ready
            || store.write_paused
            || self.dirty
            || !self.saving.is_empty()
            || self.device.is_none()
        {
            return;
        }
        self.pump_file_cleanup();
        self.pump_sent_originals();
        if !self.session_lost {
            self.pump_upload();
        }
        if self.transfer_connected() {
            self.pump_downloads();
        }
    }

    fn transfer_connected(&self) -> bool {
        self.socket == Socket::Up
            && !self.session_lost
            && self
                .storage
                .as_ref()
                .is_some_and(|store| store.outbox_synced)
    }

    fn pump_upload(&mut self) {
        let Some(store) = self.storage.as_ref() else {
            return;
        };
        let online = self.transfer_connected();
        if store.active_upload.is_none() {
            let batch_of = |entry: &OutboxEntry| match &entry.payload.intent {
                OutboxIntent::User { command, .. } => match command.as_ref() {
                    Command::SendAttachments { batch, .. } => *batch,
                    _ => None,
                },
                _ => None,
            };
            let next = store
                .outbox
                .iter()
                .filter_map(|(&local, entry)| {
                    let payload = &entry.payload;
                    let batch_blocked = batch_of(entry).is_some_and(|batch| {
                        store.outbox.values().any(|earlier| {
                            earlier.record.order < entry.record.order
                                && batch_of(earlier) == Some(batch)
                                && !earlier.payload.uploads_ready
                                && !earlier.record.completed
                        })
                    });
                    let staging_only = !online || !payload.pending.is_empty() || batch_blocked;
                    let ready = match payload.status {
                        OutboxStatus::Queued => true,
                        OutboxStatus::Retrying { at, .. } => at <= self.now,
                        _ => false,
                    };
                    let needs_preparation = payload.uploads.iter().any(|file| {
                        if file.info.size < file::COPY_BELOW {
                            !file.staged
                        } else {
                            file.digests.is_empty()
                        }
                    });
                    if entry.inserting
                        || !ready
                        || payload.uploads.is_empty()
                        || payload.uploads_ready
                        || payload.signed.is_some()
                        || (staging_only && !needs_preparation)
                        || store
                            .file_waiting
                            .values()
                            .any(|wait| wait.upload() == Some(local))
                    {
                        return None;
                    }
                    Some((entry.record.order, local, staging_only))
                })
                .min();
            let Some((_, local, staging_only)) = next else {
                return;
            };
            if let Some(store) = self.storage.as_mut() {
                store.active_upload = Some(ActiveUpload {
                    local,
                    index: 0,
                    phase: UploadPhase::Prepare,
                    verifying: Vec::new(),
                    staging_only,
                });
            }
        }
        self.upload_step();
    }

    fn active_upload(&self, local: u64) -> Option<&ActiveUpload> {
        self.storage
            .as_ref()?
            .active_upload
            .as_ref()
            .filter(|active| active.local == local)
    }

    fn upload_file(&self, local: u64) -> Option<(&UploadFile, &AttachmentSource)> {
        let index = self.active_upload(local)?.index;
        let payload = &self.outbox(local)?.payload;
        let OutboxIntent::User { command, .. } = &payload.intent else {
            return None;
        };
        let Command::SendAttachments { files, .. } = command.as_ref() else {
            return None;
        };
        Some((payload.uploads.get(index)?, files.get(index)?))
    }

    fn upload_step(&mut self) {
        while let Some(active) = self
            .storage
            .as_ref()
            .and_then(|store| store.active_upload.as_ref())
        {
            let local = active.local;
            let Some((file, source)) = self.upload_file(local) else {
                let staging_only = active.staging_only;
                if let Some(store) = self.storage.as_mut() {
                    store.active_upload = None;
                    if !staging_only && let Some(entry) = store.outbox.get_mut(&local) {
                        entry.payload.uploads_ready = true;
                        store.outbox_changes.insert(local, false);
                        self.dirty = true;
                    }
                }
                if staging_only {
                    return self.pump_upload();
                }
                self.set_outbox_status(local, OutboxStatus::Queued);
                return;
            };
            let job = file.job;
            let size = file.info.size;
            match active.phase {
                UploadPhase::Prepare if size < file::COPY_BELOW && !file.staged => {
                    let source = source.source.clone();
                    self.upload_phase(local, UploadPhase::Wait);
                    return self.file_request(
                        FileStoreRequest::Stage { job, source, size },
                        FileStoreWait::Stage(local),
                    );
                }
                UploadPhase::Prepare
                    if file.digests.is_empty()
                        && (!active.staging_only || size >= file::COPY_BELOW) =>
                {
                    return self.read_upload(local, active.verifying.len() as u64, true);
                }
                UploadPhase::Prepare | UploadPhase::Check if active.staging_only => {
                    self.next_upload_file(local);
                }
                UploadPhase::VerifyExpired => {
                    return self.read_upload(local, active.verifying.len() as u64, true);
                }
                UploadPhase::Prepare | UploadPhase::Check => {
                    let id = file.info.id;
                    let (method, path, body, request) = if id == Ulid::ZERO {
                        let Some(chat) = self.outbox(local).and_then(|entry| entry.record.chat)
                        else {
                            return;
                        };
                        let Some(size) = file::checked_sealed_size(size) else {
                            return self.pause_upload(local, "bad_files");
                        };
                        let body = CreateFileBody {
                            file: file.allocation,
                            kind: file.info.kind,
                            size,
                            chunks: file.info.chunks,
                            encrypted: None,
                        };
                        let Ok(body) = serde_json::to_string(&body) else {
                            return self.pause_upload(local, "bad_files");
                        };
                        (
                            "POST",
                            format!("/api/v1/chats/{chat}/files"),
                            Some(Secret(body)),
                            UploadHttp::Create,
                        )
                    } else {
                        (
                            "GET",
                            format!("/api/v1/files/{id}"),
                            None,
                            UploadHttp::Status,
                        )
                    };
                    self.upload_phase(local, UploadPhase::Wait);
                    return self.transfer_request(
                        method,
                        path,
                        body,
                        None,
                        TransferHttp::Upload { local, request },
                    );
                }
                UploadPhase::Send if file.received < file.info.chunks => {
                    return self.read_upload(local, file.received, false);
                }
                UploadPhase::Send => self.next_upload_file(local),
                UploadPhase::Wait => return,
            }
        }
    }

    fn upload_phase(&mut self, local: u64, phase: UploadPhase) {
        if let Some(active) = self
            .storage
            .as_mut()
            .and_then(|store| store.active_upload.as_mut())
            && active.local == local
        {
            active.phase = phase;
        }
    }

    fn next_upload_file(&mut self, local: u64) {
        if let Some(active) = self
            .storage
            .as_mut()
            .and_then(|store| store.active_upload.as_mut())
            && active.local == local
        {
            active.index += 1;
            active.phase = UploadPhase::Prepare;
            active.verifying.clear();
        }
    }

    fn read_upload(&mut self, local: u64, n: u64, preparing: bool) {
        let Some((file, source)) = self.upload_file(local) else {
            return;
        };
        let request = FileStoreRequest::Read {
            job: file.job,
            source: (!file.staged).then(|| source.source.clone()),
            offset: n * file::CHUNK,
            length: file::chunk_plain(file.info.size, n),
            size: file.info.size,
        };
        self.upload_phase(local, UploadPhase::Wait);
        self.file_request(
            request,
            FileStoreWait::UploadRead {
                local,
                n,
                preparing,
            },
        );
    }

    fn change_upload(&mut self, local: u64, change: impl FnOnce(&mut UploadFile)) {
        let Some(index) = self.active_upload(local).map(|active| active.index) else {
            return;
        };
        if let Some(store) = self.storage.as_mut()
            && let Some(entry) = store.outbox.get_mut(&local)
            && let Some(file) = entry.payload.uploads.get_mut(index)
        {
            change(file);
            store.outbox_changes.insert(local, false);
            self.dirty = true;
        }
    }

    fn upload_bytes_read(&mut self, local: u64, n: u64, preparing: bool, bytes: &[u8]) {
        let Some((file, _)) = self.upload_file(local) else {
            return;
        };
        let total = file.info.chunks;
        if bytes.len() as u64 != file::chunk_plain(file.info.size, n) {
            return self.pause_upload(local, StorageError::SourceChanged.code());
        }
        let digest = file::chunk_digest(bytes);
        if preparing {
            let expired = file.info.id != Ulid::ZERO;
            if !file.digests.is_empty() && file.digests.get(n as usize) != Some(&digest) {
                return self.pause_upload(local, StorageError::SourceChanged.code());
            }
            let Some(active) = self
                .storage
                .as_mut()
                .and_then(|store| store.active_upload.as_mut())
            else {
                return;
            };
            active.verifying.push(digest);
            if n + 1 == total {
                let digests = std::mem::take(&mut active.verifying);
                if expired {
                    let Ok(key) = file::new_key() else {
                        return self.pause_upload(local, "seal_failed");
                    };
                    let Ok(allocation) = Ulid::new() else {
                        return self.pause_upload(local, "internal");
                    };
                    self.change_upload(local, |file| {
                        file.allocation = allocation;
                        file.info.id = Ulid::ZERO;
                        file.info.key = Bytes(key.to_vec());
                        file.received = 0;
                    });
                } else {
                    self.change_upload(local, |file| file.digests = digests);
                }
                self.upload_phase(local, UploadPhase::Check);
            } else {
                self.upload_phase(
                    local,
                    if expired {
                        UploadPhase::VerifyExpired
                    } else {
                        UploadPhase::Prepare
                    },
                );
            }
            return;
        }
        if file.digests.get(n as usize) != Some(&digest) {
            return self.pause_upload(local, StorageError::SourceChanged.code());
        }
        let Ok(sealed) = file::seal_chunk(&file.info.key.0, n, n + 1 == total, bytes) else {
            return self.pause_upload(local, "seal_failed");
        };
        let path = format!("/api/v1/files/{}/chunks/{n}", file.info.id);
        self.transfer_request(
            "PUT",
            path,
            None,
            Some(sealed),
            TransferHttp::Upload {
                local,
                request: UploadHttp::Put(n),
            },
        );
    }

    fn stop_active_upload(&mut self, local: u64) {
        if let Some(store) = self.storage.as_mut()
            && store
                .active_upload
                .as_ref()
                .is_some_and(|active| active.local == local)
        {
            store.active_upload = None;
        }
    }

    fn pause_upload(&mut self, local: u64, code: &str) {
        self.stop_active_upload(local);
        self.set_outbox_status(
            local,
            OutboxStatus::AttachmentPaused {
                code: code.to_string(),
            },
        );
    }

    fn upload_retry_later(&mut self, local: u64, code: &str) {
        self.stop_active_upload(local);
        if let Some(store) = self.storage.as_mut()
            && let Some(entry) = store.outbox.get_mut(&local)
        {
            let at = backoff(self.now, entry.payload.retry);
            entry.payload.retry = entry.payload.retry.saturating_add(1);
            self.set_outbox_status(
                local,
                OutboxStatus::Retrying {
                    at,
                    code: code.to_string(),
                },
            );
        }
    }

    fn transfer_replied(&mut self, transfer: TransferHttp, status: u16, body: &str) {
        let TransferHttp::Upload { local, request } = transfer else {
            return;
        };
        let Some((file, _)) = self.upload_file(local) else {
            return;
        };
        let code = transfer_code(status, body);
        match status {
            401 => return self.session_gone(),
            _ if code == "device_ended" => return self.ended(),
            0 | 429 | 500..=599 => return self.upload_retry_later(local, &code),
            404 if code == "no_such_file" => {
                if matches!(request, UploadHttp::Create) {
                    self.change_upload(local, |file| file.info.id = file.allocation);
                }
                self.upload_phase(local, UploadPhase::VerifyExpired);
                return;
            }
            409 if matches!(request, UploadHttp::Put(_)) && code == "chunk_out_of_order" => {
                return self.upload_retry_later(local, &code);
            }
            200..=299 => {}
            _ => return self.pause_upload(local, &code),
        }
        if matches!(request, UploadHttp::Create) {
            let Ok(Wrapped {
                data: FileReply { file: id },
            }) = serde_json::from_str::<Wrapped<FileReply>>(body)
            else {
                return self.pause_upload(local, "bad_reply");
            };
            if id != file.allocation {
                return self.pause_upload(local, "bad_reply");
            }
            self.change_upload(local, |file| {
                file.info.id = id;
                file.received = 0;
            });
        } else {
            let Ok(Wrapped { data: info }) = serde_json::from_str::<Wrapped<FileStatusReply>>(body)
            else {
                return self.upload_retry_later(local, "bad_reply");
            };
            if Some(info.size) != file::checked_sealed_size(file.info.size)
                || info.chunks != file.info.chunks
                || info.received > info.chunks
                || matches!(request, UploadHttp::Put(n) if info.received <= n)
            {
                return self.pause_upload(local, "bad_file");
            }
            self.change_upload(local, |file| file.received = info.received);
        }
        self.upload_phase(local, UploadPhase::Send);
    }

    fn upload_finished_events(&mut self, local: u64) {
        let Some(entry) = self.outbox(local) else {
            return;
        };
        let status = match &entry.payload.status {
            OutboxStatus::Discarded => TransferStatus::Removed,
            OutboxStatus::AttachmentPaused { code } | OutboxStatus::Failed { code } => {
                TransferStatus::Failed { code: code.clone() }
            }
            OutboxStatus::Retrying { at, code } => TransferStatus::Retrying {
                at: *at,
                code: code.clone(),
            },
            _ => TransferStatus::Active,
        };
        let events: Vec<_> = entry
            .payload
            .uploads
            .iter()
            .map(|file| Event::FileJob {
                job: file.job,
                action: Some(entry.record.id),
                attachment: None,
                done: file.received,
                total: file.info.chunks,
                status: status.clone(),
            })
            .collect();
        for event in events {
            self.event(event);
        }
    }

    fn retry_file(&mut self, job: Ulid) {
        let Some(store) = self.storage.as_mut() else {
            return;
        };
        if let Some(file) = store.downloads.get_mut(&job)
            && matches!(
                file.status,
                TransferStatus::Paused { .. }
                    | TransferStatus::Failed { .. }
                    | TransferStatus::Available
            )
        {
            if file.status == TransferStatus::Available {
                file.written.clear();
            }
            file.status = TransferStatus::Queued;
            file.retry = 0;
            store.download_changes.insert(job);
            self.dirty = true;
            return;
        }
        let upload = store.outbox.iter().find_map(|(&local, entry)| {
            (matches!(entry.payload.status, OutboxStatus::AttachmentPaused { .. })
                && (entry.record.id == job
                    || entry.payload.uploads.iter().any(|file| file.job == job)))
            .then_some(local)
        });
        if let Some(local) = upload {
            self.set_outbox_status(local, OutboxStatus::Queued);
        }
    }

    fn discard_upload(&mut self, id: Ulid) {
        if let Some(local) = self.outbox_local(id)
            && self.outbox(local).is_some_and(|entry| {
                matches!(entry.payload.status, OutboxStatus::AttachmentPaused { .. })
            })
        {
            self.set_outbox_status(local, OutboxStatus::Discarded);
        }
    }

    fn request_download(&mut self, attachment: Attachment) {
        let Some(store) = self.storage.as_ref() else {
            return self.download_error(attachment, "storage_unavailable");
        };
        if store.waiting.values().any(
            |wait| matches!(wait, EventStoreWait::Attachment(existing) if *existing == attachment),
        ) {
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.read_store(
            id,
            EventStoreRequest::ReadAttachment {
                chat: attachment.chat,
                seq: attachment.seq,
            },
            EventStoreWait::Attachment(attachment),
        );
    }

    fn download_error(&mut self, attachment: Attachment, code: &str) {
        self.event(Event::FileJob {
            job: Ulid::ZERO,
            action: None,
            attachment: Some(attachment),
            done: 0,
            total: 0,
            status: TransferStatus::Failed {
                code: code.to_string(),
            },
        });
    }

    fn download_from_archive(&mut self, attachment: Attachment, rows: ArchiveRows) {
        let Some(root) = rows.message_list.first().filter(|row| {
            row.chat == attachment.chat
                && row.seq == attachment.seq
                && row.kind == Some(Kind::Content)
        }) else {
            return self.download_error(attachment, "no_such_file");
        };
        let topic = root.topic;
        let Some(store) = self.storage.as_ref() else {
            return;
        };
        if !self.chat_cache.iter().any(|item| item.chat == root.chat)
            || self.chats.get(&root.chat).is_some_and(|state| {
                topic.is_some_and(|topic| state.hidden_topics.contains(&topic))
            })
            || store.consumed.values().any(|(_, rows)| {
                rows.message_list.iter().any(|row| {
                    row.chat == root.chat
                        && ((row.seq == root.seq && row.kind.is_none())
                            || (row.pointer_seq == Some(root.seq)
                                && store.verified_deletes.contains(&(row.chat, row.seq))))
                })
            })
        {
            return self.download_error(attachment, "no_such_file");
        }
        let latest = rows
            .message_list
            .iter()
            .rev()
            .find(|row| {
                row.chat == root.chat
                    && row.kind == Some(Kind::Edit)
                    && row.pointer_seq == Some(root.seq)
                    && row.seq > root.seq
            })
            .unwrap_or(root);
        let Some(info) = self
            .open_copy(latest)
            .filter(|shown| shown.problem.is_none())
            .and_then(|shown| {
                shown
                    .files
                    .into_iter()
                    .find(|file| file.id == attachment.file)
            })
            .filter(|file| file.chunks == file::chunks_for(file.size) && file.key.0.len() == 16)
        else {
            return self.download_error(attachment, "no_such_file");
        };
        if let Some((&job, file)) = store
            .downloads
            .iter()
            .find(|(_, file)| file.attachment == attachment)
        {
            if file.status == TransferStatus::Removed
                || file.info.key != info.key
                || file.info.size != info.size
                || file.info.chunks != info.chunks
            {
                return self.download_error(attachment, "no_such_file");
            }
            if !store.download_changes.contains(&job)
                && self.saving.values().all(|save| {
                    !matches!(save,
                    Saving::State { downloads, .. } if downloads.iter().any(|event|
                        matches!(event, Event::FileJob { job: id, .. } if *id == job)))
                })
            {
                let event = file.event(job);
                self.event(event);
            }
            return;
        }
        let Some(order) = store.order.checked_add(1) else {
            return self.storage_failed(StorageError::Corrupt);
        };
        let job = reference();
        if job == Ulid::ZERO || store.downloads.contains_key(&job) {
            return self.download_error(attachment, "conflicting_id");
        }
        if let Some(store) = self.storage.as_mut() {
            store.order = order;
            store.downloads.insert(
                job,
                DownloadPayload {
                    order,
                    attachment,
                    topic,
                    info,
                    written: std::collections::BTreeSet::new(),
                    status: TransferStatus::Queued,
                    retry: 0,
                    reuse_upload: false,
                },
            );
            store.download_changes.insert(job);
            self.dirty = true;
        }
    }

    fn pump_sent_originals(&mut self) {
        let Some(store) = self.storage.as_ref() else {
            return;
        };
        let next = store.downloads.iter().find(|&(job, file)| {
            file.reuse_upload
                && (file.status == TransferStatus::Queued
                    || matches!(file.status, TransferStatus::Retrying { at, .. } if at <= self.now))
                && !store
                    .file_waiting
                    .values()
                    .any(|wait| wait.file() == Some(*job))
        });
        if let Some((&job, file)) = next {
            self.file_request(
                FileStoreRequest::Promote {
                    job,
                    size: file.info.size,
                },
                FileStoreWait::Promote(job),
            );
        }
    }

    fn pump_downloads(&mut self) {
        let Some(store) = self.storage.as_ref() else {
            return;
        };
        let budget = store.limits.total_chunks.get();
        let mut occupied = store
            .download_chunks
            .values()
            .map(HashSet::len)
            .sum::<usize>();
        let mut active: Vec<_> = store
            .downloads
            .iter()
            .filter(|&(job, file)| {
                file.status == TransferStatus::Active
                    || store.download_chunks.contains_key(job)
                    || store
                        .file_waiting
                        .values()
                        .any(|wait| matches!(wait, FileStoreWait::Finalize(id) if id == job))
            })
            .map(|(&job, file)| (file.order, job))
            .collect();
        let mut waiting: Vec<_> = store
            .downloads
            .iter()
            .filter(|(_, file)| {
                !file.reuse_upload
                    && match file.status {
                        TransferStatus::Queued => true,
                        TransferStatus::Retrying { at, .. } => at <= self.now,
                        _ => false,
                    }
            })
            .map(|(&job, file)| (file.order, job))
            .collect();
        waiting.sort_unstable();
        let spare = store.limits.files.get().saturating_sub(active.len());
        for (_, job) in waiting.into_iter().take(spare) {
            self.change_download(job, |file| file.status = TransferStatus::Active);
        }
        active.sort_unstable();
        for (_, job) in active {
            let Some(store) = self.storage.as_ref() else {
                return;
            };
            let Some(file) = store.downloads.get(&job) else {
                continue;
            };
            if file.status != TransferStatus::Active {
                continue;
            }
            if file.written.len() as u64 == file.info.chunks {
                if !store
                    .file_waiting
                    .values()
                    .any(|wait| matches!(wait, FileStoreWait::Finalize(id) if *id == job))
                {
                    let size = file.info.size;
                    self.file_request(
                        FileStoreRequest::Finalize { job, size },
                        FileStoreWait::Finalize(job),
                    );
                }
                continue;
            }
            let limit = if file.info.size > file::PARALLEL_ABOVE {
                store.limits.chunks_per_large_file.get()
            } else {
                1
            };
            let in_flight = store.download_chunks.get(&job);
            let count = limit
                .saturating_sub(in_flight.map_or(0, HashSet::len))
                .min(budget.saturating_sub(occupied));
            let missing: Vec<_> = (0..file.info.chunks)
                .filter(|n| {
                    !file.written.contains(n) && !in_flight.is_some_and(|chunks| chunks.contains(n))
                })
                .take(count)
                .collect();
            let id = file.info.id;
            for n in missing {
                if let Some(store) = self.storage.as_mut() {
                    store.download_chunks.entry(job).or_default().insert(n);
                }
                self.transfer_request(
                    "GET",
                    format!("/api/v1/files/{id}/chunks/{n}"),
                    None,
                    None,
                    TransferHttp::Download { job, n },
                );
                occupied += 1;
            }
        }
    }

    fn change_download(&mut self, job: Ulid, change: impl FnOnce(&mut DownloadPayload)) {
        if let Some(store) = self.storage.as_mut()
            && let Some(file) = store.downloads.get_mut(&job)
            && file.status != TransferStatus::Removed
        {
            change(file);
            store.download_changes.insert(job);
            self.dirty = true;
        }
    }

    fn release_download_chunk(&mut self, job: Ulid, n: u64) {
        if let Some(store) = self.storage.as_mut()
            && let Some(chunks) = store.download_chunks.get_mut(&job)
        {
            chunks.remove(&n);
            if chunks.is_empty() {
                store.download_chunks.remove(&job);
            }
        }
    }

    fn transfer_fetched(&mut self, transfer: TransferHttp, status: u16, bytes: &[u8]) {
        let TransferHttp::Download { job, n } = transfer else {
            return;
        };
        let Some(file) = self
            .storage
            .as_ref()
            .and_then(|store| store.downloads.get(&job))
        else {
            return;
        };
        if file.status == TransferStatus::Removed {
            return self.release_download_chunk(job, n);
        }
        if !(200..300).contains(&status) {
            self.release_download_chunk(job, n);
            let code = transfer_code(status, std::str::from_utf8(bytes).unwrap_or_default());
            match status {
                401 => self.session_gone(),
                _ if code == "device_ended" => self.ended(),
                0 | 429 | 500..=599 => self.download_retry_later(job, &code),
                _ => {
                    self.change_download(job, |file| file.status = TransferStatus::Failed { code })
                }
            }
            return;
        }
        let chunk = file::open_chunk(&file.info.key.0, n, n + 1 == file.info.chunks, bytes);
        let length = file::chunk_plain(file.info.size, n);
        if let Ok(plain) = chunk
            && plain.len() as u64 == length
        {
            return self.file_request(
                FileStoreRequest::Write {
                    job,
                    offset: n * file::CHUNK,
                    bytes: Bytes(plain.to_vec()),
                },
                FileStoreWait::DownloadWrite { job, n },
            );
        }
        self.release_download_chunk(job, n);
        self.change_download(job, |file| {
            file.status = TransferStatus::Failed {
                code: "bad_file".to_string(),
            }
        });
    }

    fn download_retry_later(&mut self, job: Ulid, code: &str) {
        let now = self.now;
        self.change_download(job, |file| {
            if file.status == TransferStatus::Active {
                let at = backoff(now, file.retry);
                file.retry = file.retry.saturating_add(1);
                file.status = TransferStatus::Retrying {
                    at,
                    code: code.to_string(),
                };
            }
        });
    }

    fn cancel_downloads(&mut self, matches: impl Fn(&DownloadPayload) -> bool) {
        if let Some(store) = self.storage.as_mut() {
            for (&job, file) in &mut store.downloads {
                if file.status != TransferStatus::Removed && matches(file) {
                    file.status = TransferStatus::Removed;
                    store.download_changes.insert(job);
                    store.file_cleanup.insert(job);
                    self.dirty = true;
                }
            }
        }
    }

    fn pump_file_cleanup(&mut self) {
        let Some(store) = self.storage.as_ref() else {
            return;
        };
        if store.cleanup_retry_at.is_some_and(|at| self.now < at) {
            return;
        }
        let job = store.file_cleanup.iter().copied().find(|job| {
            !store
                .file_waiting
                .values()
                .any(|wait| wait.file() == Some(*job))
        });
        if let Some(job) = job {
            self.file_request(FileStoreRequest::Remove { job }, FileStoreWait::Remove(job));
        }
    }

    fn file_store_result(&mut self, id: u64, result: FileStoreResult) {
        let Some(store) = self.storage.as_mut() else {
            return;
        };
        let Some(wait) = store.file_waiting.remove(&id) else {
            return;
        };
        let error = match (&wait, result) {
            (
                FileStoreWait::UploadRead {
                    local,
                    n,
                    preparing,
                },
                FileStoreResult::Read { bytes },
            ) => {
                let bytes = zeroize::Zeroizing::new(bytes.0);
                return self.upload_bytes_read(*local, *n, *preparing, &bytes);
            }
            (FileStoreWait::UploadRead { .. }, FileStoreResult::Done)
            | (_, FileStoreResult::Read { .. }) => Some(StorageError::Corrupt),
            (_, FileStoreResult::Done) => None,
            (_, FileStoreResult::Failed { error }) => Some(error),
        };
        match wait {
            FileStoreWait::Clear => {
                if let Some(store) = self.storage.as_mut() {
                    store.clear_files = error.is_some();
                    store.cleanup_retry_at = error.map(|_| backoff(self.now, 0));
                }
                if let Some(error) = error {
                    self.event(Event::StorageFailed { error });
                } else {
                    self.write_store(EventWriteFor::Clear, EventStoreRequest::Clear);
                }
            }
            _ if store.status == StorageStatus::Closed => {}
            FileStoreWait::Remove(job) => {
                if let Some(error) = error {
                    store.cleanup_retry_at = Some(backoff(self.now, 0));
                    self.event(Event::StorageFailed { error });
                    return;
                }
                store.cleanup_retry_at = None;
                store.file_cleanup.remove(&job);
                if store.downloads.contains_key(&job) {
                    store.download_remove.push(job);
                }
                self.dirty = true;
            }
            FileStoreWait::Stage(local) | FileStoreWait::UploadRead { local, .. } => {
                if self.active_upload(local).is_none() {
                    return;
                }
                match error {
                    Some(error @ (StorageError::Busy | StorageError::Io)) => {
                        self.upload_retry_later(local, error.code());
                    }
                    Some(error) => self.pause_upload(local, error.code()),
                    None => {
                        self.change_upload(local, |file| file.staged = true);
                        self.upload_phase(local, UploadPhase::Prepare);
                    }
                }
            }
            FileStoreWait::DownloadWrite { job, n } => {
                self.release_download_chunk(job, n);
                if let Some(error) = error {
                    self.download_storage_failed(job, error);
                } else {
                    self.change_download(job, |file| {
                        file.written.insert(n);
                    });
                }
            }
            FileStoreWait::Promote(job) => {
                if let Some(error) = error {
                    if matches!(error, StorageError::SourceMissing | StorageError::Corrupt) {
                        // A missing staged original can still be fetched on the next tap.
                        self.change_download(job, |file| file.reuse_upload = false);
                    }
                    self.download_storage_failed(job, error);
                } else {
                    self.change_download(job, |file| {
                        file.reuse_upload = false;
                        file.written.extend(0..file.info.chunks);
                        file.status = TransferStatus::Available;
                    });
                }
            }
            FileStoreWait::Finalize(job) => {
                if let Some(error) = error {
                    self.download_storage_failed(job, error);
                } else {
                    self.change_download(job, |file| file.status = TransferStatus::Available);
                }
            }
        }
    }

    fn download_storage_failed(&mut self, job: Ulid, error: StorageError) {
        match error {
            StorageError::Busy | StorageError::Io => self.download_retry_later(job, error.code()),
            StorageError::Full => {
                self.change_download(job, |file| file.status = TransferStatus::Paused { error })
            }
            _ => self.change_download(job, |file| {
                file.status = TransferStatus::Failed {
                    code: error.code().to_string(),
                }
            }),
        }
    }

    fn suspend_file_network(&mut self) {
        if let Some(store) = self.storage.as_mut() {
            store.active_upload = None;
            let requests = std::mem::take(&mut store.transfer_http);
            for (_, request) in requests {
                if let TransferHttp::Download { job, n } = request
                    && let Some(chunks) = store.download_chunks.get_mut(&job)
                {
                    chunks.remove(&n);
                }
            }
            store.download_chunks.retain(|_, chunks| !chunks.is_empty());
            for entry in store.outbox.values_mut() {
                if entry.payload.signed.is_none() {
                    entry.payload.uploads_ready = false;
                }
            }
        }
    }

    /// One file, or a bundle of images and videos. Each file gets its own key, and goes up before
    /// the message joins the queue, so text sent meanwhile is not held behind it.
    fn send_files(
        &mut self,
        chat: Ulid,
        specs: Vec<FileSpec>,
        text: Option<Secret>,
        reply: Option<Pointer>,
        place: (Option<Ulid>, Option<u64>),
        retained: bool,
    ) {
        if self.device.is_none() {
            return self.error("no_device", "This client has no device");
        }
        let content_kind = match attachment_kind(specs.iter()) {
            Ok(kind) => kind,
            Err(message) => return self.error("bad_files", message),
        };
        let mut files = Vec::with_capacity(specs.len());
        for spec in specs {
            let info = match upload_info(&spec) {
                Ok(info) => info,
                Err(error) => return self.error("internal", &error.to_string()),
            };
            let Ok(allocation) = Ulid::new() else {
                return self.error("internal", "An upload ID could not be made");
            };
            files.push(UpFile {
                handle: spec.handle,
                allocation,
                info,
                next: 0,
            });
        }
        let upload = self.next_upload;
        self.next_upload += 1;
        self.tag_open(TagKey::Upload(upload));
        self.uploads.insert(
            upload,
            Upload {
                chat,
                content_kind,
                text,
                files,
                current: 0,
                reply,
                topic: place.0,
                thread_seq: place.1,
                retained,
                ready: false,
            },
        );
        self.continue_upload(upload);
    }

    fn resume_upload(&mut self, handle: u64, checkpoint: &[u8]) {
        let reopened = self
            .device
            .as_ref()
            .and_then(|device| {
                device
                    .attachment_checkpoint(true, handle, checkpoint, true)
                    .ok()
            })
            .and_then(|bytes| serde_json::from_slice::<Upload>(&bytes).ok());
        let Some(mut going) = reopened.filter(|going| {
            going
                .files
                .first()
                .is_some_and(|file| file.handle == handle)
        }) else {
            return self.event(Event::TransferFailed {
                handle,
                code: "bad_checkpoint".to_string(),
            });
        };
        going.retained = true;
        // Check every retained ID again, including earlier files of an album that may have expired.
        going.current = 0;
        let upload = self.next_upload;
        self.next_upload += 1;
        self.uploads.insert(upload, going);
        self.continue_upload(upload);
    }

    /// Checks a saved ID with the server or asks for a new ID for this file.
    fn continue_upload(&mut self, upload: u64) {
        let Some(going) = self.uploads.get(&upload) else {
            return;
        };
        let Some(current) = going.files.get(going.current) else {
            return;
        };
        if current.info.id.bytes() != &[0; 16] {
            let path = format!("/api/v1/files/{}", current.info.id);
            return self.get(path, Asked::UploadStatus { upload });
        }
        let body = CreateFileBody {
            file: current.allocation,
            kind: current.info.kind,
            size: file::sealed_size(current.info.size),
            chunks: current.info.chunks,
            encrypted: None,
        };
        let path = format!("/api/v1/chats/{}/files", going.chat);
        self.request("POST", path, Some(&body), Asked::CreateFile { upload });
    }

    fn file_created(&mut self, upload: u64, id: Ulid) {
        let Some(going) = self.uploads.get_mut(&upload) else {
            return;
        };
        let Some(current) = going.files.get_mut(going.current) else {
            return;
        };
        if id != current.allocation {
            return self.upload_stopped(upload, "bad_reply");
        }
        current.info.id = id;
        let (handle, total) = (current.handle, current.info.chunks);
        self.event(Event::Progress {
            handle,
            done: 0,
            total,
        });
        if self
            .uploads
            .get(&upload)
            .is_some_and(|going| going.retained)
        {
            self.checkpoint_upload(upload);
        } else {
            self.read_next(upload);
        }
    }

    fn checkpoint_upload(&mut self, upload: u64) {
        let Some(going) = self.uploads.get(&upload) else {
            return;
        };
        let Some(first) = going.files.first() else {
            return;
        };
        let handle = first.handle;
        let sealed = serde_json::to_vec(going).ok().and_then(|bytes| {
            let bytes = zeroize::Zeroizing::new(bytes);
            self.device
                .as_ref()?
                .attachment_checkpoint(true, handle, &bytes, false)
                .ok()
        });
        let Some(sealed) = sealed else {
            return self.upload_stopped(upload, "save_failed");
        };
        self.out.push(Output::SaveTransfer {
            id: upload,
            handle,
            upload: true,
            checkpoint: Bytes(sealed.to_vec()),
            files: going
                .files
                .iter()
                .map(|file| file.info.id)
                .filter(|id| id.bytes() != &[0; 16])
                .collect(),
        });
    }

    /// Asks the platform for the current file's next chunk.
    fn read_next(&mut self, upload: u64) {
        let Some(going) = self.uploads.get(&upload) else {
            return;
        };
        let Some(current) = going.files.get(going.current) else {
            return;
        };
        let n = current.next;
        self.out.push(Output::ReadChunk {
            handle: current.handle,
            n,
            offset: n * file::CHUNK,
            length: file::chunk_plain(current.info.size, n),
        });
    }

    /// The platform read a chunk: it is sealed and put.
    fn chunk_read(&mut self, handle: u64, n: u64, bytes: Vec<u8>) {
        let bytes = zeroize::Zeroizing::new(bytes);
        let mut found = None;
        for (upload, going) in &self.uploads {
            if let Some(current) = going.files.get(going.current)
                && current.handle == handle
                && current.next == n
            {
                found = Some(*upload);
            }
        }
        let Some(upload) = found else {
            return;
        };
        let Some(going) = self.uploads.get(&upload) else {
            return;
        };
        let Some(current) = going.files.get(going.current) else {
            return;
        };
        if bytes.len() as u64 != file::chunk_plain(current.info.size, n) {
            return self.upload_stopped(upload, "read_failed");
        }
        let last = n + 1 == current.info.chunks;
        let sealed = match file::seal_chunk(&current.info.key.0, n, last, &bytes) {
            Ok(sealed) => sealed,
            Err(_) => return self.upload_stopped(upload, "seal_failed"),
        };
        let path = format!("/api/v1/files/{}/chunks/{n}", current.info.id);
        self.issue(Request {
            method: "PUT".to_string(),
            path,
            body: None,
            bytes: Some(sealed),
            raw: false,
            asked: Asked::PutChunk { upload, n },
            attempt: 0,
        });
    }

    /// A chunk is up: the next one, the next file, or once all are up, the message.
    fn chunk_put(&mut self, upload: u64, n: u64) {
        let Some(going) = self.uploads.get_mut(&upload) else {
            return;
        };
        let Some(current) = going.files.get_mut(going.current) else {
            return;
        };
        current.next = n + 1;
        self.upload_progress(upload);
    }

    fn upload_progress(&mut self, upload: u64) {
        let Some(going) = self.uploads.get_mut(&upload) else {
            return;
        };
        let Some(current) = going.files.get(going.current) else {
            return;
        };
        let (handle, total, done) = (current.handle, current.info.chunks, current.next);
        if done < total {
            self.event(Event::Progress {
                handle,
                done,
                total,
            });
            return self.read_next(upload);
        }
        going.current += 1;
        let more = going.current < going.files.len();
        self.event(Event::Progress {
            handle,
            done,
            total,
        });
        if more {
            return self.continue_upload(upload);
        }
        if let Some(going) = self.uploads.get_mut(&upload)
            && going.retained
            && !going.ready
        {
            going.ready = true;
            return self.checkpoint_upload(upload);
        }
        self.send_uploaded(upload);
    }

    /// Restores the command's tag after chunk I/O, checkpoints or delayed retries.
    fn take_upload(&mut self, upload: u64) -> Option<Upload> {
        let going = self.uploads.remove(&upload)?;
        if let Some(tag) = self.untag(TagKey::Upload(upload)) {
            self.tagging = Some(tag);
        }
        Some(going)
    }

    fn send_uploaded(&mut self, upload: u64) {
        let Some(going) = self.take_upload(upload) else {
            return;
        };
        let handles = going.files.iter().map(|up| up.handle).collect();
        let files = going.files.into_iter().map(|up| up.info).collect();
        self.push_content(
            going.chat,
            Kind::Content,
            going.reply,
            Content {
                content_kind: Some(going.content_kind),
                text: going.text,
                files,
                remove: Vec::new(),
                call: None,
                fields: None,
                handles,
                topic: going.topic,
                thread_seq: going.thread_seq,
                ..Content::default()
            },
        );
    }

    /// An upload stopped for good: every file of its message is told, and the message is not sent.
    fn upload_stopped(&mut self, upload: u64, code: &str) {
        let Some(going) = self.take_upload(upload) else {
            return;
        };
        for up in going.files {
            self.event(Event::TransferFailed {
                handle: up.handle,
                code: code.to_string(),
            });
        }
    }

    fn download(&mut self, info: FileInfo, handle: u64, retained: bool, done: u64) {
        let total = info.chunks;
        let checkpoint = if retained && done == 0 {
            let sealed = serde_json::to_vec(&info).ok().and_then(|bytes| {
                let bytes = zeroize::Zeroizing::new(bytes);
                self.device
                    .as_ref()?
                    .attachment_checkpoint(false, handle, &bytes, false)
                    .ok()
            });
            let Some(sealed) = sealed else {
                return self.event(Event::TransferFailed {
                    handle,
                    code: "save_failed".to_string(),
                });
            };
            Some((info.id, Bytes(sealed.to_vec())))
        } else {
            None
        };
        self.downloads.insert(
            handle,
            Download {
                info,
                retained,
                next: done,
            },
        );
        self.event(Event::Progress {
            handle,
            done,
            total,
        });
        if let Some((file, checkpoint)) = checkpoint {
            self.out.push(Output::SaveTransfer {
                id: handle,
                handle,
                upload: false,
                checkpoint,
                files: vec![file],
            });
        } else {
            self.fetch(handle, done);
        }
    }

    fn fetch(&mut self, handle: u64, n: u64) {
        let Some(coming) = self.downloads.get(&handle) else {
            return;
        };
        let path = format!("/api/v1/files/{}/chunks/{n}", coming.info.id);
        self.issue(Request {
            method: "GET".to_string(),
            path,
            body: None,
            bytes: None,
            raw: true,
            asked: Asked::GetChunk { handle, n },
            attempt: 0,
        });
    }

    /// A chunk came down: it is opened, handed to the platform to write, and the next is fetched.
    fn chunk_got(&mut self, handle: u64, n: u64, sealed: &[u8]) {
        let Some(coming) = self.downloads.get(&handle) else {
            return;
        };
        let total = coming.info.chunks;
        let retained = coming.retained;
        let last = n + 1 == total;
        let plain = match file::open_chunk(&coming.info.key.0, n, last, sealed) {
            Ok(plain) => plain,
            Err(_) => return self.download_failed(handle, "bad_file"),
        };
        if plain.len() as u64 != file::chunk_plain(coming.info.size, n) {
            return self.download_failed(handle, "bad_file");
        }
        self.out.push(Output::WriteChunk {
            handle,
            n,
            offset: n * file::CHUNK,
            bytes: plain.to_vec(),
        });
        if !retained {
            self.chunk_written(handle, n);
        }
    }

    fn chunk_written(&mut self, handle: u64, n: u64) {
        let Some(coming) = self.downloads.get_mut(&handle) else {
            return;
        };
        let done = n + 1;
        coming.next = done;
        let total = coming.info.chunks;
        self.event(Event::Progress {
            handle,
            done,
            total,
        });
        if done == total {
            self.downloads.remove(&handle);
            return self.event(Event::Downloaded { handle });
        }
        self.fetch(handle, done);
    }

    fn download_failed(&mut self, handle: u64, code: &str) {
        if self.downloads.remove(&handle).is_some() {
            self.event(Event::TransferFailed {
                handle,
                code: code.to_string(),
            });
        }
    }

    fn fetched(&mut self, id: u64, status: u16, bytes: &[u8]) {
        let Some(request) = self.asked.get(&id) else {
            return;
        };
        if let Asked::GetChunk { handle, n } = request.asked
            && (200..300).contains(&status)
        {
            self.asked.remove(&id);
            return self.chunk_got(handle, n, bytes);
        }
        if let Asked::StickerImage { sticker } = request.asked {
            if (200..300).contains(&status) {
                self.asked.remove(&id);
                return self.event(Event::StickerImage {
                    sticker,
                    bytes: Bytes(bytes.to_vec()),
                });
            }
            // Removed from the server, so its messages show it as unavailable.
            if status == 404 {
                self.asked.remove(&id);
                return self.event(Event::StickerMissing { sticker });
            }
        }
        if let Asked::ChatPhotoGet { chat, topic, photo } = request.asked {
            if (200..300).contains(&status) {
                self.asked.remove(&id);
                self.photo_asked.remove(&photo);
                return self.chat_photo_got(chat, topic, photo, bytes);
            }
            // Replaced since, so the profile keeps its BlurHash.
            if status == 404 {
                self.asked.remove(&id);
                self.photo_asked.remove(&photo);
                return;
            }
        }
        if let Asked::Photo { account, photo } = request.asked {
            if (200..300).contains(&status) {
                self.asked.remove(&id);
                self.photo_asked.remove(&photo);
                return self.photo_got(account, photo, bytes);
            }
            // Removed by admin or replaced since, so the profile keeps its BlurHash.
            if status == 404 {
                self.asked.remove(&id);
                self.photo_asked.remove(&photo);
                return;
            }
        }
        self.replied(id, status, &String::from_utf8_lossy(bytes));
    }

    // ---------------------------------------------------------------------------------------------
    // Profiles
    // ---------------------------------------------------------------------------------------------

    fn ask_profile(&mut self, account: Ulid) {
        if self.profile_asked.insert(account) {
            self.get(
                format!("/api/v1/accounts/{account}/profile"),
                Asked::Profile { account },
            );
        }
    }

    /// Whether the server's `version` of a profile is newer than what this device holds. An account
    /// that never changed its profile has nothing beyond its names.
    fn profile_moved(&self, account: Ulid, version: u64) -> bool {
        match self.profiles.get(&account) {
            Some(state) => state.version != version,
            None => version > 0,
        }
    }

    /// Opens the profile keys a chat's entry carries, shares this account's own where the chat
    /// lacks it, and asks for every profile whose version moved.
    fn profile_pass(&mut self, chat: Ulid) {
        let Some(me) = self.account else {
            return;
        };
        // Joined by a Welcome before any list named it: the person a chat was started with, whose
        // own key nobody else could share.
        let Some(item) = self.chat_cache.iter().find(|item| item.chat == chat) else {
            return self.share_profile_key(chat, me);
        };
        let key_list = item.profile_key_list.clone();
        self.take_profile_keys(chat, me, key_list);
    }

    /// A `profile_keys` frame: keys just shared in a chat, kept in its cached entry so a reload
    /// has them, then opened.
    fn profile_keys_pushed(&mut self, chat: Ulid, key_list: Vec<ProfileKeyItem>) {
        let Some(me) = self.account else {
            return;
        };
        if let Some(item) = self.chat_cache.iter_mut().find(|item| item.chat == chat) {
            for entry in &key_list {
                match item
                    .profile_key_list
                    .iter_mut()
                    .find(|kept| kept.account == entry.account)
                {
                    Some(kept) => *kept = entry.clone(),
                    None => item.profile_key_list.push(entry.clone()),
                }
            }
            self.dirty = true;
        }
        // A commit's keys can come before the Welcome that lets this device open them.
        if self
            .device
            .as_ref()
            .is_none_or(|device| device.epoch(chat).is_err())
        {
            let waiting = self.profile_keys_waiting.entry(chat).or_default();
            waiting.retain(|kept| key_list.iter().all(|entry| entry.account != kept.account));
            waiting.extend(key_list);
            return;
        }
        self.take_profile_keys(chat, me, key_list);
    }

    fn take_profile_keys(&mut self, chat: Ulid, me: Ulid, key_list: Vec<ProfileKeyItem>) {
        for entry in key_list {
            let account = entry.account;
            if let (Some(epoch), Some(sealed)) = (entry.epoch, entry.sealed.as_ref())
                && let Some(device) = self.device.as_mut()
                && !device.has_profile_key(account)
                && device
                    .take_profile_key(chat, epoch, account, &sealed.0)
                    .is_ok()
            {
                self.dirty = true;
            }
            if account == me && entry.sealed.is_none() {
                self.share_profile_key(chat, me);
            }
            if self.profile_moved(account, entry.version) {
                self.ask_profile(account);
            } else if self
                .profiles
                .get(&account)
                .is_some_and(|state| state.body.is_none() && state.signed.is_some())
            {
                self.open_stored(account);
            }
        }
    }

    /// This account's profile key, for a chat that lacks it: the one its own chat was started with,
    /// and its self chat.
    fn share_profile_key(&mut self, chat: Ulid, me: Ulid) {
        let Some(device) = self.device.as_ref() else {
            return;
        };
        let Ok((epoch, sealed)) = device.share_profile_key(chat, me) else {
            return;
        };
        if !self.profile_shared.insert((chat, epoch)) {
            return;
        }
        let reference = reference();
        let frame = ClientFrame::ProfileKeys {
            reference,
            chat,
            epoch,
            profile_key_list: vec![ProfileKeyShare {
                account: me,
                sealed: Bytes(sealed),
            }],
        };
        // Offline: the next list after reconnecting still lacks it, and it goes then.
        if !self.ask(frame, reference, Waiting::Done) {
            self.profile_shared.remove(&(chat, epoch));
        }
    }

    fn profile_got(&mut self, reply: ProfileReply) {
        let ProfileReply {
            account,
            username,
            display_name,
            version,
            profile,
            photo,
        } = reply;
        self.names_changed(account, username.clone(), display_name.clone());
        self.profiles.insert(
            account,
            ProfileState {
                account,
                version,
                username,
                display_name,
                signed: profile,
                photo,
                body: None,
            },
        );
        self.dirty = true;
        self.open_stored(account);
    }

    /// Opens a kept sealed profile, if its key and its account's master key are here, then shows
    /// it. One that does not open shows names only.
    fn open_stored(&mut self, account: Ulid) {
        let Some(signed) = self
            .profiles
            .get(&account)
            .and_then(|state| state.signed.clone())
        else {
            return self.show_profile(account);
        };
        // Signed by one of its own devices, or, for an agent, by one of its owner's, chosen by the
        // author, so its owner edits it without its words.
        let owner = self.accounts.get(&account).and_then(|info| info.owner);
        let (Some(device_public), Some(stamp), Some(signature)) = (
            fixed::<32>(&signed.device_public.0),
            fixed::<64>(&signed.stamp.0),
            fixed::<64>(&signed.signature.0),
        ) else {
            return self.show_profile(account);
        };
        let mut opened = None;
        let mut missing = Vec::new();
        for signer in std::iter::once(account).chain(owner) {
            let master = self
                .accounts
                .get(&signer)
                .and_then(|info| info.master_public.as_ref())
                .and_then(|master| fixed::<32>(&master.0));
            let Some(master_public) = master else {
                missing.push(signer);
                continue;
            };
            let record = DeviceRecord {
                account: signer,
                device: signed.device,
                device_public,
                master_public,
                stamp,
            };
            let Some(device) = self.device.as_mut() else {
                return;
            };
            if let Ok(plaintext) =
                device.open_profile(account, &record, &signed.sealed.0, &signature)
            {
                opened = Some(plaintext);
                break;
            }
        }
        if opened.is_none() && !missing.is_empty() {
            for signer in missing {
                self.ask_account(signer);
            }
            return self.show_profile(account);
        }
        // Without its key, it opens once a `profile_keys` frame or a later list brings one.
        if let Some(plaintext) = opened
            && let Ok(body) = serde_json::from_slice::<ProfileBody>(&plaintext)
            && let Some(state) = self.profiles.get_mut(&account)
        {
            state.body = Some(body);
            state.signed = None;
            self.dirty = true;
        }
        self.show_profile(account);
    }

    fn show_profile(&mut self, account: Ulid) {
        let owner = self.accounts.get(&account).and_then(|info| info.owner);
        let profile = match self.profiles.get(&account) {
            Some(state) => {
                let body = state.body.clone().unwrap_or_default();
                ShownProfile {
                    account,
                    username: state.username.clone(),
                    display_name: state.display_name.clone(),
                    version: state.version,
                    bio: body.bio,
                    link_list: body.link_list,
                    photo: body
                        .photo
                        .filter(|photo| state.photo == Some(photo.id))
                        .map(|photo| ShownPhoto {
                            id: photo.id,
                            blurhash: photo.blurhash,
                        }),
                    agent: owner.is_some(),
                    owner,
                }
            }
            None => match self.accounts.get(&account) {
                Some(info) => ShownProfile {
                    account,
                    username: info.username.clone(),
                    display_name: info.display_name.clone(),
                    version: 0,
                    bio: None,
                    link_list: Vec::new(),
                    photo: None,
                    agent: owner.is_some(),
                    owner,
                },
                None => return,
            },
        };
        self.event(Event::Profile { profile });
    }

    /// An account's names from the server, wherever this device keeps them.
    fn names_changed(&mut self, account: Ulid, username: String, display_name: Option<String>) {
        if self.account == Some(account) {
            self.username = Some(username.clone());
        }
        if let Some(state) = self.profiles.get_mut(&account) {
            state.username = username.clone();
            state.display_name = display_name.clone();
        }
        let Some(info) = self.accounts.get_mut(&account) else {
            return;
        };
        if info.username == username && info.display_name == display_name {
            return;
        }
        info.username = username.clone();
        info.display_name = display_name.clone();
        self.dirty = true;
        self.event(Event::Account {
            account: AccountBrief {
                id: account,
                username,
                display_name,
            },
        });
    }

    /// What this account's profile, or its agent's, holds now, to change one part of it. Its photo
    /// stays only if the server still has it.
    fn profile_body(&mut self, me: Ulid) -> Option<ProfileBody> {
        let Some(state) = self.profiles.get(&me) else {
            self.ask_profile(me);
            self.error("profile_loading", "Your profile has not loaded yet");
            return None;
        };
        if state.signed.is_some() {
            self.error("profile_loading", "Your profile could not be opened");
            return None;
        }
        let mut body = state.body.clone().unwrap_or_default();
        if body
            .photo
            .as_ref()
            .is_some_and(|photo| state.photo != Some(photo.id))
        {
            body.photo = None;
        }
        Some(body)
    }

    fn put_profile(&mut self, me: Ulid, body: ProfileBody) {
        let Some(device) = self.device.as_ref() else {
            return self.error("no_device", "This client has no device");
        };
        let plaintext = match serde_json::to_vec(&body) {
            Ok(plaintext) => zeroize::Zeroizing::new(plaintext),
            Err(_) => return self.error("internal", "Could not write the profile"),
        };
        let (sealed, signature) = match device.seal_profile(me, &plaintext) {
            Ok(sealed) => sealed,
            Err(error) => return self.error("seal_failed", &error.to_string()),
        };
        let put = PutProfileBody {
            sealed: Some(Bytes(sealed)),
            signature: Some(Bytes(signature.to_vec())),
            photo: body.photo.as_ref().map(|photo| photo.id),
        };
        self.request(
            "PUT",
            format!("/api/v1/accounts/{me}/profile"),
            Some(&put),
            Asked::PutProfile {
                account: me,
                body: Box::new(body),
            },
        );
    }

    fn profile_saved(&mut self, me: Ulid, version: u64, body: ProfileBody) {
        let (username, display_name) = match self.accounts.get(&me) {
            Some(info) => (info.username.clone(), info.display_name.clone()),
            None => (self.username.clone().unwrap_or_default(), None),
        };
        let state = self.profiles.entry(me).or_insert(ProfileState {
            account: me,
            version,
            username,
            display_name,
            signed: None,
            photo: None,
            body: None,
        });
        state.version = version;
        state.signed = None;
        state.photo = body.photo.as_ref().map(|photo| photo.id);
        state.body = Some(body);
        self.dirty = true;
        self.show_profile(me);
        self.event(Event::ProfileSaved);
    }

    /// Seals the JPEG as one chunk under its own key and sends it up. The profile names it once
    /// the server has it.
    fn set_photo(&mut self, me: Ulid, jpeg: &[u8], thumbnail: &Thumbnail) {
        if jpeg.is_empty() || jpeg.len() as u64 > file::CHUNK {
            return self.error("file_too_large", "That photo is too large");
        }
        let blurhash = match file::blurhash_of(thumbnail.width, thumbnail.height, &thumbnail.rgba) {
            Ok(blurhash) => blurhash,
            Err(error) => return self.error("bad_files", &error.to_string()),
        };
        let key = match file::new_key() {
            Ok(key) => key,
            Err(error) => return self.error("internal", &error.to_string()),
        };
        let sealed = match file::seal_chunk(key.as_ref(), 0, true, jpeg) {
            Ok(sealed) => sealed,
            Err(error) => return self.error("internal", &error.to_string()),
        };
        self.issue(Request {
            method: "POST".to_string(),
            path: format!("/api/v1/accounts/{me}/photos"),
            body: None,
            bytes: Some(sealed),
            raw: false,
            asked: Asked::AddPhoto {
                account: me,
                key,
                size: jpeg.len() as u64,
                blurhash,
            },
            attempt: 0,
        });
    }

    fn ask_photo(&mut self, account: Ulid) {
        let Some(photo) = self.profiles.get(&account).and_then(|state| {
            state
                .body
                .as_ref()
                .and_then(|body| body.photo.as_ref())
                .filter(|photo| state.photo == Some(photo.id))
                .map(|photo| photo.id)
        }) else {
            return;
        };
        if !self.photo_asked.insert(photo) {
            return;
        }
        self.issue(Request {
            method: "GET".to_string(),
            path: format!("/api/v1/photos/{photo}"),
            body: None,
            bytes: None,
            raw: true,
            asked: Asked::Photo { account, photo },
            attempt: 0,
        });
    }

    fn photo_got(&mut self, account: Ulid, photo: Ulid, sealed: &[u8]) {
        let Some(named) = self
            .profiles
            .get(&account)
            .and_then(|state| state.body.as_ref())
            .and_then(|body| body.photo.clone())
            .filter(|named| named.id == photo)
        else {
            return;
        };
        match file::open_chunk(&named.key.0, 0, true, sealed) {
            Ok(jpeg) => self.event(Event::Photo {
                account,
                photo,
                bytes: Bytes(jpeg.to_vec()),
            }),
            Err(error) => self.error("bad_photo", &error.to_string()),
        }
    }

    // ---------------------------------------------------------------------------------------------
    // The socket
    // ---------------------------------------------------------------------------------------------

    /// This device's `presence`, its text sealed under the account's profile key. A text that cannot
    /// be sealed is left out, and the state still goes.
    fn send_presence(&mut self) {
        let mut text = None;
        if let (Some(plain), Some(device)) = (&self.presence_text, self.device.as_ref()) {
            match device.seal_presence_text(plain) {
                Ok(sealed) => text = Some(Bytes(sealed)),
                Err(error) => self.error("seal_failed", &error.to_string()),
            }
        }
        self.send(&ClientFrame::Presence {
            in_app: self.in_app,
            busy: self.agent_busy,
            trouble: self.trouble,
            text,
        });
    }

    /// Someone's presence, its text opened with their profile key. One that does not open is left
    /// out, as its key may not have come yet.
    fn presence_shown(&mut self, mut presence: PresenceItem) {
        let mut text = None;
        if let (Some(sealed), Some(device)) = (presence.text.take(), self.device.as_ref())
            && let Ok(plain) = device.open_presence_text(presence.account, &sealed.0)
            && let Ok(plain) = String::from_utf8(plain.to_vec())
        {
            text = Some(plain);
        }
        self.event(Event::Presence { presence, text });
    }

    fn connect(&mut self) {
        if matches!(
            self.agent_activation,
            Some(AgentActivation::Saving | AgentActivation::Proving)
        ) {
            return;
        }
        self.retry_at = None;
        self.socket = Socket::Connecting;
        let bearer = self.bearer();
        self.out.push(Output::Connect { bearer });
    }

    fn connected(&mut self) {
        self.socket = Socket::Up;
        self.retry = 0;
        self.retry_at = None;
        self.last_heard = self.now;
        self.ping_sent_at = None;
        self.event(Event::Online);
        // The first frame: until it, this device is not there to others.
        self.send_presence();
        self.ask_kv(self.kv_version);
        let body = KeyPackagesBody {
            body_list: Vec::new(),
        };
        self.request(
            "POST",
            "/api/v1/key_packages".to_string(),
            Some(&body),
            Asked::KeyPackageCount,
        );
        // What went out before the connection dropped is looked for before anything new goes, in
        // one `sync` from where it started when the oldest of it went.
        let mut since = self.since;
        let mut verify_list: Vec<Ulid> = Vec::new();
        for flight in self.in_flight.values() {
            since = match (since, flight.since) {
                (Some(since), Some(flight)) => Some(since.min(flight)),
                _ => None,
            };
            if !verify_list.contains(&flight.frame.chat) {
                verify_list.push(flight.frame.chat);
            }
        }
        for chat in verify_list {
            self.chat(chat).verify = true;
            self.verifying += 1;
        }
        self.sync_next.clear();
        // Before the `sync`, so the list it brings already holds this arrangement.
        self.send_folders();
        self.start_sync(None, since);
        let refresh: Vec<Ulid> = self
            .chats
            .iter()
            .filter_map(|(chat, state)| state.refresh_archive.then_some(*chat))
            .collect();
        for chat in refresh {
            self.start_sync(Some(chat), None);
        }
        let mut chat_list: Vec<Ulid> = self.chats.keys().copied().collect();
        chat_list.sort();
        for chat in chat_list {
            self.send_outs(chat);
            self.report(chat);
        }
    }

    fn closed(&mut self, code: u16, reason: &str) {
        let was_up = self.socket == Socket::Up;
        self.socket = Socket::Down;
        self.suspend_file_network();
        self.verifying = 0;
        self.ping = None;
        self.waiting.clear();
        self.outbox_reconciled.clear();
        self.outbox_passwords.clear();
        if let Some(storage) = self.storage.as_mut() {
            storage.outbox_synced = false;
        }
        // What tagged commands still waited for on this socket will never be answered: a message
        // waits on in the queue by its local id, and the rest is told it went offline.
        let lost: Vec<TagKey> = self
            .tag_keys
            .keys()
            .filter(|key| matches!(key, TagKey::Frame(_)))
            .copied()
            .collect();
        for key in lost {
            if let Some(tag) = self.untag(key)
                && let Some(state) = self.tagged.get_mut(&tag)
                && state.code.is_none()
                && !self.tag_keys.values().any(|other| *other == tag)
            {
                state.code = Some("offline".to_string());
            }
        }
        // A change whose answer never came goes again, under what was made since.
        self.kv_ready = false;
        if let Some(flight) = self.kv_flight.take() {
            self.kv_out = Some(match self.kv_out.take() {
                Some(out) => merge_change(Some(flight), out),
                None => flight,
            });
        }
        // A `sync` starts again on the next connection, so what it kept goes, and a page still being
        // kept asks for nothing more.
        self.sync_run = None;
        self.sync_next.clear();
        self.archive_sync_pending = false;
        self.sync_generation += 1;
        self.behind.clear();
        for state in self.chats.values_mut() {
            state.buffer.clear();
            state.repairing = false;
            state.repair_failed = false;
            state.verify = false;
            state.uploading = false;
            state.received.asked = false;
            state.seen.asked = false;
        }
        if was_up {
            self.event(Event::Offline);
        }
        if code == 4403 {
            match reason {
                "device_ended" => return self.ended(),
                "device_limit" => {
                    self.stopped = true;
                    self.limited = true;
                    return self.event(Event::DeviceLimit {
                        message: "This account has as many devices as it may".to_string(),
                    });
                }
                _ => return self.session_gone(),
            }
        }
        if self.stopped || self.device.is_none() {
            return;
        }
        self.retry_at = Some(backoff(self.now, self.retry));
        self.retry += 1;
    }

    /// The session is gone: nothing reconnects or retries until the person logs in again.
    fn session_gone(&mut self) {
        self.stopped = true;
        self.suspend_file_network();
        self.forget_token();
        self.later.clear();
        if self.socket != Socket::Down {
            self.socket = Socket::Down;
            self.out.push(Output::Disconnect);
        }
        if !self.session_lost {
            self.session_lost = true;
            // An agent has nobody to type a password: it logs in again with its token.
            match self.agent_token.clone() {
                Some(token) => self.log_in_agent(token),
                None => self.show_login(LoginReason::RejectedSession),
            }
        }
    }

    /// This device is gone: its keys are wiped, and it can never be used again.
    fn ended(&mut self) {
        self.stopped = true;
        self.forget_token();
        self.device = None;
        self.keys = None;
        self.dirty = false;
        self.queue = Queue::default();
        self.in_flight.clear();
        self.revocations.clear();
        self.rows_saving.clear();
        self.sync_run = None;
        self.sync_next.clear();
        self.archive_sync_pending = false;
        self.chats.clear();
        self.later.clear();
        for (upload, _) in std::mem::take(&mut self.uploads) {
            if let Some(tag) = self.untag(TagKey::Upload(upload))
                && let Some(state) = self.tagged.get_mut(&tag)
                && state.code.is_none()
            {
                state.code = Some("device_ended".to_string());
            }
        }
        self.downloads.clear();
        self.wipe();
        self.out.push(Output::Disconnect);
        self.socket = Socket::Down;
        self.event(Event::LoggedOut);
        self.public_features();
    }

    fn wipe(&mut self) {
        self.suspend_file_network();
        self.agent_activation = None;
        self.welcome_acks.clear();
        #[cfg(feature = "script")]
        {
            self.script_policies.clear();
            self.script_claims.clear();
            self.script_runs.clear();
            self.script_completions.clear();
            self.script_cleanup_pending = false;
        }
        if let Some(storage) = self.storage.as_mut() {
            storage.status = StorageStatus::Closed;
            storage.clear_files = true;
            storage.cleanup_retry_at = None;
            storage.downloads.clear();
            storage.file_cleanup.clear();
            storage.waiting.clear();
            storage.writes.clear();
            storage.inserting.clear();
            storage.ready.clear();
            storage.revoking.clear();
            storage.consumed.clear();
            storage.outbox.clear();
            storage.outbox_changes.clear();
            storage.submissions.clear();
            self.outbox_http.clear();
            self.outbox_passwords.clear();
            storage.write_paused = false;
            storage.retry_at = None;
            storage.attempts = 0;
            self.saving.clear();
        } else {
            self.out.push(Output::Wipe);
        }
    }

    /// A token that no longer logs in, so the platform drops what it kept.
    fn forget_token(&mut self) {
        if self.token.take().is_some() {
            self.event(Event::Token { token: None });
        }
    }

    /// The account screen is up, so ask what anyone can read before an account exists.
    fn show_login(&mut self, reason: LoginReason) {
        self.event(Event::NeedLogin { reason });
        self.public_features();
    }

    fn public_features(&mut self) {
        self.get("/api/v1/public/features".to_string(), Asked::Features);
    }

    /// Sends again what is due, retries the connection when due, and otherwise, after
    /// `ping_every` with nothing heard, sends a `ping`, giving the connection up if nothing comes
    /// back within `ping_timeout`.
    fn timer(&mut self) {
        self.woken_at = None;
        let now = self.now;
        let mut due = Vec::new();
        let mut index = 0;
        while index < self.later.len() {
            if self.later[index].0 <= now {
                due.push(self.later.remove(index).1);
            } else {
                index += 1;
            }
        }
        for request in due {
            self.issue(request);
        }
        let mut join_list = Vec::new();
        for (chat, state) in &mut self.chats {
            if let Some(at) = state.join_at
                && at <= now
            {
                state.join_at = None;
                join_list.push(*chat);
            }
        }
        join_list.sort();
        for chat in join_list {
            self.get(
                format!("/api/v1/chats/{chat}/group_info"),
                Asked::JoinInfo { chat },
            );
        }
        if let Some(at) = self.retry_at
            && now >= at
        {
            return self.connect();
        }
        if self.socket != Socket::Up {
            return;
        }
        let Some((_, every, timeout)) = self.ping else {
            return;
        };
        if let Some(sent_at) = self.ping_sent_at {
            if now >= sent_at + timeout {
                self.out.push(Output::Disconnect);
                self.closed(1006, "");
            }
            return;
        }
        if now >= self.last_heard + every {
            let reference = reference();
            self.ask(
                ClientFrame::Ping { reference },
                reference,
                Waiting::Transient,
            );
            self.ping_sent_at = Some(now);
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Saving
    // ---------------------------------------------------------------------------------------------

    fn loaded(
        &mut self,
        first: Option<Vec<u8>>,
        second: Option<Vec<u8>>,
        resume: bool,
        token: Option<Secret>,
        persisted: Option<LoadedStore>,
    ) {
        if self.auth == Auth::Token {
            self.token = token;
        }
        if first.is_none() && second.is_none() {
            if let Some(LoadedStore {
                last_order,
                inbox,
                outbox,
                downloads,
            }) = persisted
                && let Some(storage) = self.storage.as_mut()
            {
                if last_order != 0
                    || !inbox.is_empty()
                    || !outbox.is_empty()
                    || !downloads.is_empty()
                {
                    return self.storage_failed(StorageError::Corrupt);
                }
                storage.order = last_order;
                storage.status = StorageStatus::Ready;
            }
            return self.show_login(LoginReason::Initial);
        }
        let first = first.map(zeroize::Zeroizing::new);
        let second = second.map(zeroize::Zeroizing::new);
        match Device::import(
            first.as_ref().map(|bytes| bytes.as_slice()),
            second.as_ref().map(|bytes| bytes.as_slice()),
        ) {
            Ok(mut imported) => {
                if let Some(LoadedStore {
                    last_order,
                    inbox,
                    outbox,
                    downloads,
                }) = persisted
                    && let Some(storage) = self.storage.as_mut()
                {
                    if imported.device.record().account != storage.scope.account
                        || imported.fell_back
                    {
                        return self.storage_failed(StorageError::Corrupt);
                    }
                    let mut ids = HashSet::new();
                    let mut orders = HashSet::new();
                    let mut ready = Vec::with_capacity(inbox.len());
                    for record in inbox {
                        if record.order == 0
                            || record.order > last_order
                            || !ids.insert(record.id)
                            || !orders.insert(record.order)
                        {
                            return self.storage_failed(StorageError::Corrupt);
                        }
                        let Ok(plain) = imported.device.inbox_payload(
                            &storage.scope.hostname,
                            record.id,
                            &record.sealed.0,
                            true,
                        ) else {
                            return self.storage_failed(StorageError::Corrupt);
                        };
                        let Ok(payload) = serde_json::from_slice::<InboxPayload>(&plain) else {
                            return self.storage_failed(StorageError::Corrupt);
                        };
                        ready.push(InboxSave {
                            record,
                            payload,
                            page: None,
                        });
                    }
                    storage.order = last_order;
                    storage.ready = ready;
                    for record in outbox {
                        if record.completed
                            || record.order == 0
                            || record.order > last_order
                            || !ids.insert(record.id)
                            || !orders.insert(record.order)
                        {
                            return self.storage_failed(StorageError::Corrupt);
                        }
                        let Some(mut entry) =
                            OutboxEntry::open(&imported.device, &storage.scope.hostname, record)
                        else {
                            return self.storage_failed(StorageError::Corrupt);
                        };
                        let local = self.queue.reserve_id();
                        if let Some(attempt) = &entry.payload.signed {
                            if Some(attempt.frame.chat) != entry.action_chat()
                                || (attempt.frame.kind == Kind::Commit) != attempt.plan.is_some()
                            {
                                return self.storage_failed(StorageError::Corrupt);
                            }
                            self.waiting
                                .insert(attempt.frame.reference, attempt.waiting(local));
                            self.in_flight.insert(local, attempt.clone());
                        }
                        if entry.payload.signed.is_none() {
                            entry.payload.uploads_ready = false;
                        }
                        storage.outbox.insert(local, entry);
                    }
                    let mut attachments = HashSet::new();
                    for record in downloads {
                        let Ok(plain) = imported.device.download_payload(
                            &storage.scope.hostname,
                            record.id,
                            &record.sealed.0,
                            true,
                        ) else {
                            return self.storage_failed(StorageError::Corrupt);
                        };
                        let Ok(payload) = serde_json::from_slice::<DownloadPayload>(&plain) else {
                            return self.storage_failed(StorageError::Corrupt);
                        };
                        if record.order == 0
                            || record.order > last_order
                            || record.order != payload.order
                            || !ids.insert(record.id)
                            || !orders.insert(record.order)
                            || !attachments.insert(payload.attachment)
                            || payload.info.id != payload.attachment.file
                            || payload.info.chunks != file::chunks_for(payload.info.size)
                            || payload.written.iter().any(|n| *n >= payload.info.chunks)
                            || (payload.status == TransferStatus::Available
                                && payload.written.len() as u64 != payload.info.chunks)
                        {
                            return self.storage_failed(StorageError::Corrupt);
                        }
                        storage.downloads.insert(record.id, payload);
                    }
                    storage.status = StorageStatus::Ready;
                }
                match imported.device.drop_untracked_commits(|chat| {
                    self.in_flight
                        .values()
                        .any(|attempt| attempt.frame.chat == chat && attempt.plan.is_some())
                }) {
                    Ok(dropped) => self.dirty = dropped,
                    Err(error) => self.error("load_failed", &error.to_string()),
                }
                self.account = Some(imported.device.record().account);
                self.since = imported.device.since();
                self.device = Some(imported.device);
                let need_login = self.auth == Auth::Token && self.token.is_none();
                if self.storage.is_some() || !need_login {
                    self.unshelve();
                }
                let events: Vec<_> = self
                    .storage
                    .iter()
                    .flat_map(|storage| {
                        storage
                            .outbox
                            .values()
                            .map(OutboxEntry::event)
                            .chain(storage.downloads.iter().map(|(&job, file)| file.event(job)))
                    })
                    .collect();
                for event in events {
                    self.event(event);
                }
                if need_login {
                    return self.show_login(LoginReason::MissingSession);
                }
                if resume {
                    self.connect();
                }
            }
            Err(_) if self.storage.is_some() => self.storage_failed(StorageError::Corrupt),
            Err(error) => {
                self.error("load_failed", &error.to_string());
                self.show_login(LoginReason::Initial);
            }
        }
    }

    /// Shows what the last run knew, before any network: the person's name, the chat list with its
    /// previews, and the devices and names that open the archive's messages. The server's own list
    /// replaces it as soon as it answers. A shelf that cannot be read is ignored.
    fn unshelve(&mut self) {
        let Some(device) = self.device.as_ref() else {
            return;
        };
        let Ok(shelf) = serde_json::from_slice::<Shelf>(device.shelf()) else {
            return;
        };
        let (Some(me), Some(own)) = (
            self.account,
            self.device.as_ref().map(|d| d.record().device),
        ) else {
            return;
        };
        #[cfg(feature = "script")]
        {
            self.script_policies.extend(
                shelf
                    .script_policies
                    .into_iter()
                    .map(|(agent, policy)| ((me, agent), policy)),
            );
            self.script_claims.clear();
            if shelf.script_cleanup_pending {
                self.dirty = true;
            }
            self.script_completions = shelf
                .script_completions
                .into_iter()
                .map(|completion| ((completion.chat, completion.request), completion))
                .collect();
            self.script_runs = shelf
                .script_runs
                .into_iter()
                .filter_map(|journal| {
                    let key = journal.key();
                    let revision = journal.revision();
                    (key.device == own).then_some(((key.chat, key.request), (journal, revision)))
                })
                .collect();
        }
        for info in shelf.account_list {
            self.event(Event::Account {
                account: AccountBrief {
                    id: info.id,
                    username: info.username.clone(),
                    display_name: info.display_name.clone(),
                },
            });
            self.accounts.entry(info.id).or_insert(info);
        }
        for item in shelf.device_list {
            if let (Some(public), Some(master)) =
                (fixed::<32>(&item.public.0), fixed::<32>(&item.master.0))
            {
                self.devices.entry(item.device).or_insert(KnownDevice {
                    account: item.account,
                    public,
                    master,
                });
            }
        }
        if self.username.is_none()
            && let Some(username) = shelf.username
        {
            self.username = Some(username.clone());
            self.event(Event::SignedIn {
                account: me,
                username,
                device: Some(own),
            });
        }
        for state in shelf.profile_list {
            let account = state.account;
            self.profiles.entry(account).or_insert(state);
            self.show_profile(account);
        }
        self.chat_cache = shelf.chat_list.clone();
        self.folders = shelf.folders.clone();
        self.folders_out = shelf.folders_out.clone();
        self.show_folders();
        self.kv = shelf.kv.clone();
        self.kv_version = shelf.kv_version;
        self.kv_out = shelf.kv_out.clone();
        self.show_kv();
        self.own_requests = shelf
            .asked_list
            .iter()
            .map(|item| (item.chat, item.clone()))
            .collect();
        self.invitations = shelf
            .invitation_list
            .iter()
            .map(|item| (item.chat, item.clone()))
            .collect();
        if let Some(storage) = self.storage.as_mut() {
            storage.file_cleanup = shelf.file_cleanup;
        }
        self.profile_keys_waiting.extend(shelf.profile_keys_waiting);
        for (chat, refill) in shelf.archive_refresh {
            let state = self.chat(chat);
            state.refresh_archive = true;
            state.refill = refill;
        }
        for (chat, rows) in shelf.reopen_rows {
            self.chat(chat).reopen_rows = rows;
        }
        let mut shown = Vec::with_capacity(shelf.chat_list.len());
        let mut preview_list = Vec::new();
        let mut draft_list = Vec::new();
        // A group's or channel's opened profile is not kept, so the sealed one in the list is opened
        // again, and the platform gets its name after a restart as it did before.
        let mut profile_list = Vec::new();
        let mut setting_list = Vec::new();
        for (chat, received) in shelf.received {
            let state = self.chat(chat);
            state.known = Some(received);
            state.received.wanted = received;
            state.received_durable = received;
        }
        for mut item in shelf.chat_list {
            let state = self.chats.entry(item.chat).or_default();
            state.chat_type = Some(item.chat_type);
            if grouped(item.chat_type) {
                state.topics = Some(TopicsBody {
                    on: item.topics_on,
                    topic_list: item.topic_list.clone(),
                });
                if let Some(profile) = item.profile.clone() {
                    profile_list.push((item.chat, profile));
                }
                setting_list.push((item.chat, item.topic_setting_list.clone()));
            }
            let mut member_list = vec![me];
            for mark in &item.mark_list {
                if !member_list.contains(&mark.account) {
                    member_list.push(mark.account);
                }
            }
            if state.member_list.is_empty() || member_list.len() > 1 {
                state.member_list = member_list;
            }
            if let Some(message) = item.last_content.take()
                && self.storage.is_none()
            {
                preview_list.push(*message);
            }
            if self.storage.is_some()
                && let Some(draft) = item.draft.take()
            {
                draft_list.push((item.chat, draft));
            }
            shown.push(item);
        }
        if let Some(store) = self.storage.as_mut() {
            store.preview_list = Some(shown);
        } else {
            self.event(Event::Chats { chat_list: shown });
        }
        for (chat, draft) in draft_list {
            self.show_draft(chat, Some(draft));
        }
        for (chat, profile) in profile_list {
            self.chat_profile_in(chat, profile);
        }
        for (chat, list) in setting_list {
            self.topic_settings_in(chat, list);
        }
        let asked_list: Vec<RequestItem> = self.own_requests.values().cloned().collect();
        for request in asked_list {
            self.event(Event::Asked {
                chat: request.chat,
                name: request.name,
                state: request.state,
                at: request.at,
            });
        }
        let invitation_list: Vec<InvitationItem> = self.invitations.values().cloned().collect();
        for invitation in invitation_list {
            if invitation.accepted {
                continue;
            }
            self.know([invitation.inviter]);
            let invitation_shown = self.invitation_shown(&invitation);
            self.event(Event::Invitation {
                chat: invitation.chat,
                invitation: Some(invitation_shown),
            });
        }
        for message in preview_list {
            let chat = message.chat;
            self.open_list_with_problems(chat, vec![message], false, false, false, &HashMap::new());
        }
        self.read_previews();
    }

    fn preview_scope(&self, item: &ChatItem) -> Option<PreviewScope> {
        let state = self.chats.get(&item.chat)?;
        Some(PreviewScope {
            chat: item.chat,
            through_seq: state.received_durable,
            topic_list: state.topic_settings.keys().copied().collect(),
        })
    }

    fn read_previews(&mut self) {
        let Some(store) = self.storage.as_ref().filter(|store| {
            store.status == StorageStatus::Ready
                && !store
                    .waiting
                    .values()
                    .any(|wait| matches!(wait, EventStoreWait::Previews))
        }) else {
            return;
        };
        let Some(list) = store.preview_list.as_ref() else {
            return;
        };
        let chat_list = list
            .iter()
            .filter_map(|item| self.preview_scope(item))
            .collect();
        let id = self.next_id;
        self.next_id += 1;
        self.read_store(
            id,
            EventStoreRequest::ReadPreviews { chat_list },
            EventStoreWait::Previews,
        );
    }

    fn show_previews(&mut self, rows: ArchiveRows) {
        let Some(mut chat_list) = self
            .storage
            .as_mut()
            .and_then(|store| store.preview_list.take())
        else {
            return;
        };
        let mut by_chat: HashMap<Ulid, Vec<&MessageFrame>> = HashMap::new();
        for row in &rows.message_list {
            by_chat.entry(row.chat).or_default().push(row);
        }
        let problems: HashSet<_> = rows
            .message_problem_list
            .iter()
            .filter(|entry| entry.problem.is_some())
            .map(|entry| (entry.chat, entry.seq))
            .collect();
        let ends: HashMap<_, _> = rows
            .call_list
            .iter()
            .filter_map(|end| {
                (end.kind == CallEventKind::End)
                    .then_some(end.outcome)
                    .flatten()
                    .map(|outcome| ((end.chat, end.call_seq), (outcome, end.server_at)))
            })
            .collect();
        let mut preview_list = Vec::new();
        let listed: HashSet<_> = self.chat_cache.iter().map(|item| item.chat).collect();
        chat_list.retain(|item| listed.contains(&item.chat));
        for item in &mut chat_list {
            let Some(scope) = self.preview_scope(item) else {
                continue;
            };
            let mut archived = by_chat.remove(&item.chat).unwrap_or_default();
            archived.retain(|row| scope.includes(row));
            archived.sort_unstable_by_key(|row| std::cmp::Reverse(row.seq));
            let eligible = archived.iter().copied().filter(|row| {
                row.thread_seq.is_none()
                    && match row.kind {
                        Some(Kind::Content) => !matches!(
                            row.content_kind,
                            Some(
                                ContentKind::Ack
                                    | ContentKind::ScriptResult
                                    | ContentKind::ScriptCapability
                            )
                        ),
                        Some(Kind::Line | Kind::DeviceNotice) => true,
                        _ => false,
                    }
            });
            let last = eligible.clone().next();
            item.last_content_seq = last.map(|row| row.seq);
            item.last_at = eligible
                .filter(|row| row.content_kind != Some(ContentKind::Call))
                .find_map(|row| row.server_saved_at);
            let Some(row) = last else { continue };
            let content = if problems.contains(&(row.chat, row.seq)) {
                PreviewContent::Unreadable
            } else {
                let edited = archived.iter().copied().filter(|edit| {
                    edit.kind == Some(Kind::Edit)
                        && edit.pointer_seq == Some(row.seq)
                        && edit.seq > row.seq
                        && !problems.contains(&(edit.chat, edit.seq))
                });
                self.preview_content(row, edited, ends.get(&(row.chat, row.seq)).copied())
            };
            preview_list.push(ChatPreview {
                chat: row.chat,
                seq: row.seq,
                content,
            });
        }
        chat_list.sort_by_key(|item| std::cmp::Reverse(item.last_at));
        self.event(Event::ChatPreviews {
            chat_list,
            preview_list,
        });
    }

    fn preview_content<'a>(
        &mut self,
        row: &MessageFrame,
        mut edits: impl Iterator<Item = &'a MessageFrame>,
        end: Option<(CallOutcome, i64)>,
    ) -> PreviewContent {
        if let Some(device) = row.device
            && let Some(known) = self.devices.get(&device).copied()
        {
            match row.kind {
                Some(Kind::DeviceNotice) if self.notice_verified(row, device, known) => {
                    return PreviewContent::Notice { device };
                }
                Some(Kind::Line) => {
                    if let Some(body) = row
                        .body
                        .as_ref()
                        .and_then(|body| serde_json::from_slice::<LineBody>(&body.0).ok())
                    {
                        return PreviewContent::Line {
                            action: body.action,
                            account: known.account,
                            account_list: body.account_list,
                        };
                    }
                }
                Some(Kind::Content) => {
                    if let Some(mut message) =
                        self.open_copy(row).filter(|shown| shown.problem.is_none())
                    {
                        if let Some(edit) = edits.find_map(|edit| {
                            self.open_copy_as(edit, row.content_kind).filter(|shown| {
                                shown.problem.is_none() && shown.account == message.account
                            })
                        }) {
                            message = Shown {
                                seq: message.seq,
                                account: message.account,
                                device: message.device,
                                mine: message.mine,
                                saved_at: message.saved_at,
                                sent_at: message.sent_at,
                                content_kind: message.content_kind,
                                ai_generated: message.ai_generated,
                                topic: message.topic,
                                thread_seq: message.thread_seq,
                                ..edit
                            };
                        }
                        if let Some((outcome, at)) = end {
                            message.call_outcome = Some(outcome);
                            message.call_ended_at = Some(at);
                        }
                        return PreviewContent::Message {
                            message: Box::new(message),
                        };
                    }
                }
                _ => {}
            }
        }
        PreviewContent::Unreadable
    }

    fn saved(&mut self, id: u64) {
        match self.saving.remove(&id) {
            Some(Saving::Commit {
                chat,
                local,
                frame,
                plan,
            }) => {
                let reference = frame.reference;
                self.in_flight.insert(
                    local,
                    SignedAttempt {
                        frame: frame.clone(),
                        plan: Some(plan.clone()),
                        since: self.since,
                    },
                );
                self.ask(
                    ClientFrame::Send(frame),
                    reference,
                    Waiting::Commit { chat, local, plan },
                );
            }
            Some(Saving::State {
                agent_activation,
                received,
                welcomes,
                inbox_left,
                outbox,
                downloads,
                removed_downloads,
                #[cfg(feature = "script")]
                script_revisions,
                #[cfg(feature = "script")]
                script_cleanup_pending,
            }) => {
                #[cfg(feature = "script")]
                if script_cleanup_pending {
                    self.dirty = true;
                }
                #[cfg(feature = "script")]
                for (chat, request, revision) in script_revisions {
                    if let Some((_, saved)) = self.script_runs.get_mut(&(chat, request))
                        && *saved < revision
                    {
                        *saved = revision;
                        self.event(Event::ScriptRunSaved {
                            chat,
                            request,
                            revision,
                        });
                    }
                }
                if let Some(storage) = self.storage.as_mut() {
                    for (order, remaining) in inbox_left {
                        if remaining.is_empty() {
                            storage.consumed.remove(&order);
                        } else if let Some((_, rows)) = storage.consumed.get_mut(&order) {
                            *rows = ArchiveRows::messages(remaining);
                        }
                    }
                }
                self.save_failing = false;
                self.save_attempt = 0;
                self.save_at = None;
                if agent_activation
                    && matches!(self.agent_activation, Some(AgentActivation::Saving))
                    && let Some(token) = self.agent_token.clone()
                {
                    self.agent_activation = Some(AgentActivation::Proving);
                    self.token = None;
                    self.log_in_agent(token);
                }
                for welcome in welcomes {
                    if self.welcome_acks.contains(&welcome)
                        && self.send(&ClientFrame::WelcomeReceived { welcome })
                    {
                        self.welcome_acks.remove(&welcome);
                    }
                }
                for (chat, received) in received {
                    if let Some(state) = self.chats.get_mut(&chat)
                        && received > state.received_durable
                    {
                        state.received_durable = received;
                        self.report(chat);
                    }
                }
                for saved in outbox {
                    self.outbox_saved(saved);
                }
                if let Some(storage) = self.storage.as_mut() {
                    for job in removed_downloads {
                        storage.downloads.remove(&job);
                    }
                }
                for event in downloads {
                    if let Event::FileJob {
                        job, ref status, ..
                    } = event
                        && self
                            .storage
                            .as_ref()
                            .and_then(|store| store.downloads.get(&job))
                            .is_some_and(|file| file.status == *status)
                    {
                        self.event(event);
                    }
                }
                self.archive_synced();
            }
            None => {}
        }
    }

    fn outbox_saved(&mut self, saved: OutboxSaved) {
        let Some(entry) = self.outbox(saved.local) else {
            return;
        };
        if saved.status != entry.payload.status {
            return;
        }
        let event = entry.event();
        let completed = entry.record.completed;
        let attempt = if saved.launch {
            entry.payload.signed.clone()
        } else {
            None
        };
        let management = if saved.launch {
            entry.payload.management.front().cloned()
        } else {
            None
        };
        self.event(event);
        self.upload_finished_events(saved.local);
        if completed {
            if let Some(storage) = self.storage.as_mut() {
                storage.outbox.remove(&saved.local);
            }
        } else if let Some(attempt) = attempt {
            if self.socket == Socket::Up
                && self
                    .storage
                    .as_ref()
                    .is_some_and(|storage| storage.outbox_synced)
            {
                self.launch_signed(saved.local, attempt);
            } else {
                if attempt.plan.is_some()
                    && let Some(device) = self.device.as_mut()
                {
                    let _ = device.commit_rejected(attempt.frame.chat);
                }
                self.set_outbox_status(saved.local, OutboxStatus::Queued);
            }
        } else if let Some(attempt) = management {
            self.launch_management(saved.local, attempt);
        }
    }

    fn save_failed(&mut self, id: u64) {
        match self.saving.remove(&id) {
            Some(Saving::Commit { chat, local, .. }) => {
                if let Some(device) = self.device.as_mut() {
                    let _ = device.commit_rejected(chat);
                }
                self.commit_busy = false;
                self.dirty = true;
                self.commit_failed(chat, local, "save_failed");
                self.error(
                    "save_failed",
                    "Could not save this device's state, so a key change was not sent",
                );
            }
            Some(Saving::State {
                #[cfg(feature = "script")]
                script_cleanup_pending,
                ..
            }) => {
                #[cfg(feature = "script")]
                {
                    self.script_cleanup_pending |= script_cleanup_pending;
                }
                self.dirty = true;
                self.save_at = Some(backoff(self.now, self.save_attempt));
                self.save_attempt += 1;
                if !self.save_failing {
                    self.save_failing = true;
                    self.error("save_failed", "Could not save this device's state");
                }
            }
            None => {}
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Sending
    // ---------------------------------------------------------------------------------------------

    /// Hands the plans whose members' keys are known to the queue, and asks for those missing.
    fn run_plans(&mut self) {
        let mut ready = Vec::new();
        let mut missing = Vec::new();
        let mut devices_wanted = Vec::new();
        for (chat, state) in &mut self.chats {
            if state.plan_list.is_empty() {
                continue;
            }
            let mut all_known = true;
            let mut needed = state.member_list.clone();
            for plan in &state.plan_list {
                if let Plan::Add { added, .. } = plan {
                    for (account, _) in added {
                        needed.push(*account);
                    }
                }
            }
            // A group's or channel's members come from the server's device list.
            if state.chat_type.is_some_and(grouped) && !state.members_known {
                all_known = false;
                if !state.fetching_devices {
                    devices_wanted.push(*chat);
                }
            }
            for account in &needed {
                let known = match self.accounts.get(account) {
                    Some(info) => info.account_public.is_some(),
                    None => false,
                };
                if !known {
                    all_known = false;
                    missing.push(*account);
                }
            }
            if all_known {
                for plan in state.plan_list.drain(..) {
                    ready.push((*chat, plan));
                }
            }
        }
        if let Some(storage) = self.storage.as_ref() {
            for entry in storage.outbox.values() {
                let Some(chat) = entry.action_chat() else {
                    continue;
                };
                let Some(plan) = entry.payload.key_plan.as_ref() else {
                    continue;
                };
                if entry.payload.status != OutboxStatus::Queued {
                    continue;
                }
                let Some(state) = self.chats.get(&chat) else {
                    continue;
                };
                if state.chat_type.is_some_and(grouped)
                    && !state.members_known
                    && !state.fetching_devices
                {
                    devices_wanted.push(chat);
                }
                missing.extend(self.missing_plan_accounts(state, plan));
            }
        }
        for account in missing {
            self.ask_account(account);
        }
        for chat in devices_wanted {
            self.devices_of(chat);
        }
        for (chat, plan) in ready {
            match plan {
                Plan::Create { package_list } => self.create(chat, package_list),
                plan if self.storage.is_some() => {
                    let intent = OutboxIntent::Keys(plan);
                    if !self.storage.as_ref().is_some_and(|storage| {
                        storage.outbox.values().any(|entry| {
                            entry.record.chat == Some(chat)
                                && same_intent(&entry.payload.intent, &intent)
                                && !matches!(
                                    entry.payload.status,
                                    OutboxStatus::Failed { .. } | OutboxStatus::Succeeded { .. }
                                )
                        })
                    }) {
                        self.insert_outbox(
                            reference(),
                            Some(chat),
                            OutboxPriority::Keys,
                            intent,
                            ResolvedDependencies::default(),
                        );
                    }
                }
                plan => {
                    self.queue
                        .push(Level::Keys, Item::Commit { chat, plan }, Target::None);
                }
            }
        }
    }

    fn missing_plan_accounts(&self, state: &ChatState, plan: &Plan) -> Vec<Ulid> {
        let mut accounts = state.member_list.clone();
        if let Plan::Add { added, .. } = plan {
            accounts.extend(added.iter().map(|(account, _)| *account));
        }
        accounts.retain(|account| {
            self.accounts
                .get(account)
                .is_none_or(|info| info.account_public.is_none())
        });
        accounts
    }

    fn account_list(&self, chat: Ulid) -> Vec<AccountKey> {
        match self.chats.get(&chat) {
            Some(state) => self.account_keys(&state.member_list),
            None => Vec::new(),
        }
    }

    /// The keys of these accounts that are known.
    fn account_keys(&self, account_list: &[Ulid]) -> Vec<AccountKey> {
        let mut list = Vec::new();
        for account in account_list {
            if let Some(info) = self.accounts.get(account)
                && let Some(key) = account_key(info)
            {
                list.push(key);
            }
        }
        list
    }

    fn outbox(&self, local: u64) -> Option<&OutboxEntry> {
        self.storage.as_ref()?.outbox.get(&local)
    }

    fn outbox_local(&self, id: Ulid) -> Option<u64> {
        self.storage
            .as_ref()?
            .outbox
            .iter()
            .find_map(|(&local, entry)| (entry.record.id == id).then_some(local))
    }

    fn set_outbox_status(&mut self, local: u64, status: OutboxStatus) {
        let Some(storage) = self.storage.as_mut() else {
            return;
        };
        let Some(entry) = storage.outbox.get_mut(&local) else {
            return;
        };
        if entry.payload.status == status {
            return;
        }
        let id = entry.record.id;
        let chat = entry.record.chat;
        let succeeded = if let OutboxStatus::Succeeded { seq } = status {
            Some(seq)
        } else {
            None
        };
        let failed = matches!(
            status,
            OutboxStatus::Failed { .. } | OutboxStatus::Discarded
        );
        let allocated = succeeded.map(|_| entry.payload.allocated.clone());
        #[cfg(feature = "script")]
        if let Some(Some(seq)) = succeeded
            && let OutboxIntent::User { command, .. } = &entry.payload.intent
            && let Command::SendScriptResult { chat, result } = command.as_ref()
        {
            let key = (*chat, result.request);
            if self.script_runs.get(&key).is_some_and(|(journal, _)| {
                journal.key().result_id() == id
                    && journal.terminal_status() == Some(result.status.as_str())
            }) && let Some(device) = self.device.as_ref().map(Device::record)
            {
                self.script_claims.remove(&key);
                self.script_runs.remove(&key);
                self.script_cleanup_pending = true;
                self.script_completions.insert(
                    key,
                    crate::script::Completion {
                        chat: *chat,
                        request: result.request,
                        status: result.status.clone(),
                        result: seq,
                        device: device.device,
                    },
                );
            }
        }
        if succeeded.is_some() || status == OutboxStatus::Discarded {
            let topic = match &entry.payload.intent {
                OutboxIntent::User { command, .. } => match command.as_ref() {
                    Command::SendAttachments { topic, .. } => *topic,
                    _ => None,
                },
                _ => None,
            };
            for file in entry.payload.uploads.iter().filter(|file| file.staged) {
                if let (Some(Some(seq)), Some(chat), Some(order)) =
                    (succeeded, chat, storage.order.checked_add(1))
                {
                    let attachment = Attachment {
                        chat,
                        seq,
                        file: file.info.id,
                    };
                    if !storage.downloads.contains_key(&file.job)
                        && !storage
                            .downloads
                            .values()
                            .any(|item| item.attachment == attachment)
                    {
                        storage.order = order;
                        storage.downloads.insert(
                            file.job,
                            DownloadPayload {
                                order,
                                attachment,
                                topic,
                                info: file.info.clone(),
                                written: Default::default(),
                                status: TransferStatus::Queued,
                                retry: 0,
                                reuse_upload: true,
                            },
                        );
                        storage.download_changes.insert(file.job);
                        continue;
                    }
                }
                storage.file_cleanup.insert(file.job);
            }
        }
        if succeeded.is_some()
            || failed
            || matches!(
                status,
                OutboxStatus::Queued | OutboxStatus::Retrying { .. } | OutboxStatus::NeedsPassword
            )
        {
            entry.payload.signed = None;
            entry.payload.management.clear();
        }
        entry.payload.status = status;
        storage.outbox_changes.insert(local, false);
        self.dirty = true;
        if let Some(seq) = succeeded {
            for (&dependent, entry) in &mut storage.outbox {
                if !entry.payload.pending.contains(&id) {
                    continue;
                }
                entry.payload.pending.retain(|dependency| *dependency != id);
                if entry.record.chat == chat
                    && let Some(allocated) = allocated.as_ref()
                {
                    entry.payload.allocated.extend(allocated);
                }
                if let OutboxIntent::User { command, .. } = &entry.payload.intent
                    && message_intent(command).and_then(|(_, target)| target)
                        == Some(Pointer::Queued(id))
                {
                    entry.payload.pointer_seq = seq;
                    if seq.is_none() {
                        entry.payload.status = OutboxStatus::Failed {
                            code: "bad_dependency".to_string(),
                        };
                    }
                }
                storage.outbox_changes.insert(dependent, false);
            }
        } else if failed {
            let mut rejected = vec![id];
            while let Some(id) = rejected.pop() {
                for (&dependent, entry) in &mut storage.outbox {
                    if entry.payload.pending.contains(&id)
                        && !matches!(entry.payload.status, OutboxStatus::Failed { .. })
                    {
                        entry.payload.status = OutboxStatus::Failed {
                            code: "dependency_failed".to_string(),
                        };
                        rejected.push(entry.record.id);
                        storage.outbox_changes.insert(dependent, false);
                    }
                }
            }
        }
    }

    fn signed_attempt(&mut self, local: u64, attempt: SignedAttempt) {
        if let Some(storage) = self.storage.as_mut()
            && let Some(entry) = storage.outbox.get_mut(&local)
        {
            entry.payload.signed = Some(attempt);
            entry.payload.status = OutboxStatus::Attempting;
            storage.outbox_changes.insert(local, true);
            self.dirty = true;
            return;
        }
        self.launch_signed(local, attempt);
    }

    fn launch_signed(&mut self, local: u64, attempt: SignedAttempt) {
        let frame = attempt.frame.clone();
        let reference = frame.reference;
        let waiting = attempt.waiting(local);
        self.in_flight.insert(local, attempt);
        self.ask(ClientFrame::Send(frame), reference, waiting);
    }

    fn prepare_management(&mut self, local: u64, attempt: ManagementAttempt) {
        let Some(storage) = self.storage.as_mut() else {
            return;
        };
        let Some(entry) = storage.outbox.get_mut(&local) else {
            return;
        };
        entry.payload.management.push_back(attempt);
        entry.payload.status = OutboxStatus::Attempting;
        storage.outbox_changes.insert(local, true);
        self.dirty = true;
    }

    fn launch_management(&mut self, local: u64, attempt: ManagementAttempt) {
        if self.socket != Socket::Up {
            return self.set_outbox_status(local, OutboxStatus::OutcomeUnknown);
        }
        match attempt {
            ManagementAttempt::Frame {
                id, frame, waiting, ..
            } => {
                self.ask(*frame, id, waiting);
            }
            ManagementAttempt::Rest {
                id,
                request,
                password,
            } => {
                let Ok(mut request) = serde_json::from_str::<Request>(&request.0) else {
                    return self.storage_failed(StorageError::Corrupt);
                };
                if password {
                    let Some(job) = self.outbox(local).map(|entry| entry.record.id) else {
                        return;
                    };
                    let Some(secret) = self.outbox_passwords.remove(&job) else {
                        return self.set_outbox_status(local, OutboxStatus::NeedsPassword);
                    };
                    let Some(mut names) = request
                        .body
                        .as_ref()
                        .and_then(|body| serde_json::from_str::<NamesBody>(&body.0).ok())
                    else {
                        return self.storage_failed(StorageError::Corrupt);
                    };
                    names.password = Some(secret.0.clone());
                    let body = serde_json::to_string(&names);
                    names.password.zeroize();
                    let Ok(body) = body else {
                        return self.storage_failed(StorageError::Corrupt);
                    };
                    request.body = Some(Secret(body));
                }
                let receipt = self.issue_request(request);
                self.outbox_http.insert(receipt, (local, id));
            }
        }
    }

    fn finish_management(&mut self, local: u64) {
        let Some(storage) = self.storage.as_mut() else {
            return;
        };
        let Some(entry) = storage.outbox.get(&local) else {
            return;
        };
        if matches!(
            entry.payload.status,
            OutboxStatus::Failed { .. }
                | OutboxStatus::Retrying { .. }
                | OutboxStatus::WaitingForInvitation
                | OutboxStatus::OutcomeUnknown
                | OutboxStatus::NeedsPassword
        ) {
            return;
        }
        if !entry.payload.management.is_empty() {
            storage.outbox_changes.insert(local, true);
            self.dirty = true;
        } else if entry.payload.key_plan.is_some() || entry.payload.status == OutboxStatus::Queued {
            self.set_outbox_status(local, OutboxStatus::Queued);
        } else if entry.payload.signed.is_none() {
            self.set_outbox_status(local, OutboxStatus::Succeeded { seq: None });
        }
    }

    fn wait_for_outbox_evidence(&mut self, local: u64) {
        self.set_outbox_status(local, OutboxStatus::OutcomeUnknown);
        if let Some(storage) = self.storage.as_mut()
            && let Some(entry) = storage.outbox.get_mut(&local)
        {
            entry.payload.reconcile_at = Some(backoff(self.now, entry.payload.retry));
            entry.payload.retry = entry.payload.retry.saturating_add(1);
            storage.outbox_changes.insert(local, false);
            self.dirty = true;
        }
        self.start_sync(None, self.since);
    }

    fn retry_management(&mut self, local: u64, code: String, seconds: Option<u64>) {
        let Some(storage) = self.storage.as_mut() else {
            return;
        };
        let Some(entry) = storage.outbox.get_mut(&local) else {
            return;
        };
        let at = seconds.map_or_else(
            || backoff(self.now, entry.payload.retry),
            |seconds| {
                self.now
                    .saturating_add(i64::try_from(seconds.saturating_mul(1000)).unwrap_or(i64::MAX))
            },
        );
        entry.payload.retry = entry.payload.retry.saturating_add(1);
        entry.payload.status = OutboxStatus::Retrying { at, code };
        storage.outbox_changes.insert(local, false);
        self.dirty = true;
    }

    fn apply_outbox_rest(&mut self, job: Ulid, attempt: Ulid, status: u16, body: &str) {
        let Some(local) = self.outbox_local(job) else {
            return;
        };
        let Some(ManagementAttempt::Rest {
            id,
            request,
            password,
        }) = self
            .outbox(local)
            .and_then(|entry| entry.payload.management.front().cloned())
        else {
            return;
        };
        if id != attempt {
            return;
        }
        let Ok(request) = serde_json::from_str::<Request>(&request.0) else {
            return self.storage_failed(StorageError::Corrupt);
        };
        if status == 0 || status >= 500 {
            return self.wait_for_outbox_evidence(local);
        }
        if status == 401
            && matches!(
                request.asked,
                Asked::CreateChat { .. }
                    | Asked::DirectPackages { .. }
                    | Asked::PublishDirect { .. }
            )
        {
            self.retry_management(local, "session_rejected".to_string(), None);
            return self.session_gone();
        }
        if status == 429 {
            let code = serde_json::from_str::<RefusedReply>(body)
                .ok()
                .map_or_else(|| "http_429".to_string(), |refused| refused.code);
            return self.retry_management(local, code, None);
        }
        if (200..300).contains(&status) {
            let valid = match request.asked {
                Asked::CreateChat { .. } | Asked::PublishDirect { .. } => {
                    rest_reply_is::<ChatReply>(body)
                }
                Asked::PutProfile { .. } => rest_reply_is::<VersionReply>(body),
                Asked::AddPhoto { .. } => rest_reply_is::<PhotoReply>(body),
                Asked::ChatPhotoFile { .. } => rest_reply_is::<FileReply>(body),
                Asked::AddClaim { .. } | Asked::DirectPackages { .. } => {
                    rest_reply_is::<KeyPackageListReply>(body)
                }
                Asked::JoinInfo { .. } => rest_reply_is::<GroupInfoReply>(body),
                Asked::OutboxAgentTarget { .. } => rest_reply_is::<AgentListReply>(body),
                _ => rest_reply_is::<serde_json::Value>(body),
            };
            if !valid {
                return self.wait_for_outbox_evidence(local);
            }
        }
        if let Some(entry) = self
            .storage
            .as_mut()
            .and_then(|storage| storage.outbox.get_mut(&local))
        {
            entry.payload.management.pop_front();
            entry.payload.status = OutboxStatus::Attempting;
        }
        self.building_outbox = Some(local);
        if (200..300).contains(&status) {
            self.reply(request.asked, body);
        } else {
            let code = serde_json::from_str::<RefusedReply>(body)
                .ok()
                .map_or_else(|| format!("http_{status}"), |refused| refused.code);
            match (status, code.as_str(), &request.asked) {
                (401, "bad_password", Asked::Names) if password => {
                    self.set_outbox_status(local, OutboxStatus::NeedsPassword)
                }
                (401, _, _) => {
                    self.set_outbox_status(local, OutboxStatus::Queued);
                    self.session_gone();
                }
                (_, "device_ended", _) => self.ended(),
                (
                    _,
                    _,
                    Asked::CreateChat { .. }
                    | Asked::DirectPackages { .. }
                    | Asked::PublishDirect { .. },
                ) => {
                    self.rest_refused(request, status, &code, "Could not open the direct chat");
                }
                (_, "no_key_packages", Asked::AddClaim { .. })
                    if self
                        .outbox(local)
                        .is_some_and(|entry| entry.payload.chat_suggestion.is_some()) =>
                {
                    self.retry_management(local, code, None);
                }
                (_, "invite_needed", Asked::AddClaim { .. })
                    if self
                        .outbox(local)
                        .is_some_and(|entry| entry.payload.chat_suggestion.is_some()) =>
                {
                    self.advance_chat_suggestion(
                        local,
                        ChatSuggestionStep::AddMember,
                        ChatSuggestionStep::Invite,
                    );
                }
                (_, "invite_needed", Asked::AddClaim { chat, account, .. }) => {
                    if let Some(OutboxIntent::User { command, .. }) =
                        self.outbox(local).map(|entry| &entry.payload.intent)
                        && let Command::AddMembers {
                            note: Some(note), ..
                        } = command.as_ref()
                    {
                        self.invite_notes.insert((*chat, *account), note.clone());
                    }
                    self.rest_refused(
                        request,
                        status,
                        &code,
                        "This account requires an invitation",
                    );
                }
                _ => self.set_outbox_status(local, OutboxStatus::Failed { code }),
            }
        }
        self.building_outbox = None;
        self.finish_management(local);
    }

    fn frame_evidence(&self, frame: &ClientFrame) -> Option<serde_json::Value> {
        let cached = |chat| self.chat_cache.iter().find(|item| item.chat == chat);
        match frame {
            ClientFrame::Draft { chat, .. } => {
                let draft = cached(*chat)?.draft.as_ref().map(|draft| DraftBody {
                    epoch: draft.epoch,
                    body: draft.body.clone(),
                });
                serde_json::to_value(draft).ok()
            }
            ClientFrame::ChatOptions { chat, .. } => {
                serde_json::to_value(cached(*chat)?.options.clone().unwrap_or_default()).ok()
            }
            ClientFrame::Findable { chat, .. } => {
                let item = cached(*chat)?.findable.as_ref();
                serde_json::to_value(FindableBody {
                    findable: item.is_some(),
                    name: item.map(|item| item.name.clone()),
                    bio: item.and_then(|item| item.bio.clone()),
                })
                .ok()
            }
            ClientFrame::TopicOptions { chat, topic, .. } => {
                let item = cached(*chat)?
                    .topic_setting_list
                    .iter()
                    .find(|item| item.topic == *topic);
                serde_json::to_value(item.map(|item| item.options.clone()).unwrap_or_default()).ok()
            }
            ClientFrame::TopicRole {
                chat,
                topic,
                account,
                ..
            } => {
                let item = cached(*chat)?
                    .topic_setting_list
                    .iter()
                    .find(|item| item.topic == *topic);
                Some(serde_json::Value::Bool(
                    item.is_some_and(|item| item.mod_list.contains(account)),
                ))
            }
            ClientFrame::Topics { chat, .. } => {
                let item = cached(*chat)?;
                serde_json::to_value(TopicsBody {
                    on: item.topics_on,
                    topic_list: item.topic_list.clone(),
                })
                .ok()
            }
            _ => None,
        }
    }

    fn recover_outbox(&mut self) {
        let Some(storage) = self.storage.as_ref() else {
            return;
        };
        if !storage.outbox_synced
            || self.socket != Socket::Up
            || self.sync_run.is_some()
            || self.dirty
            || !self.saving.is_empty()
            || !storage.inserting.is_empty()
            || !storage.ready.is_empty()
        {
            return;
        }
        let recovery: Vec<_> = storage.outbox.iter().filter_map(|(&local, entry)| {
            let attempt = entry.payload.management.front()?;
            let id = attempt.id();
            (matches!(entry.payload.status, OutboxStatus::Attempting | OutboxStatus::OutcomeUnknown)
                && !self.waiting.contains_key(&id)
                && !self.outbox_http.values().any(|(_, running)| *running == id)
                && !self.outbox_reconciled.contains(&id)
                && entry.payload.reconcile_at.is_none_or(|at| self.now >= at)
                && (!matches!(attempt, ManagementAttempt::Frame { frame, .. } if matches!(**frame, ClientFrame::KvSet { .. })) || self.kv_ready)
            ).then(|| (local, attempt.clone()))
        }).collect();
        for (local, attempt) in recovery {
            let id = attempt.id();
            self.outbox_reconciled.insert(id);
            match attempt {
                ManagementAttempt::Frame { frame, base, .. } => {
                    self.recover_outbox_frame(local, id, *frame, base)
                }
                ManagementAttempt::Rest {
                    request, password, ..
                } => {
                    let Ok(request) = serde_json::from_str::<Request>(&request.0) else {
                        return self.storage_failed(StorageError::Corrupt);
                    };
                    self.recover_outbox_rest(local, id, &request, password);
                }
            }
        }
    }

    fn recover_outbox_frame(
        &mut self,
        local: u64,
        id: Ulid,
        mut frame: ClientFrame,
        base: Option<serde_json::Value>,
    ) {
        let current = self.frame_evidence(&frame);
        let decision = match &mut frame {
            ClientFrame::CreateGroup { .. }
            | ClientFrame::CreateDirect { .. }
            | ClientFrame::CreateTopic { .. }
            | ClientFrame::Seen { .. }
            | ClientFrame::FolderId { .. } => Recovery::Retry,
            ClientFrame::Invite { .. }
                if self.outbox(local).is_some_and(|entry| {
                    entry
                        .payload
                        .chat_suggestion
                        .is_some_and(|progress| progress.step == ChatSuggestionStep::Invite)
                }) =>
            {
                Recovery::Retry
            }
            ClientFrame::Draft { draft, .. } => {
                let wanted = serde_json::to_value(draft).ok();
                check_evidence(base, current, wanted)
            }
            ClientFrame::ChatFolders { folders, .. } => {
                if self.folders.as_ref() == Some(folders) {
                    Recovery::Confirmed
                } else {
                    let present = |chat| self.chat_cache.iter().any(|item| item.chat == chat);
                    for folder in &mut folders.folder_list {
                        if let Some(chats) = &mut folder.chat_list {
                            chats.retain(|chat| present(*chat));
                        }
                        folder.pin_list.retain(|chat| present(*chat));
                    }
                    Recovery::Retry
                }
            }
            ClientFrame::KvSet { change, .. } => {
                let matches = change.set.iter().all(|want| self.kv.contains(want))
                    && change
                        .remove
                        .iter()
                        .all(|key| self.kv.iter().all(|item| item.key != *key));
                if matches {
                    return self.apply_outbox_frame(
                        local,
                        ServerFrame::Kv {
                            reference: Some(id),
                            version: self.kv_version.unwrap_or(0),
                            kv_list: None,
                            from: None,
                            set: None,
                            remove: None,
                        },
                        false,
                    );
                }
                if self.kv_version == Some(change.version) {
                    Recovery::Retry
                } else {
                    Recovery::Failed("kv_stale")
                }
            }
            ClientFrame::ChatOptions { options, .. } => {
                check_changed_fields(base, current, options)
            }
            ClientFrame::TopicOptions { options, .. } => {
                check_changed_fields(base, current, options.as_mut())
            }
            ClientFrame::Findable { findable, .. } => check_changed_fields(base, current, findable),
            ClientFrame::Topics { topics, .. } => check_changed_fields(base, current, topics),
            ClientFrame::TopicRole { role, .. } => check_evidence(
                base,
                current,
                Some(serde_json::Value::Bool(*role == ChatRole::Moderator)),
            ),
            ClientFrame::JoinRequest { chat, note, .. } => {
                if self.own_requests.get(chat).is_some_and(|request| {
                    request.note == *note && request.state == RequestState::Waiting
                }) {
                    Recovery::Confirmed
                } else {
                    Recovery::Unknown
                }
            }
            ClientFrame::ChatRemovePair { chat_list, .. } => {
                if chat_list
                    .iter()
                    .all(|chat| !self.chat_cache.iter().any(|item| item.chat == *chat))
                {
                    Recovery::Confirmed
                } else {
                    Recovery::Retry
                }
            }
            ClientFrame::Leave { chat, .. }
                if !self.chat_cache.iter().any(|item| item.chat == *chat) =>
            {
                Recovery::Confirmed
            }
            ClientFrame::InviteAnswer {
                chat, accept: true, ..
            } if self.chat_cache.iter().any(|item| item.chat == *chat) => Recovery::Confirmed,
            ClientFrame::ChatRole { chat, .. } => {
                return self.get(
                    format!("/api/v1/chats/{chat}/members"),
                    Asked::OutboxProbe { local, attempt: id },
                );
            }
            ClientFrame::JoinDecline { chat, .. } => {
                return self.get(
                    format!("/api/v1/chats/{chat}/requests"),
                    Asked::OutboxProbe { local, attempt: id },
                );
            }
            ClientFrame::ChatProfile { chat, profile, .. } => {
                return self.recover_chat_profile(local, id, *chat, None, profile);
            }
            ClientFrame::TopicProfile {
                chat,
                topic,
                profile,
                ..
            } => {
                return self.recover_chat_profile(local, id, *chat, Some(*topic), profile);
            }
            _ => Recovery::Unknown,
        };
        if matches!(decision, Recovery::Retry) {
            self.replace_outbox_frame(local, frame);
        }
        self.apply_outbox_recovery(local, decision);
    }

    fn recover_chat_profile(
        &mut self,
        local: u64,
        id: Ulid,
        chat: Ulid,
        topic: Option<Ulid>,
        saved: &ChatProfileBody,
    ) {
        if self.synced_profile_attempt(chat, topic, saved) {
            return self.apply_outbox_frame(local, ServerFrame::Done { reference: id }, true);
        }
        let Some(opened) = self
            .device
            .as_ref()
            .and_then(|device| device.open_chat_profile(chat, topic, &saved.sealed.0).ok())
        else {
            return self.apply_outbox_recovery(local, Recovery::Unknown);
        };
        let command = self
            .outbox(local)
            .and_then(|entry| match &entry.payload.intent {
                OutboxIntent::User { command, .. } => Some(command.as_ref()),
                _ => None,
            });
        let photo_only = matches!(
            command,
            Some(Command::ChatPhoto { .. } | Command::TopicPhoto { .. })
        );
        let topics_only = matches!(command, Some(Command::Topics { .. }));
        if let Some(topic) = topic {
            let Ok(wanted) = serde_json::from_slice::<TopicProfilePlain>(&opened) else {
                return;
            };
            let mut current = self
                .chats
                .get(&chat)
                .and_then(|state| state.topic_profiles.get(&topic))
                .map(|(profile, _)| profile.clone())
                .unwrap_or_default();
            let previous = current.clone();
            if photo_only {
                current.photo = wanted.photo;
            } else if topics_only {
                current.name = wanted.name;
            } else {
                current.bio = wanted.bio;
                current.link_list = wanted.link_list;
                current.rules = wanted.rules;
            }
            if previous == current {
                return self.apply_outbox_recovery(local, Recovery::Confirmed);
            }
            self.replace_management(local);
            self.building_outbox = Some(local);
            self.send_topic_profile(chat, topic, current);
        } else {
            let Ok(wanted) = serde_json::from_slice::<ChatProfilePlain>(&opened) else {
                return;
            };
            let Some((mut current, _)) = self
                .chats
                .get(&chat)
                .and_then(|state| state.profile.clone())
            else {
                return self.apply_outbox_recovery(local, Recovery::Unknown);
            };
            let previous = current.clone();
            if photo_only {
                current.photo = wanted.photo;
            } else {
                current.name = wanted.name;
                current.bio = wanted.bio;
                current.link_list = wanted.link_list;
                current.rules = wanted.rules;
            }
            if previous == current {
                return self.apply_outbox_recovery(local, Recovery::Confirmed);
            }
            self.replace_management(local);
            self.building_outbox = Some(local);
            self.send_chat_profile(chat, current);
        }
        self.building_outbox = None;
    }

    fn synced_profile_attempt(
        &self,
        chat: Ulid,
        topic: Option<Ulid>,
        sent: &ChatProfileBody,
    ) -> bool {
        let Some(own) = self.device.as_ref().map(|device| device.record().device) else {
            return false;
        };
        let Some(item) = self.chat_cache.iter().find(|item| item.chat == chat) else {
            return false;
        };
        if let Some(topic) = topic {
            item.topic_setting_list
                .iter()
                .find(|item| item.topic == topic)
                .and_then(|item| item.profile.as_ref())
                .is_some_and(|profile| {
                    profile.device == own
                        && profile.signature == sent.signature
                        && profile.sealed == sent.sealed
                })
        } else {
            item.profile.as_ref().is_some_and(|profile| {
                profile.device == own
                    && profile.signature == sent.signature
                    && profile.sealed == sent.sealed
            })
        }
    }

    fn replace_management(&mut self, local: u64) {
        if let Some(entry) = self
            .storage
            .as_mut()
            .and_then(|store| store.outbox.get_mut(&local))
        {
            entry.payload.management.pop_front();
            entry.payload.status = OutboxStatus::Attempting;
        }
    }

    fn replace_outbox_frame(&mut self, local: u64, frame: ClientFrame) {
        let Some(entry) = self
            .storage
            .as_mut()
            .and_then(|store| store.outbox.get_mut(&local))
        else {
            return;
        };
        let Some(ManagementAttempt::Frame {
            frame: saved,
            waiting,
            ..
        }) = entry.payload.management.front_mut()
        else {
            return;
        };
        match (&frame, waiting) {
            (ClientFrame::ChatFolders { folders, .. }, Waiting::Folders { folders: stored }) => {
                *stored = folders.clone()
            }
            (
                ClientFrame::ChatOptions { options, .. },
                Waiting::OptionsSaved {
                    options: stored, ..
                },
            ) => *stored = options.clone(),
            (
                ClientFrame::Findable { findable, .. },
                Waiting::FindableSaved {
                    findable: stored, ..
                },
            ) => {
                *stored = if findable.findable {
                    findable.name.as_ref().map(|name| FindableItem {
                        name: name.clone(),
                        bio: findable.bio.clone(),
                    })
                } else {
                    None
                };
            }
            (ClientFrame::Topics { topics, .. }, Waiting::TopicsSaved { on, .. }) => {
                *on = topics.on
            }
            _ => {}
        }
        **saved = frame;
    }

    fn recover_outbox_rest(&mut self, local: u64, id: Ulid, request: &Request, password: bool) {
        let path = match &request.asked {
            Asked::Names => self
                .account
                .map(|account| format!("/api/v1/accounts/{account}/profile")),
            Asked::PutProfile { account, .. } => {
                Some(format!("/api/v1/accounts/{account}/profile"))
            }
            Asked::AgentChanged | Asked::AgentEnded { .. } => Some("/api/v1/agents".to_string()),
            Asked::Terminate { .. } => Some("/api/v1/devices".to_string()),
            Asked::ChatPhotoChunk { file, .. } => Some(format!("/api/v1/files/{file}")),
            Asked::CreateChat { account } => {
                let existing = self.chat_cache.iter().find(|item| {
                    (Some(*account) == self.account && item.chat_type == ChatType::SelfChat)
                        || (item.chat_type == ChatType::Direct
                            && item.mark_list.iter().any(|mark| mark.account == *account))
                });
                if let Some(item) = existing {
                    let body = serde_json::json!({"ok": true, "data": {"chat": item.chat, "created": false}}).to_string();
                    return self.apply_outbox_rest(
                        self.outbox(local)
                            .map_or(Ulid::ZERO, |entry| entry.record.id),
                        id,
                        200,
                        &body,
                    );
                }
                return self.apply_outbox_recovery(local, Recovery::Retry);
            }
            Asked::JoinInfo { .. }
            | Asked::DirectPackages { .. }
            | Asked::PublishDirect { .. }
            | Asked::OutboxAgentTarget { .. }
            | Asked::AddClaim { .. }
            | Asked::ChatPhotoFile { .. }
            | Asked::AddPhoto { .. } => return self.apply_outbox_recovery(local, Recovery::Retry),
            _ => None,
        };
        if let Some(path) = path {
            self.get(path, Asked::OutboxProbe { local, attempt: id });
        } else if password {
            self.set_outbox_status(local, OutboxStatus::NeedsPassword);
        } else {
            self.apply_outbox_recovery(local, Recovery::Unknown);
        }
    }

    fn apply_outbox_recovery(&mut self, local: u64, decision: Recovery) {
        match decision {
            Recovery::Confirmed => {
                if let Some(id) = self
                    .outbox(local)
                    .and_then(|entry| entry.payload.management.front().map(ManagementAttempt::id))
                {
                    self.apply_outbox_frame(local, ServerFrame::Done { reference: id }, false);
                }
            }
            Recovery::Retry => {
                if let Some(storage) = self.storage.as_mut()
                    && let Some(entry) = storage.outbox.get_mut(&local)
                {
                    entry.payload.status = OutboxStatus::Attempting;
                    storage.outbox_changes.insert(local, true);
                    self.dirty = true;
                    if let Some(attempt) = entry.payload.management.front() {
                        self.outbox_reconciled.remove(&attempt.id());
                    }
                }
            }
            Recovery::Restart => self.set_outbox_status(local, OutboxStatus::Queued),
            Recovery::Failed(code) => self.set_outbox_status(
                local,
                OutboxStatus::Failed {
                    code: code.to_string(),
                },
            ),
            Recovery::Unknown => self.set_outbox_status(local, OutboxStatus::OutcomeUnknown),
        }
    }

    fn outbox_probe(&mut self, local: u64, id: Ulid, body: &str) {
        let Some(entry) = self.outbox(local) else {
            return;
        };
        let Some(attempt) = entry
            .payload
            .management
            .front()
            .filter(|attempt| attempt.id() == id)
            .cloned()
        else {
            return;
        };
        match attempt {
            ManagementAttempt::Frame { frame, .. } => {
                let confirmed = match *frame {
                    ClientFrame::ChatRole { account, role, .. } => {
                        self.data::<MemberListReply>(body).is_some_and(|reply| {
                            reply
                                .member_list
                                .iter()
                                .any(|member| member.account == account && member.role == role)
                        })
                    }
                    ClientFrame::JoinDecline { account, .. } => {
                        self.data::<RequestListReply>(body).is_some_and(|reply| {
                            reply.request_list.iter().any(|request| {
                                request.account == account
                                    && request.state == RequestState::Declined
                            })
                        })
                    }
                    _ => false,
                };
                self.apply_outbox_recovery(
                    local,
                    if confirmed {
                        Recovery::Confirmed
                    } else {
                        Recovery::Unknown
                    },
                );
            }
            ManagementAttempt::Rest {
                request, password, ..
            } => {
                let Ok(request) = serde_json::from_str::<Request>(&request.0) else {
                    return self.storage_failed(StorageError::Corrupt);
                };
                self.outbox_rest_evidence(local, id, request, password, body);
            }
        }
    }

    fn outbox_rest_evidence(
        &mut self,
        local: u64,
        id: Ulid,
        request: Request,
        password: bool,
        body: &str,
    ) {
        let Some(job) = self.outbox(local).map(|entry| entry.record.id) else {
            return;
        };
        let confirmed = match request.asked {
            Asked::Names => {
                let Some(reply) = self.data::<ProfileReply>(body) else {
                    return;
                };
                let Some(wanted) = request
                    .body
                    .and_then(|body| serde_json::from_str::<NamesBody>(&body.0).ok())
                else {
                    return;
                };
                let matches = wanted
                    .username
                    .as_ref()
                    .is_none_or(|name| *name == reply.username)
                    && wanted
                        .display_name
                        .as_ref()
                        .is_none_or(|name| reply.display_name.as_deref() == Some(name.trim()));
                self.profile_got(reply);
                if !matches {
                    if password {
                        return self.set_outbox_status(local, OutboxStatus::NeedsPassword);
                    }
                    return self.apply_outbox_recovery(local, Recovery::Restart);
                }
                true
            }
            Asked::PutProfile {
                account,
                body: wanted,
            } => {
                let Some(reply) = self.data::<ProfileReply>(body) else {
                    return;
                };
                self.profile_got(reply);
                let Some(mut current) = self.profile_body(account) else {
                    return self.apply_outbox_recovery(local, Recovery::Restart);
                };
                let previous = current.clone();
                let photo_only = self.outbox(local).is_some_and(|entry| matches!(&entry.payload.intent,
                    OutboxIntent::User { command, .. } if matches!(command.as_ref(), Command::SetPhoto { .. } | Command::RemovePhoto | Command::AgentPhoto { .. })));
                if photo_only {
                    current.photo = wanted.photo;
                } else {
                    current.bio = wanted.bio;
                    current.link_list = wanted.link_list;
                }
                if previous != current {
                    self.replace_management(local);
                    self.building_outbox = Some(local);
                    self.put_profile(account, current);
                    self.building_outbox = None;
                    return;
                }
                true
            }
            Asked::Terminate { device } => {
                let Some(reply) = self.data::<DevicesReply>(body) else {
                    return;
                };
                match reply {
                    DevicesReply::Full(reply) => {
                        match reply.device_list.iter().find(|item| item.id == device) {
                            Some(item) if item.terminated_at.is_some() => true,
                            Some(_) => return self.apply_outbox_recovery(local, Recovery::Retry),
                            None => false,
                        }
                    }
                    DevicesReply::Reduced(_) => false,
                }
            }
            Asked::AgentChanged => {
                let Some(reply) = self.data::<AgentListReply>(body) else {
                    return;
                };
                let Some(OutboxIntent::User { command, .. }) =
                    self.outbox(local).map(|entry| &entry.payload.intent)
                else {
                    return;
                };
                let Command::UpdateAgent {
                    agent,
                    display_name,
                    permission_list,
                    admin,
                } = command.as_ref()
                else {
                    return;
                };
                let target = reply.agent_list.iter().find(|item| item.id == *agent);
                if target.is_some_and(|item| {
                    display_name
                        .as_ref()
                        .is_none_or(|name| item.display_name.as_deref() == Some(name.trim()))
                        && permission_list.as_ref().is_none_or(|list| {
                            list.len() == item.permission_list.len()
                                && list.iter().all(|name| item.permission_list.contains(name))
                        })
                        && admin.is_none_or(|admin| admin == item.admin)
                }) {
                    true
                } else if target.is_some_and(|target| !target.disabled) {
                    return self.apply_outbox_recovery(local, Recovery::Restart);
                } else {
                    false
                }
            }
            Asked::AgentEnded { agent, end } => {
                let Some(reply) = self.data::<AgentListReply>(body) else {
                    return;
                };
                let expected = request
                    .body
                    .and_then(|body| serde_json::from_str::<AgentEndBody>(&body.0).ok())
                    .and_then(|body| body.target);
                match reply.agent_list.iter().find(|item| item.id == agent) {
                    Some(item)
                        if item.device.is_none()
                            && item.token_at.is_none()
                            && (item.disabled || matches!(end, AgentEnd::Revoke)) =>
                    {
                        true
                    }
                    Some(item)
                        if expected.is_some_and(|target| {
                            item.token_at == target.token_at && item.device == target.device
                        }) =>
                    {
                        return self.apply_outbox_recovery(local, Recovery::Retry);
                    }
                    Some(_) => {
                        return self.apply_outbox_recovery(
                            local,
                            Recovery::Failed("agent_target_changed"),
                        );
                    }
                    None => false,
                }
            }
            Asked::ChatPhotoChunk { .. } => {
                let Some(state) = self.data::<FileStatusReply>(body) else {
                    return;
                };
                if state.chunks != 1 {
                    false
                } else if state.received == 1 {
                    return self.apply_outbox_rest(job, id, 200, r#"{"ok":true,"data":{}}"#);
                } else {
                    return self.apply_outbox_recovery(local, Recovery::Retry);
                }
            }
            _ => false,
        };
        if confirmed {
            self.replace_management(local);
            self.finish_management(local);
        } else {
            self.apply_outbox_recovery(local, Recovery::Unknown);
        }
    }

    fn flush_outbox(&mut self) -> bool {
        let Some(storage) = self.storage.as_ref() else {
            return false;
        };
        if self.socket != Socket::Up
            || !storage.outbox_synced
            || storage.write_paused
            || self.dirty
            || !self.saving.is_empty()
            || self.commit_busy
        {
            return false;
        }
        let next = storage.outbox.iter()
            .filter(|(_, entry)| !entry.inserting && entry.payload.pending.is_empty())
            .filter(|(_, entry)| {
                entry.payload.uploads.is_empty() || entry.payload.uploads_ready
            })
            .filter(|(_, entry)| match entry.payload.status {
                OutboxStatus::Queued => true,
                OutboxStatus::Retrying { at, .. } => at <= self.now,
                _ => false,
            })
            .filter(|(_, entry)| {
                entry.action_chat().is_none_or(|chat| {
                !self.syncing(chat)
                && !self.in_flight.values().any(|attempt| attempt.frame.chat == chat && attempt.plan.is_some())
                && entry.payload.key_plan.as_ref().is_none_or(|plan| self.chats.get(&chat).is_some_and(|state| {
                    (!state.chat_type.is_some_and(grouped) || state.members_known)
                        && self.missing_plan_accounts(state, plan).is_empty()
                }))
                && (entry.record.priority == OutboxPriority::Keys || self.chats.get(&chat).is_none_or(|state| {
                    !state.joining && !state.rotating && !state.catching_up && !state.repairing && state.plan_list.is_empty()
                }))
                })
            })
            .filter(|(_, entry)| !matches!(&entry.payload.intent,
                OutboxIntent::User { command, .. } if matches!(command.as_ref(), Command::Kv { .. }) && !self.kv_ready))
            .filter(|(_, entry)| !storage.outbox.values().any(|active| {
                active.record.id != entry.record.id && active.action_chat() == entry.action_chat()
                    && active.payload.status == OutboxStatus::Attempting
                    && !active.payload.management.is_empty()
                    && !matches!(&entry.payload.intent, OutboxIntent::User { command, .. } if message_intent(command).is_some())
            }))
            .min_by_key(|(_, entry)| (entry.record.priority, entry.record.order))
            .map(|(&local, entry)| (local, entry.record.chat, entry.payload.intent.clone(), entry.payload.key_plan.clone(), !entry.payload.management.is_empty()));
        let Some((local, chat, intent, plan, retrying)) = next else {
            return false;
        };
        if retrying {
            self.apply_outbox_recovery(local, Recovery::Retry);
            return true;
        }
        self.building_outbox = Some(local);
        let key_chat = self.outbox(local).and_then(OutboxEntry::action_chat);
        if let (Some(chat), Some(plan)) = (key_chat, plan) {
            self.send_commit(local, chat, plan);
            self.building_outbox = None;
            return true;
        }
        match intent {
            OutboxIntent::Keys(plan) => {
                if let Some(chat) = chat {
                    self.send_commit(local, chat, plan);
                }
            }
            OutboxIntent::User {
                command, new_ids, ..
            } => {
                let can_seal = if message_intent(&command).is_some() {
                    chat.map_or(Seal::Now, |chat| self.can_seal(chat))
                } else {
                    Seal::Now
                };
                match can_seal {
                    Seal::Now => self.dispatch_outbox(local, *command, &new_ids),
                    Seal::Planned => {
                        self.building_outbox = None;
                        return true;
                    }
                    Seal::Wait => {
                        self.building_outbox = None;
                        return false;
                    }
                    Seal::Fail(code) => self.set_outbox_status(
                        local,
                        OutboxStatus::Failed {
                            code: code.to_string(),
                        },
                    ),
                }
            }
            OutboxIntent::Terminate { device, signature } => self.request(
                "POST",
                format!("/api/v1/devices/{device}/terminate"),
                Some(&SignedBody { signature }),
                Asked::Terminate { device },
            ),
            OutboxIntent::AgentEnd {
                target,
                end,
                statement,
            } => self.get(
                "/api/v1/agents".to_string(),
                Asked::OutboxAgentTarget {
                    target,
                    end,
                    statement,
                },
            ),
        }
        self.building_outbox = None;
        if !self.dirty {
            self.set_outbox_status(
                local,
                OutboxStatus::Failed {
                    code: "nothing_sent".to_string(),
                },
            );
        }
        true
    }

    fn dispatch_outbox(&mut self, local: u64, mut command: Command, new_ids: &[Ulid]) {
        let Some(entry) = self.outbox(local) else {
            return;
        };
        if matches!(
            command,
            Command::SetNames {
                username: Some(_),
                ..
            }
        ) && !self.outbox_passwords.contains_key(&entry.record.id)
        {
            return self.set_outbox_status(local, OutboxStatus::NeedsPassword);
        }
        if let Some(&draft) = new_ids
            .iter()
            .find(|id| !entry.payload.allocated.contains_key(id))
        {
            let reference = reference();
            let frame = match &command {
                Command::Folders { folder_list, .. }
                    if folder_list.iter().any(|folder| folder.id == draft) =>
                {
                    ClientFrame::FolderId { reference }
                }
                _ => return self.error("bad_draft_id", "That local id is missing from the update"),
            };
            self.ask(frame, reference, Waiting::OutboxId { draft });
            return;
        }
        if let Command::SendAttachments {
            chat,
            files,
            text,
            topic,
            thread,
            ..
        } = command
        {
            let content_kind = attachment_kind(files.iter().map(|entry| &entry.spec)).ok();
            let files = entry
                .payload
                .uploads
                .iter()
                .map(|file| file.info.clone())
                .collect();
            return self.send_content(
                local,
                chat,
                Kind::Content,
                entry.payload.pointer_seq,
                Content {
                    content_kind,
                    text,
                    files,
                    topic,
                    thread_seq: thread,
                    ..Content::default()
                },
            );
        }
        let mapped = |id| entry.payload.allocated.get(&id).copied().unwrap_or(id);
        match &mut command {
            Command::Folders {
                folder_list,
                default,
            } => {
                *default = mapped(*default);
                for folder in folder_list {
                    folder.id = mapped(folder.id);
                }
            }
            Command::TopicProfile { topic, .. }
            | Command::TopicPhoto { topic, .. }
            | Command::TopicOptions { topic, .. }
            | Command::TopicRole { topic, .. } => *topic = mapped(*topic),
            Command::Seen {
                chat,
                up_to_seq,
                topic,
                thread,
            } => {
                return self.seen_in_place(*chat, *up_to_seq, *topic, *thread);
            }
            _ => {}
        }
        self.command(command);
    }

    fn queue_plan(&mut self, chat: Ulid, plan: Plan) {
        if let Some(local) = self.building_outbox
            && let Some(storage) = self.storage.as_mut()
            && let Some(entry) = storage.outbox.get_mut(&local)
        {
            entry.payload.key_plan = Some(plan);
            let launch = !entry.payload.management.is_empty();
            entry.payload.status = if launch {
                OutboxStatus::Attempting
            } else {
                OutboxStatus::Queued
            };
            storage.outbox_changes.insert(local, launch);
            self.dirty = true;
        } else {
            self.chat(chat).plan_list.push(plan);
        }
    }

    /// Sends what may go. True when a rotation was just planned, so plans run again first.
    fn flush(&mut self) -> bool {
        while self.socket == Socket::Up && self.verifying == 0 {
            let saving = self.storage.is_some() && (self.dirty || !self.saving.is_empty());
            let Some(outgoing) = self.queue.take_next(self.commit_busy || saving) else {
                return false;
            };
            match outgoing.item {
                Item::Typing {
                    chat,
                    on,
                    topic,
                    thread_seq,
                } => {
                    self.send(&ClientFrame::Typing {
                        chat,
                        on,
                        topic,
                        thread_seq,
                    });
                }
                Item::Content {
                    chat,
                    kind,
                    content_kind,
                    text,
                    files,
                    remove,
                    call,
                    fields,
                    topic,
                    thread_seq,
                } => match self.can_seal(chat) {
                    Seal::Now => {
                        let content = Content {
                            content_kind,
                            text,
                            files,
                            remove,
                            call,
                            fields,
                            topic,
                            thread_seq,
                            ..Content::default()
                        };
                        self.send_content(outgoing.id, chat, kind, outgoing.pointer_seq, content);
                    }
                    Seal::Wait => {
                        self.queue.put_back(outgoing.id);
                        return false;
                    }
                    Seal::Planned => {
                        self.queue.put_back(outgoing.id);
                        return true;
                    }
                    Seal::Fail(code) => self.fail(chat, outgoing.id, code),
                },
                Item::Commit { chat, plan } => self.send_commit(outgoing.id, chat, plan),
            }
        }
        false
    }

    /// Whether a message for this chat can be sealed now. It waits while the chat is being joined
    /// or its key is about to change, and a key over 7 days old is changed first.
    fn can_seal(&mut self, chat: Ulid) -> Seal {
        if self.storage.is_some()
            && self
                .in_flight
                .values()
                .any(|attempt| attempt.frame.chat == chat && attempt.plan.is_some())
        {
            return Seal::Wait;
        }
        let now = self.now;
        let (joined, due) = match self.device.as_ref() {
            Some(device) => (
                device.epoch(chat).is_ok(),
                matches!(device.rotation_due(chat, now), Ok(true)),
            ),
            None => return Seal::Fail("no_device"),
        };
        let state = self.chat(chat);
        if state.joining || state.rotating || state.catching_up || !state.plan_list.is_empty() {
            return Seal::Wait;
        }
        if !joined {
            return Seal::Fail("not_joined");
        }
        if due {
            state.rotating = true;
            state.plan_list.push(Plan::Rotate);
            return Seal::Planned;
        }
        Seal::Now
    }

    fn send_content(
        &mut self,
        local: u64,
        chat: Ulid,
        kind: Kind,
        pointer_seq: Option<u64>,
        content: Content,
    ) {
        let Content {
            content_kind,
            text,
            files,
            remove,
            call,
            fields,
            topic,
            thread_seq,
            ..
        } = content;
        let Some(device) = self.device.as_ref() else {
            return;
        };
        let epoch = match device.epoch(chat) {
            Ok(epoch) => epoch,
            Err(_) => return self.fail(chat, local, "not_joined"),
        };
        let content_kind = if kind == Kind::Content {
            content_kind.or(Some(ContentKind::Text))
        } else {
            None
        };
        let header = Header {
            chat,
            device: device.record().device,
            kind,
            content_kind,
            encrypted: true,
            epoch: Some(epoch),
            // A reply's target is inside the encryption: the server must not hold the reply graph.
            pointer_seq: if kind == Kind::Content {
                None
            } else {
                pointer_seq
            },
            call_seq: None,
            topic,
            thread_seq,
            client_sent_at: self.now,
        };
        let persist = if kind == Kind::Content {
            files.iter().map(|info| info.id).collect()
        } else {
            Vec::new()
        };
        let offer = if content_kind == Some(ContentKind::OwnershipOffer) {
            let Some(chats) = fields
                .as_ref()
                .and_then(|fields| serde_json::from_str::<serde_json::Value>(&fields.0).ok())
                .and_then(|mut value| {
                    value
                        .get_mut("ownership_offer")
                        .map(serde_json::Value::take)
                })
                .and_then(|value| serde_json::from_value::<Vec<OwnershipOfferChat>>(value).ok())
            else {
                return self.fail(chat, local, "bad_ownership_offer");
            };
            chats
        } else {
            Vec::new()
        };
        let sealed = match (kind, text) {
            (Kind::Content, _) if call.is_some() => {
                let plaintext = match serde_json::to_vec(&call) {
                    Ok(plaintext) => plaintext,
                    Err(_) => return self.fail(chat, local, "internal"),
                };
                device.seal(&header, &plaintext)
            }
            (Kind::Content | Kind::Edit, text) => {
                let mut plain = serde_json::Map::new();
                // A reaction's target is `on`, any other content's `reply`.
                if let (Kind::Content, Some(seq)) = (kind, pointer_seq) {
                    let key = if content_kind == Some(ContentKind::Reaction) {
                        "on"
                    } else {
                        "reply"
                    };
                    plain.insert(key.to_string(), serde_json::Value::from(seq));
                }
                if let Some(mut text) = text {
                    let text = std::mem::take(&mut text.0);
                    plain.insert("text".to_string(), serde_json::Value::String(text));
                }
                if !files.is_empty() {
                    match serde_json::to_value(&files) {
                        Ok(files) => {
                            plain.insert("files".to_string(), files);
                        }
                        Err(_) => return self.fail(chat, local, "internal"),
                    }
                }
                if let Some(mut fields) = fields {
                    let parsed = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(
                        &fields.0,
                    );
                    fields.0.zeroize();
                    match parsed {
                        Ok(more) => {
                            for (key, value) in more {
                                plain.insert(key, value);
                            }
                        }
                        Err(_) => return self.fail(chat, local, "internal"),
                    }
                }
                let plaintext = match serde_json::to_vec(&plain) {
                    Ok(plaintext) => zeroize::Zeroizing::new(plaintext),
                    Err(_) => return self.fail(chat, local, "internal"),
                };
                device.seal(&header, &plaintext)
            }
            _ => match device.sign(&header, b"") {
                Ok(signature) => Ok((Vec::new(), signature)),
                Err(error) => Err(error),
            },
        };
        let (body, signature) = match sealed {
            Ok(sealed) => sealed,
            Err(_) => return self.fail(chat, local, "seal_failed"),
        };
        let reference = reference();
        let frame = SendFrame {
            reference,
            chat,
            kind,
            content_kind,
            encrypted: true,
            record: call.is_some_and(|call| call.record),
            epoch: Some(epoch),
            pointer_seq: header.pointer_seq,
            client_sent_at: self.now,
            body: Bytes(body),
            signature: Bytes(signature.to_vec()),
            wrap_list: Vec::new(),
            welcome_list: Vec::new(),
            group_info: None,
            persist,
            remove,
            profile_key_list: Vec::new(),
            topic,
            thread_seq,
            action: None,
            chat_key: None,
            ownership_chat_list: offer.iter().map(|item| item.chat).collect(),
            ownership_invite_list: offer
                .into_iter()
                .map(|item| OwnershipInvite {
                    chat: item.chat,
                    sealed: item.sealed,
                    signature: item.signature,
                })
                .collect(),
        };
        self.signed_attempt(
            local,
            SignedAttempt {
                frame: Box::new(frame),
                plan: None,
                since: self.since,
            },
        );
    }

    /// Gives up on a message and everything pointing at it.
    fn fail(&mut self, chat: Ulid, local: u64, code: &str) {
        self.fail_waiting(chat, local, code, None);
    }

    /// Fails a message and what waits on it, with the seconds a slow mode asks to wait.
    fn fail_waiting(&mut self, chat: Ulid, local: u64, code: &str, seconds: Option<u64>) {
        if self.outbox(local).is_some() {
            self.in_flight.remove(&local);
            let status = match seconds {
                Some(seconds) => OutboxStatus::Retrying {
                    at: self.now.saturating_add(
                        i64::try_from(seconds.saturating_mul(1000)).unwrap_or(i64::MAX),
                    ),
                    code: code.to_string(),
                },
                None => OutboxStatus::Failed {
                    code: code.to_string(),
                },
            };
            return self.set_outbox_status(local, status);
        }
        for dropped in self.queue.drop_with_dependents(local) {
            self.in_flight.remove(&dropped);
            self.event(Event::Failed {
                chat,
                local: dropped,
                code: code.to_string(),
                seconds,
            });
        }
    }

    /// The chat's join or key change finally failed, so what waited for it fails too.
    fn fail_chat(&mut self, chat: Ulid, code: &str) {
        let mut id_list = Vec::new();
        for (id, item) in self.queue.queued_list() {
            if let Item::Content { chat: of, .. } = item
                && *of == chat
            {
                id_list.push(id);
            }
        }
        let mut gone = HashSet::new();
        for id in id_list {
            if gone.contains(&id) {
                continue;
            }
            for dropped in self.queue.drop_with_dependents(id) {
                gone.insert(dropped);
                self.event(Event::Failed {
                    chat,
                    local: dropped,
                    code: code.to_string(),
                    seconds: None,
                });
            }
        }
    }

    /// A commit will never be accepted: what it was for stops, and what waited on it fails.
    fn commit_failed(&mut self, chat: Ulid, local: u64, code: &str) {
        self.in_flight.remove(&local);
        self.set_outbox_status(
            local,
            OutboxStatus::Failed {
                code: code.to_string(),
            },
        );
        self.queue.drop_with_dependents(local);
        let state = self.chat(chat);
        state.rotating = false;
        state.joining = false;
        state.join_at = None;
        self.restore_done(chat);
        self.fail_chat(chat, code);
        if !self.joined(chat) {
            self.release(chat);
        }
    }

    fn send_commit(&mut self, local: u64, chat: Ulid, plan: Plan) {
        // Wrapped to everyone in the chat afterwards: those added in, those taken out not.
        let mut after = self
            .chats
            .get(&chat)
            .map(|state| state.member_list.clone())
            .unwrap_or_default();
        match &plan {
            Plan::Add { added, .. } => {
                for (account, _) in added {
                    if !after.contains(account) {
                        after.push(*account);
                    }
                }
            }
            Plan::Remove { removed, .. } => after.retain(|account| !removed.contains(account)),
            _ => {}
        }
        let account_list = self.account_keys(&after);
        let now = self.now;
        let Some(device) = self.device.as_mut() else {
            return;
        };
        let mut member_set = HashSet::new();
        if let Ok(member_list) = device.member_list(chat) {
            for member in member_list {
                member_set.insert(member.device);
            }
        }
        let plan = match plan {
            // A Welcome brought this device in meanwhile.
            Plan::Join { .. } if device.epoch(chat).is_ok() => {
                self.queue.confirm(local, 0);
                self.set_outbox_status(local, OutboxStatus::Succeeded { seq: None });
                return;
            }
            // A verified competing commit may have made this rotation unnecessary.
            Plan::Rotate if matches!(device.rotation_due(chat, now), Ok(false)) => {
                self.chat(chat).rotating = false;
                self.queue.confirm(local, 0);
                self.set_outbox_status(local, OutboxStatus::Succeeded { seq: None });
                return;
            }
            // A commit that won meanwhile may have added some of these devices already.
            Plan::Add {
                package_list,
                added,
            } => {
                let mut adding = Vec::new();
                for package in package_list {
                    if !member_set.contains(&package.device) {
                        adding.push(package);
                    }
                }
                if adding.is_empty() {
                    self.queue.confirm(local, 0);
                    if !self.advance_chat_suggestion(
                        local,
                        ChatSuggestionStep::AddMember,
                        ChatSuggestionStep::SetModerator,
                    ) {
                        self.set_outbox_status(local, OutboxStatus::Succeeded { seq: None });
                    }
                    return self.ready(chat);
                }
                Plan::Add {
                    package_list: adding,
                    added,
                }
            }
            // Or taken out some of these.
            Plan::Remove {
                device_list,
                removed,
            } => {
                let mut still_in = Vec::new();
                for gone in device_list {
                    if member_set.contains(&gone) {
                        still_in.push(gone);
                    }
                }
                if still_in.is_empty() {
                    self.queue.confirm(local, 0);
                    self.set_outbox_status(local, OutboxStatus::Succeeded { seq: None });
                    return;
                }
                Plan::Remove {
                    device_list: still_in,
                    removed,
                }
            }
            plan => plan,
        };
        let mut welcome_list = Vec::new();
        let mut action = None;
        let built = match &plan {
            Plan::Add {
                package_list,
                added,
            } => {
                let mut bodies = Vec::new();
                for package in package_list {
                    bodies.push(package.body.0.clone());
                }
                if !added.is_empty() {
                    action = Some(CommitAction {
                        kind: ActionKind::Add,
                        account_list: added.iter().map(|(account, _)| *account).collect(),
                    });
                }
                device.add_devices(chat, &bodies, &account_list)
            }
            Plan::Remove {
                device_list,
                removed,
            } => {
                if !removed.is_empty() {
                    action = Some(CommitAction {
                        kind: ActionKind::Remove,
                        account_list: removed.clone(),
                    });
                }
                device.remove_devices(chat, device_list, &account_list)
            }
            Plan::Rotate => device.rotate(chat, &account_list),
            Plan::Join { group_info, invite } => {
                device.join_external(chat, group_info, now, &account_list, invite.as_ref())
            }
            Plan::Create { .. } => return,
        };
        let commit = match built {
            Ok(commit) => commit,
            Err(error) => {
                self.commit_failed(chat, local, "commit_failed");
                return self.error("commit_failed", &error.to_string());
            }
        };
        if let (Plan::Add { package_list, .. }, Some(welcome)) = (&plan, &commit.welcome) {
            for package in package_list {
                welcome_list.push(WelcomeItem {
                    device: package.device,
                    body: Bytes(welcome.clone()),
                });
            }
        }
        // The people an add brings in, and a device joining by invitation, hold only the new key, so
        // the chat's profile key goes sealed under it, saved with the commit.
        let shares_key = matches!(plan, Plan::Join { .. })
            || action
                .as_ref()
                .is_some_and(|action| action.kind == ActionKind::Add);
        let chat_key = match commit.chat_key.clone() {
            Some(sealed) if shares_key => Some(Bytes(sealed)),
            _ => None,
        };
        let header = Header {
            chat,
            device: device.record().device,
            kind: Kind::Commit,
            content_kind: None,
            encrypted: false,
            epoch: Some(commit.epoch),
            pointer_seq: None,
            call_seq: None,
            topic: None,
            thread_seq: None,
            client_sent_at: now,
        };
        let signature = match device.sign(&header, &commit.commit) {
            Ok(signature) => signature,
            Err(error) => {
                let _ = device.commit_rejected(chat);
                self.commit_failed(chat, local, "sign_failed");
                return self.error("sign_failed", &error.to_string());
            }
        };
        let mut wrap_list = Vec::new();
        for wrap in &commit.wrap_list {
            wrap_list.push(WrapItem {
                account: wrap.account,
                wrapped: Bytes(wrap.wrapped.to_vec()),
            });
        }
        let frame = SendFrame {
            reference: reference(),
            chat,
            kind: Kind::Commit,
            content_kind: None,
            encrypted: false,
            epoch: Some(commit.epoch),
            pointer_seq: None,
            client_sent_at: now,
            body: Bytes(commit.commit),
            signature: Bytes(signature.to_vec()),
            wrap_list,
            welcome_list,
            group_info: Some(Bytes(commit.group_info)),
            persist: Vec::new(),
            remove: Vec::new(),
            profile_key_list: commit
                .profile_key_list
                .into_iter()
                .map(|(account, sealed)| ProfileKeyShare {
                    account,
                    sealed: Bytes(sealed),
                })
                .collect(),
            topic: None,
            thread_seq: None,
            action,
            chat_key,
            ownership_chat_list: Vec::new(),
            ownership_invite_list: Vec::new(),
            record: false,
        };
        if self.outbox(local).is_some() {
            return self.signed_attempt(
                local,
                SignedAttempt {
                    frame: Box::new(frame),
                    plan: Some(plan),
                    since: self.since,
                },
            );
        }
        let Some(device) = self.device.as_mut() else {
            return;
        };
        let snapshot = match device.export() {
            Ok(snapshot) => snapshot,
            Err(error) => {
                let _ = device.commit_rejected(chat);
                self.commit_failed(chat, local, "save_failed");
                return self.error("save_failed", &error.to_string());
            }
        };
        self.commit_busy = true;
        self.dirty = false;
        let id = self.next_id;
        self.next_id += 1;
        self.saving.insert(
            id,
            Saving::Commit {
                chat,
                local,
                frame: Box::new(frame),
                plan,
            },
        );
        if self.storage.is_some() {
            self.write_store(
                EventWriteFor::Snapshot(id),
                EventStoreRequest::Commit {
                    transaction: Box::new(EventTransaction {
                        snapshot: Some(SnapshotWrite {
                            slot: snapshot.slot,
                            bytes: Bytes(snapshot.bytes.to_vec()),
                        }),
                        ..EventTransaction::default()
                    }),
                },
            );
        } else {
            self.out.push(Output::Save {
                id,
                slot: snapshot.slot,
                bytes: snapshot.bytes.to_vec(),
            });
        }
    }

    fn ask_direct_packages(&mut self, peer: Ulid, own: bool, packages: Vec<KeyPackageItem>) {
        let Some(me) = self.account else { return };
        let account = if own { me } else { peer };
        self.request::<EmptyReply>(
            "POST",
            format!("/api/v1/accounts/{account}/key_packages/claim"),
            None,
            Asked::DirectPackages {
                peer,
                own,
                packages,
            },
        );
    }

    fn publish_direct(&mut self, peer: Ulid, mut packages: Vec<KeyPackageItem>) {
        let Some(me) = self.account else { return };
        let account_list = self.account_keys(&[me, peer]);
        if account_list.len() != 2 {
            return self.direct_failed(
                peer,
                None,
                "no_account_key",
                "Chat encryption keys are unavailable",
            );
        }
        let candidate = self
            .building_outbox
            .and_then(|local| self.outbox(local))
            .map_or_else(reference, |entry| entry.record.id);
        let Some(device) = self.device.as_mut() else {
            return;
        };
        let own = device.record().device;
        packages.retain(|package| package.device != own);
        let packages_bytes = packages
            .iter()
            .map(|package| package.body.0.clone())
            .collect::<Vec<_>>();
        let prepared = (|| {
            let initial = device.create_chat(candidate, self.now, &account_list)?;
            let commit = device.add_devices(candidate, &packages_bytes, &account_list)?;
            let welcome = commit.welcome.ok_or(MlsError::WrongMessage {
                expected: "Welcome",
            })?;
            let header = Header {
                chat: candidate,
                device: own,
                kind: Kind::Commit,
                content_kind: None,
                encrypted: false,
                epoch: Some(commit.epoch),
                pointer_seq: None,
                call_seq: None,
                topic: None,
                thread_seq: None,
                client_sent_at: self.now,
            };
            let signature = device.sign(&header, &commit.commit)?;
            device.commit_accepted(candidate, self.now)?;
            let wraps = |list: Vec<crate::mls::AccountWrap>| {
                list.into_iter()
                    .map(|wrap| WrapItem {
                        account: wrap.account,
                        wrapped: Bytes(wrap.wrapped.to_vec()),
                    })
                    .collect()
            };
            Ok::<_, MlsError>(DirectStart {
                chat: candidate,
                initial_group_info: Bytes(initial.group_info),
                initial_wrap_list: wraps(initial.wrap_list),
                group_info: Bytes(commit.group_info),
                body: Bytes(commit.commit),
                signature: Bytes(signature.to_vec()),
                client_sent_at: self.now,
                wrap_list: wraps(commit.wrap_list),
                welcome_list: packages
                    .into_iter()
                    .map(|package| WelcomeItem {
                        device: package.device,
                        body: Bytes(welcome.clone()),
                    })
                    .collect(),
                profile_key_list: commit
                    .profile_key_list
                    .into_iter()
                    .map(|(account, sealed)| ProfileKeyShare {
                        account,
                        sealed: Bytes(sealed),
                    })
                    .collect(),
            })
        })();
        let initial = match prepared {
            Ok(initial) => initial,
            Err(error) => {
                return self.direct_failed(
                    peer,
                    Some(candidate),
                    "start_failed",
                    &error.to_string(),
                );
            }
        };
        let direct = CreateChatBody {
            account: Some(peer),
            chat_type: None,
            topics: None,
            findable: None,
            initial: Some(Box::new(initial)),
        };
        self.dirty = true;
        if self.socket == Socket::Up {
            let reference = reference();
            self.ask_done(
                ClientFrame::CreateDirect {
                    reference,
                    direct: Box::new(direct),
                },
                reference,
                Waiting::CreatedDirect { peer, candidate },
            );
        } else {
            self.request(
                "POST",
                "/api/v1/chats".to_string(),
                Some(&direct),
                Asked::PublishDirect { peer, candidate },
            );
        }
    }

    fn open_direct(&mut self, peer: Ulid, chat: Ulid, candidate: Option<Ulid>) {
        self.starting.remove(&peer);
        if let Some(local) = self.building_outbox
            && let Some(entry) = self
                .storage
                .as_mut()
                .and_then(|storage| storage.outbox.get_mut(&local))
        {
            entry.payload.allocated.insert(entry.record.id, chat);
        }
        if let Some(other) = candidate.filter(|id| *id != chat)
            && let Some(device) = self.device.as_mut()
        {
            let _ = device.forget_chat(other);
            self.dirty = true;
        }
        let Some(me) = self.account else { return };
        self.event(Event::Started {
            chat,
            account: peer,
        });
        let joined = self.joined(chat);
        let state = self.chat(chat);
        state.member_list = vec![me];
        if peer != me {
            state.member_list.push(peer);
            state.chat_type = Some(ChatType::Direct);
        } else {
            state.chat_type = Some(ChatType::SelfChat);
        }
        if joined {
            self.ready(chat);
            if candidate == Some(chat) {
                self.start_sync(None, self.since);
            }
        } else if !state.joining {
            state.joining = true;
            self.get(
                format!("/api/v1/chats/{chat}/group_info"),
                Asked::StartInfo { chat },
            );
        }
    }

    fn direct_failed(&mut self, peer: Ulid, candidate: Option<Ulid>, code: &str, message: &str) {
        self.starting.remove(&peer);
        if let Some(chat) = candidate
            && let Some(device) = self.device.as_mut()
        {
            let _ = device.forget_chat(chat);
            self.dirty = true;
        }
        self.error(code, message);
    }

    /// Starts a chat's group: epoch 0's group info and wraps go up, then the claimed devices are
    /// added.
    fn create(&mut self, chat: Ulid, package_list: Vec<KeyPackageItem>) {
        let account_list = self.account_list(chat);
        let now = self.now;
        let Some(device) = self.device.as_mut() else {
            return;
        };
        let created = match device.create_chat(chat, now, &account_list) {
            Ok(created) => created,
            Err(error) => {
                let state = self.chat(chat);
                state.joining = false;
                self.fail_chat(chat, "start_failed");
                return self.error("start_failed", &error.to_string());
            }
        };
        self.dirty = true;
        let mut wrap_list = Vec::new();
        for wrap in &created.wrap_list {
            wrap_list.push(WrapItem {
                account: wrap.account,
                wrapped: Bytes(wrap.wrapped.to_vec()),
            });
        }
        let state = self.chat(chat);
        state.known = Some(state.known.unwrap_or(0));
        state.group_info_out = Some((0, created.group_info));
        state.wraps_out = Some((0, wrap_list));
        state.start_packages = Some(package_list);
        self.send_outs(chat);
    }

    /// Sends the chat's group info, then its wraps, each kept until the server answers. A started
    /// chat adds its devices once both are up.
    fn send_outs(&mut self, chat: Ulid) {
        if self.socket != Socket::Up {
            return;
        }
        let state = self.chat(chat);
        if state.uploading {
            return;
        }
        if let Some((epoch, body)) = state.group_info_out.clone() {
            state.uploading = true;
            let reference = reference();
            let frame = ClientFrame::GroupInfo {
                reference,
                chat,
                epoch,
                body: Bytes(body),
                chat_profile: None,
                chat_key: None,
                chat_options: None,
            };
            self.ask(frame, reference, Waiting::GroupInfo { chat, epoch });
            return;
        }
        if let Some((epoch, wrap_list)) = state.wraps_out.clone() {
            state.uploading = true;
            let reference = reference();
            let frame = ClientFrame::Wraps {
                reference,
                chat,
                epoch,
                wrap_list,
            };
            self.ask(frame, reference, Waiting::Wraps { chat, epoch });
            return;
        }
        if let Some(package_list) = state.start_packages.take() {
            if package_list.is_empty() {
                self.ready(chat);
            } else {
                state.plan_list.push(Plan::Add {
                    package_list,
                    added: Vec::new(),
                });
            }
        }
    }

    fn ready(&mut self, chat: Ulid) {
        let state = self.chat(chat);
        state.joining = false;
        state.join_attempt = 0;
        state.join_at = None;
        self.finish_commit_repair(chat);
        self.event(Event::ChatReady { chat });
        if let (Some(me), Some(key_list)) = (self.account, self.profile_keys_waiting.remove(&chat))
        {
            self.take_profile_keys(chat, me, key_list);
        }
        self.profile_pass(chat);
        if let Some(item) = self.chat(chat).profile_waiting.take() {
            self.chat_profile_in(chat, item);
        }
    }

    /// Drops this chat's group, keeping its keys, and joins it again by external commit.
    fn rejoin(&mut self, chat: Ulid) {
        if self.in_flight.iter().any(|(&local, attempt)| {
            attempt.frame.chat == chat && attempt.plan.is_some() && self.outbox(local).is_some()
        }) {
            return;
        }
        if let Some(device) = self.device.as_mut()
            && device.epoch(chat).is_ok()
            && let Err(error) = device.forget_chat(chat)
        {
            return self.error("rejoin_failed", &error.to_string());
        }
        self.dirty = true;
        let state = self.chat(chat);
        state.start_packages = None;
        if state.joining {
            return;
        }
        state.joining = true;
        self.get(
            format!("/api/v1/chats/{chat}/group_info"),
            Asked::JoinInfo { chat },
        );
    }

    // ---------------------------------------------------------------------------------------------
    // Groups and channels
    // ---------------------------------------------------------------------------------------------

    /// Sends a frame answered with `done`, or says it needs a connection.
    fn ask_done(&mut self, frame: ClientFrame, reference: Ulid, waiting: Waiting) {
        if !self.ask(frame, reference, waiting) {
            self.error("offline", "This needs a connection");
        }
    }

    /// Prepares the complete chat before saving its outbox attempt.
    fn create_group(
        &mut self,
        chat_type: ChatType,
        username: String,
        profile: ChatProfilePlain,
        options: ChatOptions,
        topics: Option<bool>,
        findable: bool,
    ) {
        let Some(account) = self.account else {
            return self.error("not_logged_in", "Log in first");
        };
        let profile = match checked_chat_profile(profile) {
            Ok(profile) => profile,
            Err(message) => return self.error("bad_profile", message),
        };
        let Ok(plain) = serde_json::to_vec(&profile) else {
            return self.error("internal", "The initial profile could not be written");
        };
        let account_list = self.account_keys(&[account]);
        if account_list.is_empty() {
            return self.error("no_account_key", "This account's keys are unavailable");
        }
        let chat = self
            .building_outbox
            .and_then(|local| self.outbox(local))
            .map_or_else(reference, |entry| entry.record.id);
        let Some(device) = self.device.as_mut() else {
            return self.error("no_device", "This session has no device");
        };
        if device.epoch(chat).is_ok() {
            return self.error(
                "creation_conflict",
                "This creation ID already belongs to a chat",
            );
        }
        let prepared = (|| {
            let created = device.create_chat(chat, self.now, &account_list)?;
            device.new_chat_key(chat)?;
            let (_, key) = device.share_chat_key(chat)?;
            let (sealed, signature) = device.seal_chat_profile(chat, None, &plain)?;
            Ok::<_, MlsError>((created, key, sealed, signature))
        })();
        let (created, key, sealed, signature) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                let _ = device.forget_chat(chat);
                return self.error("start_failed", &error.to_string());
            }
        };
        let profile_item = ChatProfileItem {
            sealed: Bytes(sealed.clone()),
            signature: Bytes(signature.to_vec()),
            device: device.record().device,
            version: 1,
            key_epoch: 0,
            key: Bytes(key.clone()),
        };
        self.dirty = true;
        let reference = reference();
        let group = CreateGroupBody {
            chat,
            chat_type,
            username,
            topics,
            findable: findable.then_some(FindableItem {
                name: profile.name,
                bio: profile.bio,
            }),
            group_info: Bytes(created.group_info),
            profile: ChatProfileBody {
                sealed: Bytes(sealed),
                signature: Bytes(signature.to_vec()),
                photo: None,
            },
            chat_key: Bytes(key),
            options: (options != ChatOptions::default()).then_some(options),
            wrap_list: created
                .wrap_list
                .into_iter()
                .map(|wrap| WrapItem {
                    account: wrap.account,
                    wrapped: Bytes(wrap.wrapped.to_vec()),
                })
                .collect(),
        };
        self.ask_done(
            ClientFrame::CreateGroup {
                reference,
                group: Box::new(group),
            },
            reference,
            Waiting::CreatedGroup {
                chat,
                chat_type,
                profile: Box::new(profile_item),
            },
        );
    }

    /// A group's or channel's photo, or one of its topics', goes up as one of its files, of one
    /// chunk.
    fn upload_chat_photo(&mut self, chat: Ulid, topic: Option<Ulid>, photo: PreparedPhoto) {
        let allocation = self
            .building_outbox
            .and_then(|local| self.outbox(local))
            .map(|entry| entry.record.id)
            .or_else(|| Ulid::new().ok());
        let Some(file) = allocation else {
            return self.error("internal", "An upload ID could not be made");
        };
        let body = CreateFileBody {
            file,
            kind: ContentKind::Image,
            size: photo.sealed.len() as u64,
            chunks: 1,
            encrypted: None,
        };
        self.request(
            "POST",
            format!("/api/v1/chats/{chat}/files"),
            Some(&body),
            Asked::ChatPhotoFile {
                chat,
                topic,
                photo: Box::new(photo),
            },
        );
    }

    /// The photo is up: a new chat's first profile names it and its group starts, and an existing
    /// chat's or topic's profile is sealed again naming it.
    fn chat_photo_up(&mut self, chat: Ulid, topic: Option<Ulid>, file: Ulid, photo: PreparedPhoto) {
        let named = ProfilePhoto {
            id: file,
            key: Bytes(photo.key.to_vec()),
            size: photo.size,
            blurhash: photo.blurhash,
        };
        if let Some(topic) = topic {
            let mut profile = self
                .chat(chat)
                .topic_profiles
                .get(&topic)
                .map(|(profile, _)| profile.clone())
                .unwrap_or_default();
            profile.photo = Some(named);
            return self.send_topic_profile(chat, topic, profile);
        }
        let Some((mut profile, _)) = self.chat(chat).profile.clone() else {
            return self.error("not_joined", "This chat's profile is not known yet");
        };
        profile.photo = Some(named);
        self.send_chat_profile(chat, profile);
    }

    /// Fetches the one chunk of the photo a group's or channel's profile names, or one of its
    /// topics', once at a time.
    fn ask_chat_photo(&mut self, chat: Ulid, topic: Option<Ulid>) {
        let Some(photo) = self.named_photo(chat, topic).map(|photo| photo.id) else {
            return;
        };
        if !self.photo_asked.insert(photo) {
            return;
        }
        self.issue(Request {
            method: "GET".to_string(),
            path: format!("/api/v1/files/{photo}/chunks/0"),
            body: None,
            bytes: None,
            raw: true,
            asked: Asked::ChatPhotoGet { chat, topic, photo },
            attempt: 0,
        });
    }

    /// The photo a chat's profile names, or one of its topics'.
    fn named_photo(&self, chat: Ulid, topic: Option<Ulid>) -> Option<ProfilePhoto> {
        let state = self.chats.get(&chat)?;
        match topic {
            Some(topic) => state.topic_profiles.get(&topic)?.0.photo.clone(),
            None => state.profile.as_ref()?.0.photo.clone(),
        }
    }

    fn chat_photo_got(&mut self, chat: Ulid, topic: Option<Ulid>, photo: Ulid, sealed: &[u8]) {
        let Some(named) = self
            .named_photo(chat, topic)
            .filter(|named| named.id == photo)
        else {
            return;
        };
        let bytes = match file::open_chunk(&named.key.0, 0, true, sealed) {
            Ok(jpeg) => Bytes(jpeg.to_vec()),
            Err(error) => return self.error("bad_photo", &error.to_string()),
        };
        match topic {
            Some(topic) => self.event(Event::TopicPhoto {
                chat,
                topic,
                photo,
                bytes,
            }),
            None => self.event(Event::ChatPhoto { chat, photo, bytes }),
        }
    }

    /// Claims a package for each device of each new account, then adds them all in one commit.
    fn add_members(&mut self, chat: Ulid, account_list: Vec<Ulid>, note: Option<String>) {
        let me = self.account;
        let state = self.chat(chat);
        let mut adding = Vec::new();
        for account in account_list {
            if Some(account) != me
                && !state.member_list.contains(&account)
                && !adding.contains(&account)
            {
                adding.push(account);
            }
        }
        if adding.is_empty() {
            return self.error("already_member", "Everyone named is in this chat already");
        }
        for account in &adding {
            if !self.accounts.contains_key(account) {
                self.ask_account(*account);
            }
            match &note {
                Some(note) => self.invite_notes.insert((chat, *account), note.clone()),
                None => self.invite_notes.remove(&(chat, *account)),
            };
        }
        self.claim_add(
            chat,
            AddClaim {
                account_list: adding,
                ..AddClaim::default()
            },
        );
    }

    /// Claims the next account's packages, or plans the add once every account was asked.
    fn claim_add(&mut self, chat: Ulid, mut claim: AddClaim) {
        if claim.account_list.is_empty() {
            if !claim.package_list.is_empty() {
                self.queue_plan(
                    chat,
                    Plan::Add {
                        package_list: claim.package_list,
                        added: claim.added,
                    },
                );
            }
            return;
        }
        let account = claim.account_list.remove(0);
        // Naming the chat lets the server refuse someone added by invitation only before any of
        // their one-use packages goes.
        let body = ClaimBody { chat: Some(chat) };
        self.request(
            "POST",
            format!("/api/v1/accounts/{account}/key_packages/claim"),
            Some(&body),
            Asked::AddClaim {
                chat,
                account,
                claim,
            },
        );
    }

    /// One account's packages came. An account none of whose devices has one left cannot be added
    /// yet, and is left out.
    fn add_claimed(
        &mut self,
        chat: Ulid,
        account: Ulid,
        mut claim: AddClaim,
        package_list: Vec<KeyPackageItem>,
    ) {
        if package_list.is_empty() {
            self.error(
                "no_key_packages",
                "Someone named has no device that can be added yet",
            );
        } else {
            claim.added.push((
                account,
                package_list.iter().map(|item| item.device).collect(),
            ));
            claim.package_list.extend(package_list);
        }
        self.claim_add(chat, claim);
    }

    /// Takes these accounts out in one commit, every device of theirs in the group.
    fn remove_members(&mut self, chat: Ulid, account_list: Vec<Ulid>) {
        let Some(device) = self.device.as_ref() else {
            return self.error("no_device", "This client has no device");
        };
        let Ok(member_list) = device.member_list(chat) else {
            return self.error("not_joined", "This device is not in the chat yet");
        };
        let mut device_list = Vec::new();
        for member in member_list {
            if account_list.contains(&member.account) {
                device_list.push(member.device);
            }
        }
        if device_list.is_empty() {
            return self.error("not_member", "Nobody named is in this chat");
        }
        self.queue_plan(
            chat,
            Plan::Remove {
                device_list,
                removed: account_list,
            },
        );
    }

    /// Some accounts named in an add take invitations only: the commit goes, each of them is
    /// invited, and the rest are added again with the packages already claimed.
    fn invite_needed(&mut self, chat: Ulid, local: u64, plan: Plan, account_list: Vec<Ulid>) {
        self.commit_busy = false;
        if let Some(device) = self.device.as_mut() {
            let _ = device.commit_rejected(chat);
        }
        self.dirty = true;
        self.in_flight.remove(&local);
        self.queue.drop_with_dependents(local);
        if self.outbox(local).is_some_and(|entry| {
            entry.payload.chat_suggestion.is_some_and(|progress| {
                progress.step == ChatSuggestionStep::AddMember
                    && account_list.contains(&progress.agent)
            })
        }) {
            self.advance_chat_suggestion(
                local,
                ChatSuggestionStep::AddMember,
                ChatSuggestionStep::Invite,
            );
            return;
        }
        for account in &account_list {
            self.invite(chat, *account);
        }
        let Plan::Add {
            package_list,
            added,
        } = plan
        else {
            return;
        };
        let mut kept = Vec::new();
        let mut kept_devices = Vec::new();
        for (account, device_list) in added {
            if !account_list.contains(&account) {
                kept_devices.extend(device_list.iter().copied());
                kept.push((account, device_list));
            }
        }
        if kept.is_empty() {
            return;
        }
        let package_list = package_list
            .into_iter()
            .filter(|package| kept_devices.contains(&package.device))
            .collect();
        self.queue_plan(
            chat,
            Plan::Add {
                package_list,
                added: kept,
            },
        );
    }

    fn send_ownership_offer(&mut self, chat: Ulid, account: Ulid, mut chat_list: Vec<Ulid>) {
        if !(1..=2).contains(&chat_list.len()) || self.account == Some(account) {
            return self.error(
                "bad_ownership_offer",
                "Select the exact chats and a successor",
            );
        }
        let direct_peer = self.chats.get(&chat).is_some_and(|state| {
            state.chat_type == Some(ChatType::Direct) && state.member_list.contains(&account)
        });
        if !direct_peer {
            return self.error(
                "bad_ownership_offer",
                "Open a direct chat with the successor first",
            );
        }
        chat_list.sort_unstable();
        let mut offer = Vec::new();
        for id in chat_list {
            let Some(item) = self.chat_cache.iter().find(|item| item.chat == id) else {
                return self.error("ownership_pair_changed", "Review the chats you own");
            };
            let Some(username) = item.username.clone() else {
                return self.error("ownership_pair_changed", "Review the chats you own");
            };
            let chat_type = item.chat_type;
            if item.role != Some(ChatRole::Owner) {
                return self.error("ownership_pair_changed", "Review the chats you own");
            }
            let Some(invite) = self.make_invitation(id, account) else {
                return;
            };
            offer.push(OwnershipOfferChat {
                chat: id,
                username,
                chat_type,
                sealed: invite.sealed,
                signature: invite.signature,
            });
        }
        self.push_content(
            chat,
            Kind::Content,
            None,
            Content {
                content_kind: Some(ContentKind::OwnershipOffer),
                fields: Some(Secret(
                    serde_json::json!({ "ownership_offer": offer }).to_string(),
                )),
                ..Content::default()
            },
        );
    }

    /// Invites an account whose switch turns every add into an invitation, signed by this device
    /// so members accept the join it makes.
    /// The group's name and its photo's BlurHash are sealed to the account's invite key, once its
    /// stamp checks out against the pinned master key, so it waits for the account's keys.
    fn invite(&mut self, chat: Ulid, account: Ulid) {
        if !self.accounts.contains_key(&account) {
            self.inviting.push((chat, account));
            return self.ask_account(account);
        }
        let Some(invite) = self.make_invitation(chat, account) else {
            return;
        };
        let reference = reference();
        let frame = ClientFrame::Invite {
            reference,
            chat,
            account,
            sealed: invite.sealed,
            signature: invite.signature,
        };
        self.ask_done(frame, reference, Waiting::Done);
    }

    fn make_invitation(&mut self, chat: Ulid, account: Ulid) -> Option<OwnershipInvite> {
        let Some(info) = self.accounts.get(&account) else {
            self.error(
                "no_keys",
                "The successor's encryption keys are still loading",
            );
            self.ask_account(account);
            return None;
        };
        let (Some(master), Some(public), Some(stamp)) =
            (&info.master_public, &info.invite_public, &info.invite_stamp)
        else {
            self.error("no_keys", "That account has not set up its words yet");
            return None;
        };
        let (Some(master_public), Some(invite_public), Some(stamp)) =
            (fixed(&master.0), fixed(&public.0), fixed(&stamp.0))
        else {
            self.error("bad_keys", "That account's keys are not the right size");
            return None;
        };
        let invitee = InviteKey {
            account,
            invite_public,
            master_public,
            stamp,
        };
        let Some((profile, _)) = self
            .chats
            .get(&chat)
            .and_then(|state| state.profile.as_ref())
        else {
            self.error("no_profile", "This chat's name is not known yet");
            return None;
        };
        let Some(Ok(key)) = self.device.as_ref().map(|device| device.chat_key(chat)) else {
            self.error("no_profile", "This chat's profile key is not known yet");
            return None;
        };
        let plain = InvitationPlain {
            name: profile.name.clone(),
            blurhash: profile.photo.as_ref().map(|photo| photo.blurhash.clone()),
            key: Bytes(key.to_vec()),
            note: self.invite_notes.remove(&(chat, account)),
        };
        let Ok(plain) = serde_json::to_vec(&plain) else {
            self.error("internal", "An invitation could not be written");
            return None;
        };
        let device = self.device.as_mut()?;
        let sealed = match device.seal_invitation(chat, &invitee, &plain) {
            Ok(sealed) => sealed,
            Err(error) => {
                self.error("seal_failed", &error.to_string());
                return None;
            }
        };
        let signature = match device.sign_invite(&chat, &account) {
            Ok(signature) => signature,
            Err(error) => {
                self.error("sign_failed", &error.to_string());
                return None;
            }
        };
        self.dirty = true;
        Some(OwnershipInvite {
            chat,
            sealed: Bytes(sealed),
            signature: Bytes(signature.to_vec()),
        })
    }

    /// Accepted, this account is a member on the server, and this device joins by itself with the
    /// invitation.
    fn invite_answered(&mut self, chat: Ulid, accept: bool) {
        if !accept {
            self.invitations.remove(&chat);
            self.dirty = true;
            return self.event(Event::Invitation {
                chat,
                invitation: None,
            });
        }
        let chat_type = self.invitations.get(&chat).map(|item| item.chat_type);
        let state = self.chat(chat);
        state.chat_type = chat_type;
        state.members_known = false;
        if state.joining {
            return;
        }
        state.joining = true;
        self.devices_of(chat);
        self.get(
            format!("/api/v1/chats/{chat}/group_info"),
            Asked::JoinInfo { chat },
        );
    }

    /// This account is out of the chat: its group, keys and state go, and the platform is told.
    fn drop_chat(&mut self, chat: Ulid) {
        self.cancel_downloads(|file| file.attachment.chat == chat);
        let pending: Vec<_> = self
            .storage
            .iter()
            .flat_map(|store| &store.outbox)
            .filter_map(|(&local, entry)| {
                (entry.payload.status == OutboxStatus::WaitingForInvitation
                    && entry
                        .payload
                        .chat_suggestion
                        .is_some_and(|progress| progress.group == chat))
                .then_some(local)
            })
            .collect();
        for local in pending {
            self.set_outbox_status(
                local,
                OutboxStatus::Failed {
                    code: "no_such_chat".to_string(),
                },
            );
        }
        if let Some(device) = self.device.as_mut()
            && device.epoch(chat).is_ok()
        {
            let _ = device.forget_chat(chat);
        }
        self.chats.remove(&chat);
        self.invitations.remove(&chat);
        self.chat_cache.retain(|item| item.chat != chat);
        self.dirty = true;
        self.event(Event::ChatLeft { chat });
    }

    fn invitation_in(&mut self, invitation: InvitationItem) {
        let chat = invitation.chat;
        self.know([invitation.inviter]);
        if invitation.accepted {
            if self.joined(chat) {
                return;
            }
            let Some(device) = self.device.as_mut() else {
                return;
            };
            let Some(key) = device
                .open_invitation(chat, &invitation.sealed.0)
                .ok()
                .and_then(|opened| serde_json::from_slice::<InvitationPlain>(&opened).ok())
                .and_then(|plain| fixed::<16>(&plain.key.0))
            else {
                return self.error(
                    "bad_invitation",
                    "The ownership invitation could not be opened",
                );
            };
            device.set_chat_key(chat, key);
            self.invitations.insert(chat, invitation);
            self.dirty = true;
            self.invite_answered(chat, true);
            return;
        }
        let shown = self.invitation_shown(&invitation);
        self.invitations.insert(chat, invitation);
        self.dirty = true;
        self.event(Event::Invitation {
            chat,
            invitation: Some(shown),
        });
    }

    /// An invitation with its sealed name and BlurHash opened, or without them if they do not open.
    fn invitation_shown(&self, item: &InvitationItem) -> InvitationShown {
        let plain = self
            .device
            .as_ref()
            .and_then(|device| device.open_invitation(item.chat, &item.sealed.0).ok())
            .and_then(|opened| serde_json::from_slice::<InvitationPlain>(&opened).ok());
        let (name, blurhash, note) = match plain {
            Some(plain) => (Some(plain.name), plain.blurhash, plain.note),
            None => (None, None, None),
        };
        InvitationShown {
            chat_type: item.chat_type,
            inviter: item.inviter,
            name,
            blurhash,
            note,
            at: item.at,
        }
    }

    /// This account's own join request changed, or was listed.
    fn asked(&mut self, request: RequestItem) {
        if request.state == RequestState::Gone {
            self.own_requests.remove(&request.chat);
        } else {
            self.own_requests.insert(request.chat, request.clone());
        }
        self.dirty = true;
        self.event(Event::Asked {
            chat: request.chat,
            name: request.name,
            state: request.state,
            at: request.at,
        });
    }

    /// Something the server wrote in a group or channel. Membership changes move what this device
    /// knows of the members: someone leaving or removed is taken out of the group by the next
    /// member online, and this account taken out drops the chat. From `sync`, this account's own
    /// leaving drops nothing while the chat list still has the chat, as it came back since.
    fn chat_event(&mut self, event: ChatEvent, live: bool) {
        self.know([event.actor].into_iter().chain(account_target(&event)));
        let chat = event.chat;
        let me = self.account;
        let listed = self.chat_cache.iter().any(|item| item.chat == chat);
        let about_me = event.target.is_some() && event.target == me && (live || !listed);
        match event.action {
            ChatAction::ChatRemoved => {
                self.show_chat_event(event);
                return self.drop_chat(chat);
            }
            ChatAction::Left | ChatAction::Removed if about_me => {
                self.show_chat_event(event);
                return self.drop_chat(chat);
            }
            ChatAction::Left | ChatAction::Removed => {
                if let Some(target) = event.target
                    && Some(target) != me
                {
                    self.chat(chat)
                        .member_list
                        .retain(|account| *account != target);
                }
                // The leaver's devices are still in the group until a member commits it.
                if event.action == ChatAction::Left {
                    self.chat(chat).members_known = false;
                    self.devices_of(chat);
                }
            }
            ChatAction::Added | ChatAction::LetIn | ChatAction::Joined => {
                let joined = if event.action == ChatAction::Joined {
                    Some(event.actor)
                } else {
                    event.target
                };
                if let Some(target) = joined {
                    let state = self.chat(chat);
                    if !state.member_list.contains(&target) {
                        state.member_list.push(target);
                    }
                    if !self.accounts.contains_key(&target) {
                        self.ask_account(target);
                    }
                    self.finish_suggestion_invitation(chat, target, true);
                }
            }
            ChatAction::InvitationDeclined => {
                self.finish_suggestion_invitation(chat, event.actor, false);
            }
            _ => {}
        }
        self.show_chat_event(event);
    }

    /// Hands a chat event to the platform with its copies opened, never their ciphertext.
    fn show_chat_event(&mut self, mut event: ChatEvent) {
        let copies = std::mem::take(&mut event.copy_list);
        let copy_list = copies
            .iter()
            .filter_map(|copy| self.open_copy(copy))
            .collect();
        self.event(Event::ChatEvent { event, copy_list });
    }

    /// One copy a history row kept: its signature checked against its device, then opened with the
    /// epoch key this device holds.
    fn open_copy(&self, message: &MessageFrame) -> Option<Shown> {
        self.open_copy_as(message, message.content_kind)
    }

    fn open_copy_as(
        &self,
        message: &MessageFrame,
        content_kind: Option<ContentKind>,
    ) -> Option<Shown> {
        let known = self.devices.get(&message.device?)?;
        let signature = fixed::<64>(&message.signature.as_ref()?.0)?;
        let header = message.header()?;
        let body = message
            .body
            .as_ref()
            .map(|body| body.0.clone())
            .unwrap_or_default();
        verify_message(&header, &body, &signature, &known.public).ok()?;
        let content = if header.encrypted {
            let plaintext = self
                .device
                .as_ref()?
                .open(&header, &body, &signature, &known.public)
                .ok()?;
            content_of(&plaintext, content_kind)
        } else {
            content_of(&body, content_kind)
        };
        let mine = self.account == Some(known.account);
        Some(shown(message, Some(known.account), mine, content, None))
    }

    /// Seals the profile under the chat's current key and sends it, keeping it as the one shown.
    fn send_chat_profile(&mut self, chat: Ulid, profile: ChatProfilePlain) {
        let Some(body) = self.keep_chat_profile(chat, profile) else {
            return;
        };
        let reference = reference();
        let frame = ClientFrame::ChatProfile {
            reference,
            chat,
            profile: body,
        };
        self.ask_done(frame, reference, Waiting::Done);
    }

    /// Seals the profile under the chat's profile key and keeps it as the one shown, handing back
    /// what goes up, which names its photo so the server keeps that file.
    fn keep_chat_profile(
        &mut self,
        chat: Ulid,
        profile: ChatProfilePlain,
    ) -> Option<ChatProfileBody> {
        let device = self.device.as_ref()?;
        let Ok(plain) = serde_json::to_vec(&profile) else {
            self.error("internal", "A profile could not be written");
            return None;
        };
        let (sealed, signature) = match device.seal_chat_profile(chat, None, &plain) {
            Ok(sealed) => sealed,
            Err(error) => {
                self.error("seal_failed", &error.to_string());
                return None;
            }
        };
        let photo = profile.photo.as_ref().map(|photo| photo.id);
        let state = self.chat(chat);
        let version = state.profile.as_ref().map_or(0, |(_, version)| *version);
        state.profile = Some((profile, version));
        self.dirty = true;
        Some(ChatProfileBody {
            sealed: Bytes(sealed),
            signature: Bytes(signature.to_vec()),
            photo,
        })
    }

    /// A profile from the server: checked against its device when that is known, opened, kept and
    /// shown. Its profile key is taken from the share beside it when this device has none, and one
    /// whose share is at an epoch this device cannot open yet waits until the chat is ready.
    fn chat_profile_in(&mut self, chat: Ulid, item: ChatProfileItem) {
        self.update_cached_chat(chat, |cached| cached.profile = Some(item.clone()));
        let Some(device) = self.device.as_mut() else {
            return;
        };
        if !device.has_chat_key(chat)
            && device
                .take_chat_key(chat, item.key_epoch, &item.key.0)
                .is_err()
        {
            self.chat(chat).profile_waiting = Some(item);
            return;
        }
        self.dirty = true;
        let Some(device) = self.device.as_ref() else {
            return;
        };
        if let (Some(known), Some(signature)) = (
            self.devices.get(&item.device),
            fixed::<64>(&item.signature.0),
        ) && crate::mls::verify_chat_profile(
            &known.public,
            &chat,
            None,
            &item.sealed.0,
            &signature,
        )
        .is_err()
        {
            return self.error(
                "bad_signature",
                "A chat's profile is not signed by its device",
            );
        }
        let opened = match device.open_chat_profile(chat, None, &item.sealed.0) {
            Ok(opened) => opened,
            Err(_) => {
                self.chat(chat).profile_waiting = Some(item);
                return;
            }
        };
        let Ok(profile) = serde_json::from_slice::<ChatProfilePlain>(&opened) else {
            return self.error("bad_profile", "A chat's profile could not be read");
        };
        let shown = ShownChatProfile {
            name: profile.name.clone(),
            bio: profile.bio.clone(),
            link_list: profile.link_list.clone(),
            rules: profile.rules.clone(),
            topic_list: profile.topic_list.clone(),
            photo: profile.photo.as_ref().map(|photo| ShownChatPhoto {
                id: photo.id,
                blurhash: photo.blurhash.clone(),
            }),
            version: item.version,
        };
        self.chat(chat).profile = Some((profile, item.version));
        self.dirty = true;
        self.event(Event::ChatProfile {
            chat,
            profile: shown,
        });
        // Sync may have brought the sealed topic profiles before this device could open the chat's
        // profile key. Apply the saved profiles as soon as the key is available.
        let topic_profiles: Vec<_> = self
            .chat_cache
            .iter()
            .find(|item| item.chat == chat)
            .into_iter()
            .flat_map(|item| &item.topic_setting_list)
            .filter_map(|item| Some((item.topic, item.profile.clone()?)))
            .collect();
        for (topic, profile) in topic_profiles {
            self.topic_profile_in(chat, topic, profile);
        }
    }

    /// Changes a group's or channel's name, bio and links, keeping its topics' names and photo.
    fn edit_chat_profile(&mut self, chat: Ulid, profile: ChatProfilePlain) {
        let mut profile = match checked_chat_profile(profile) {
            Ok(profile) => profile,
            Err(message) => return self.error("bad_profile", message),
        };
        if let Some((current, _)) = &self.chat(chat).profile {
            profile.topic_list = current.topic_list.clone();
            profile.photo = current.photo.clone();
        }
        self.send_chat_profile(chat, profile);
    }

    /// Seals a topic's profile under the chat's profile key and sends it, keeping it as the one
    /// shown. It names its photo, so the server keeps that file.
    fn send_topic_profile(&mut self, chat: Ulid, topic: Ulid, profile: TopicProfilePlain) {
        let Some(device) = self.device.as_ref() else {
            return;
        };
        let Ok(plain) = serde_json::to_vec(&profile) else {
            return self.error("internal", "A profile could not be written");
        };
        let (sealed, signature) = match device.seal_chat_profile(chat, Some(topic), &plain) {
            Ok(sealed) => sealed,
            Err(error) => return self.error("seal_failed", &error.to_string()),
        };
        let photo = profile.photo.as_ref().map(|photo| photo.id);
        let state = self.chat(chat);
        let version = state
            .topic_profiles
            .get(&topic)
            .map_or(0, |(_, version)| *version);
        state.topic_profiles.insert(topic, (profile, version));
        let reference = reference();
        let frame = ClientFrame::TopicProfile {
            reference,
            chat,
            topic,
            profile: Box::new(ChatProfileBody {
                sealed: Bytes(sealed),
                signature: Bytes(signature.to_vec()),
                photo,
            }),
        };
        self.ask_done(frame, reference, Waiting::Done);
    }

    /// A topic's sealed profile from the server: checked against its device when that is known,
    /// opened under the chat's profile key, kept and shown. One this device cannot open yet stays
    /// unshown until the next list brings it again.
    fn topic_profile_in(&mut self, chat: Ulid, topic: Ulid, item: TopicProfileItem) {
        let known = self
            .chats
            .get(&chat)
            .and_then(|state| state.topic_profiles.get(&topic))
            .map(|(_, version)| *version);
        if known == Some(item.version) {
            return;
        }
        let Some(device) = self.device.as_ref() else {
            return;
        };
        if let (Some(known), Some(signature)) = (
            self.devices.get(&item.device),
            fixed::<64>(&item.signature.0),
        ) && crate::mls::verify_chat_profile(
            &known.public,
            &chat,
            Some(topic),
            &item.sealed.0,
            &signature,
        )
        .is_err()
        {
            return self.error(
                "bad_signature",
                "A topic's profile is not signed by its device",
            );
        }
        let Ok(opened) = device.open_chat_profile(chat, Some(topic), &item.sealed.0) else {
            return;
        };
        let Ok(profile) = serde_json::from_slice::<TopicProfilePlain>(&opened) else {
            return self.error("bad_profile", "A topic's profile could not be read");
        };
        let shown = ShownTopicProfile {
            name: profile.name.clone(),
            bio: profile.bio.clone(),
            link_list: profile.link_list.clone(),
            rules: profile.rules.clone(),
            photo: profile.photo.as_ref().map(|photo| ShownChatPhoto {
                id: photo.id,
                blurhash: photo.blurhash.clone(),
            }),
            version: item.version,
        };
        self.chat(chat)
            .topic_profiles
            .insert(topic, (profile, item.version));
        self.event(Event::TopicProfile {
            chat,
            topic,
            profile: shown,
        });
    }

    /// Topics' settings as a `chats` entry lists them, every one this account may see; a live topic
    /// left out is hidden from it. One that was hidden and now shows again had its messages
    /// withheld, so the chat is synced from its start.
    fn topic_settings_in(&mut self, chat: Ulid, setting_list: Vec<TopicItem>) {
        let state = self.chat(chat);
        let listed: Vec<Ulid> = state
            .topics
            .as_ref()
            .map(|topics| topics.topic_list.clone())
            .unwrap_or_default();
        let unhidden: Vec<Ulid> = setting_list
            .iter()
            .map(|item| item.topic)
            .filter(|topic| state.hidden_topics.contains(topic))
            .collect();
        let newly_hidden = listed.iter().any(|topic| {
            state.topic_settings.contains_key(topic)
                && !setting_list.iter().any(|item| item.topic == *topic)
        });
        let mut profile_list = Vec::new();
        let mut settings = HashMap::with_capacity(setting_list.len());
        for mut item in setting_list {
            if let Some(profile) = item.profile.take() {
                profile_list.push((item.topic, profile));
            }
            settings.insert(item.topic, item);
        }
        state.hidden_topics = listed
            .into_iter()
            .filter(|topic| !settings.contains_key(topic))
            .collect();
        state.topic_settings = settings;
        let live: HashSet<Ulid> = state.topic_settings.keys().copied().collect();
        state.topic_profiles.retain(|topic, _| live.contains(topic));
        let hidden = state.hidden_topics.clone();
        self.cancel_downloads(|file| {
            file.attachment.chat == chat && file.topic.is_some_and(|topic| hidden.contains(&topic))
        });
        for (topic, profile) in profile_list {
            self.topic_profile_in(chat, topic, profile);
        }
        if newly_hidden || !unhidden.is_empty() {
            self.chat(chat).refill.extend(unhidden);
            self.refresh_topic_archive(chat, None);
        }
    }

    /// One topic's settings, pushed live. One hidden from this account comes with nothing else and
    /// is dropped; one shown again after that syncs the chat from its start.
    fn topic_in(&mut self, chat: Ulid, mut item: TopicItem) {
        let hidden_from_me =
            item.options.hidden && item.mod_list.is_empty() && item.profile.is_none();
        self.update_cached_chat(chat, |cached| {
            cached
                .topic_setting_list
                .retain(|old| old.topic != item.topic);
            if hidden_from_me {
                if cached.last_content.as_ref().and_then(|row| row.topic) == Some(item.topic) {
                    cached.last_content = None;
                    cached.last_content_seq = None;
                }
            } else {
                cached.topic_setting_list.push(item.clone());
            }
        });
        let state = self.chat(chat);
        let profile = item.profile.take();
        let shown_again = !hidden_from_me && state.hidden_topics.remove(&item.topic);
        let newly_hidden = hidden_from_me && !state.hidden_topics.contains(&item.topic);
        if hidden_from_me {
            state.hidden_topics.insert(item.topic);
            state.topic_settings.remove(&item.topic);
            state.topic_profiles.remove(&item.topic);
        } else {
            state.topic_settings.insert(item.topic, item.clone());
        }
        self.event(Event::TopicOptions {
            chat,
            topic: item.topic,
            options: item.options,
            mod_list: item.mod_list,
        });
        if let Some(profile) = profile {
            self.topic_profile_in(chat, item.topic, profile);
        }
        if shown_again {
            self.chat(chat).refill.insert(item.topic);
        }
        if newly_hidden {
            self.cancel_downloads(|file| {
                file.attachment.chat == chat && file.topic == Some(item.topic)
            });
        }
        if shown_again || newly_hidden {
            self.refresh_topic_archive(chat, None);
        }
    }

    fn refresh_topic_archive(&mut self, chat: Ulid, legacy_since: Option<i64>) {
        if self.storage.is_some() {
            self.chat(chat).refresh_archive = true;
            self.dirty = true;
            self.start_sync(Some(chat), None);
        } else {
            self.start_sync(Some(chat), legacy_since);
        }
    }

    /// Saves the reviewed topic list before applying any requested names.
    fn set_topics(
        &mut self,
        chat: Ulid,
        on: bool,
        topic_list: Vec<TopicName>,
        expected_topics: Option<Vec<Ulid>>,
    ) {
        let mut named = Vec::with_capacity(topic_list.len());
        for (place, topic) in topic_list.into_iter().enumerate() {
            let name = topic.name.trim().to_string();
            let length = name.chars().count();
            if length == 0 || length > TOPIC_NAME_CHARS {
                return self.error("bad_topic", "A topic's name is 1 to 32 characters");
            }
            named.push(TopicName {
                id: topic.id,
                name,
                place: place as u64,
            });
        }
        let topics = TopicsBody {
            on,
            topic_list: named.iter().map(|topic| topic.id).collect(),
        };
        let expected_topics = expected_topics.unwrap_or_else(|| {
            self.chat(chat)
                .topics
                .as_ref()
                .map(|old| old.topic_list.clone())
                .unwrap_or_default()
        });
        let removed = expected_topics
            .iter()
            .any(|topic| !topics.topic_list.contains(topic));
        let reference = reference();
        let frame = ClientFrame::Topics {
            reference,
            chat,
            topics,
            expected_topics,
        };
        self.ask_done(
            frame,
            reference,
            Waiting::TopicsSaved {
                chat,
                on,
                topic_list: named,
                removed,
            },
        );
    }

    fn rename_topics(&mut self, chat: Ulid, named: &[TopicName]) {
        let mut edits = Vec::new();
        for topic in named {
            if let Some((current, _)) = self
                .chats
                .get(&chat)
                .and_then(|state| state.topic_profiles.get(&topic.id))
                && current
                    .name
                    .as_deref()
                    .is_some_and(|name| name != topic.name)
            {
                let mut updated = current.clone();
                updated.name = Some(topic.name.clone());
                edits.push((topic.id, updated));
            }
        }
        for (topic, updated) in edits {
            self.send_topic_profile(chat, topic, updated);
        }
    }

    /// The live topics with the names the profile gives them.
    fn named_topics(&self, chat: Ulid, topic_list: &[Ulid]) -> Vec<TopicName> {
        let state = self.chats.get(&chat);
        let profile = state.and_then(|state| state.profile.as_ref());
        let mut named = Vec::with_capacity(topic_list.len());
        for (place, id) in topic_list.iter().enumerate() {
            let name = state
                .and_then(|state| state.topic_profiles.get(id))
                .and_then(|(profile, _)| profile.name.clone())
                .or_else(|| {
                    profile
                        .and_then(|(profile, _)| {
                            profile.topic_list.iter().find(|topic| topic.id == *id)
                        })
                        .map(|topic| topic.name.clone())
                })
                .unwrap_or_default();
            named.push(TopicName {
                id: *id,
                name,
                place: place as u64,
            });
        }
        named
    }

    /// Seen up to a message inside a topic or a thread, sent at once with no retry, as the main
    /// list's position is the one counted for the chat.
    fn seen_in_place(
        &mut self,
        chat: Ulid,
        up_to_seq: u64,
        topic: Option<Ulid>,
        thread: Option<u64>,
    ) {
        let reference = reference();
        let frame = ClientFrame::Seen {
            reference,
            chat,
            up_to_seq,
            client_seen_at: self.now,
            topic,
            thread_seq: thread,
        };
        self.ask(frame, reference, Waiting::Done);
    }

    // ---------------------------------------------------------------------------------------------
    // Calls
    // ---------------------------------------------------------------------------------------------

    /// Hands the platform's call code where to connect and the current key. Leaves any other call
    /// first, as there is one at a time.
    fn join_call(&mut self, chat: Ulid, call_seq: u64, record: bool) {
        let Some(device) = self.device.as_ref() else {
            return self.error("no_device", "This client has no device");
        };
        let (key, index_list) = match device.call_key(chat, call_seq) {
            Ok(found) => found,
            Err(_) => return self.error("not_joined", "This device is not in the chat yet"),
        };
        if let Some(call) = self.call.take() {
            self.out.push(Output::LeaveCall { chat: call.chat });
        }
        self.call = Some(ActiveCall {
            chat,
            call_seq,
            epoch: key.epoch,
            consent: record,
            recording: false,
            recording_n: 0,
            saved_keys: HashSet::new(),
            pending_keys: HashMap::new(),
        });
        let bearer = self.bearer();
        let consent = if record { "?record=true" } else { "" };
        self.out.push(Output::JoinCall {
            chat,
            call_seq,
            path: format!("/api/v1/calls/{chat}/{call_seq}/moq{consent}"),
            bearer,
            key,
            index_list,
        });
    }

    /// A new epoch in the joined call's chat means a new key, for sealing and opening.
    fn rekey_call(&mut self) {
        let (Some(call), Some(device)) = (self.call.as_mut(), self.device.as_ref()) else {
            return;
        };
        let Ok(epoch) = device.epoch(call.chat) else {
            return;
        };
        if epoch == call.epoch {
            return;
        }
        let Ok((key, index_list)) = device.call_key(call.chat, call.call_seq) else {
            return;
        };
        call.epoch = key.epoch;
        let chat = call.chat;
        self.out.push(Output::CallKey {
            chat,
            key,
            index_list,
        });
        self.save_call_key();
    }

    fn save_call_key(&mut self) {
        let (Some(call), Some(device)) = (self.call.as_mut(), self.device.as_ref()) else {
            return;
        };
        if !call.consent || !call.recording || call.saved_keys.contains(&call.epoch) {
            return;
        }
        let (chat, call_seq, epoch) = (call.chat, call.call_seq, call.epoch);
        if let std::collections::hash_map::Entry::Vacant(slot) = call.pending_keys.entry(epoch) {
            let Ok((key, index_list)) = device.call_key(chat, call_seq) else {
                return;
            };
            let proof = RecordingKey {
                secret: key.secret.clone(),
                index_list,
            };
            let mut header =
                call_text_header(chat, device.record().device, call_seq, epoch, self.now);
            header.content_kind = Some(ContentKind::Call);
            let Ok(plain) = serde_json::to_vec(&proof).map(zeroize::Zeroizing::new) else {
                return;
            };
            let Ok((body, signature)) = device.seal(&header, &plain) else {
                return;
            };
            slot.insert(CallText {
                body: Bytes(body),
                signature: Bytes(signature.to_vec()),
                epoch,
                client_at: self.now,
            });
        }
        self.send_call_keys();
    }

    fn send_call_keys(&mut self) {
        let Some(call) = self.call.as_ref() else {
            return;
        };
        let (chat, call_seq) = (call.chat, call.call_seq);
        let waiting = self
            .waiting
            .values()
            .filter_map(|waiting| match waiting {
                Waiting::RecordingKey {
                    chat: active,
                    call_seq: seq,
                    epoch,
                } if *active == chat && *seq == call_seq => Some(*epoch),
                _ => None,
            })
            .collect::<HashSet<_>>();
        let keys = call
            .pending_keys
            .values()
            .filter(|key| !waiting.contains(&key.epoch))
            .cloned()
            .collect::<Vec<_>>();
        for key in keys {
            let reference = reference();
            let epoch = key.epoch;
            self.ask(
                ClientFrame::CallEvent {
                    reference,
                    chat,
                    call_seq,
                    kind: CallEventKind::RecordingKey,
                    sealed: Some(key),
                },
                reference,
                Waiting::RecordingKey {
                    chat,
                    call_seq,
                    epoch,
                },
            );
        }
    }

    fn call_key_saved(&mut self, chat: Ulid, call_seq: u64, epoch: u64) {
        if let Some(call) = self
            .call
            .as_mut()
            .filter(|call| call.chat == chat && call.call_seq == call_seq)
        {
            call.pending_keys.remove(&epoch);
            call.saved_keys.insert(epoch);
        }
    }

    /// Seals text for the joined call, signed with `call_seq` in its header so it can never pass
    /// for a chat message.
    fn call_text(&mut self, chat: Ulid, call_seq: u64, mut text: Secret) {
        if !self
            .call
            .as_ref()
            .is_some_and(|call| call.chat == chat && call.call_seq == call_seq)
        {
            return self.error("not_in_call", "Join the call before writing in it");
        }
        let Some(device) = self.device.as_ref() else {
            return self.error("no_device", "This client has no device");
        };
        let Ok(epoch) = device.epoch(chat) else {
            return self.error("not_joined", "This device is not in the chat yet");
        };
        let header = call_text_header(chat, device.record().device, call_seq, epoch, self.now);
        let mut plain = serde_json::Map::new();
        plain.insert(
            "text".to_string(),
            serde_json::Value::String(std::mem::take(&mut text.0)),
        );
        let plaintext = match serde_json::to_vec(&plain) {
            Ok(plaintext) => zeroize::Zeroizing::new(plaintext),
            Err(_) => return self.error("internal", "Could not write the text"),
        };
        let (body, signature) = match device.seal(&header, &plaintext) {
            Ok(sealed) => sealed,
            Err(_) => return self.error("seal_failed", "Could not seal the text"),
        };
        self.out.push(Output::CallText {
            chat,
            call_seq,
            frame: CallText {
                client_at: header.client_sent_at,
                epoch,
                signature: Bytes(signature.to_vec()),
                body: Bytes(body),
            },
        });
    }

    /// Shows one thing that happened inside a call, once, opening text with the chat's keys. Text
    /// from a device not yet known waits for one fresh device list, as messages do.
    fn call_event(&mut self, event: CallEvent) {
        self.call_event_with(event, true);
    }

    fn call_event_with(&mut self, event: CallEvent, wait_device: bool) {
        if wait_device
            && event.kind == CallEventKind::Text
            && !self.devices.contains_key(&event.device)
            && !self
                .call_events_shown
                .contains(&(event.chat, event.call_seq, event.n))
        {
            let chat = event.chat;
            self.chat(chat).unknown_calls.push(event);
            return self.devices_of(chat);
        }
        if !self
            .call_events_shown
            .insert((event.chat, event.call_seq, event.n))
        {
            return;
        }
        let shown = self.shown_call_event(&event);
        self.event(Event::CallEvent { event: shown });
    }

    fn open_call_archive(&mut self, chat: Ulid, call_seq: u64, mut call_list: Vec<CallEvent>) {
        self.opening_call = None;
        call_list.retain(|event| event.chat == chat && event.call_seq == call_seq);
        call_list.sort_unstable_by_key(|event| event.n);
        call_list.dedup_by_key(|event| event.n);
        if call_list
            .iter()
            .any(|event| !self.devices.contains_key(&event.device))
        {
            self.opening_call = Some((chat, call_seq, call_list));
            self.devices_of(chat);
        } else {
            self.show_call_archive(chat, call_seq, &call_list);
        }
    }

    fn finish_call_archive(&mut self, chat: Ulid) {
        if self
            .opening_call
            .as_ref()
            .is_some_and(|(waiting, ..)| *waiting == chat)
            && let Some((_, call_seq, call_list)) = self.opening_call.take()
        {
            self.show_call_archive(chat, call_seq, &call_list);
        }
    }

    fn show_call_archive(&mut self, chat: Ulid, call_seq: u64, call_list: &[CallEvent]) {
        let removed = call_list
            .iter()
            .any(|event| event.kind == CallEventKind::RecordingRemoved);
        let key_list = call_list
            .iter()
            .filter(|event| !removed && event.kind == CallEventKind::RecordingKey)
            .filter_map(|event| {
                let epoch = event.epoch?;
                let plain = self
                    .open_call_body(event, self.devices.get(&event.device).copied())
                    .ok()??;
                let key: RecordingKey = serde_json::from_slice(&plain).ok()?;
                (key.secret.0.len() == BASE_LEN).then_some((epoch, key))
            })
            .collect();
        self.out.push(Output::RecordingKeys {
            chat,
            call_seq,
            key_list,
        });
        let event_list = call_list
            .iter()
            .map(|event| self.shown_call_event(event))
            .collect();
        self.event(Event::CallArchive {
            chat,
            call_seq,
            event_list,
        });
    }

    fn shown_call_event(&mut self, event: &CallEvent) -> ShownCallEvent {
        let known = self.devices.get(&event.device).copied();
        let account = known.map(|known| known.account);
        let mut shown = ShownCallEvent {
            chat: event.chat,
            call_seq: event.call_seq,
            n: event.n,
            kind: event.kind,
            device: event.device,
            account,
            mine: account.is_some() && account == self.account,
            at: event.server_at,
            sent_at: event.client_at,
            outcome: event.outcome,
            text: None,
            problem: None,
        };
        if event.kind == CallEventKind::Text {
            let opened = self.open_call_text(event, known);
            match opened {
                Ok(text) => shown.text = text,
                Err(problem) => shown.problem = Some(problem),
            }
        }
        shown
    }

    fn open_call_text(
        &self,
        event: &CallEvent,
        known: Option<KnownDevice>,
    ) -> Result<Option<Secret>, Problem> {
        Ok(self
            .open_call_body(event, known)?
            .and_then(|plain| content_of(&plain, None).text))
    }

    fn open_call_body(
        &self,
        event: &CallEvent,
        known: Option<KnownDevice>,
    ) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, Problem> {
        let Some(known) = known else {
            return Err(Problem::UnknownDevice);
        };
        let signature = match &event.signature {
            Some(signature) => fixed::<64>(&signature.0),
            None => None,
        };
        let (Some(header), Some(signature), Some(body)) = (event.header(), signature, &event.body)
        else {
            return Err(Problem::Malformed);
        };
        if verify_message(&header, &body.0, &signature, &known.public).is_err() {
            return Err(Problem::BadSignature);
        }
        let Some(own) = self.device.as_ref() else {
            return Ok(None);
        };
        match own.open(&header, &body.0, &signature, &known.public) {
            Ok(plaintext) => Ok(Some(plaintext)),
            Err(_) => Ok(None),
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Frames
    // ---------------------------------------------------------------------------------------------

    fn receive_frame(&mut self, frame: ServerFrame) {
        if self.storage.is_some() && self.device.is_some() {
            let durable = match &frame {
                ServerFrame::Welcome { chat, .. } | ServerFrame::ProfileKeys { chat, .. } => {
                    Some((InboxPriority::Keys, Some(*chat)))
                }
                ServerFrame::Revoked { .. } => Some((InboxPriority::Keys, None)),
                ServerFrame::ChatOptions { chat, .. }
                | ServerFrame::ChatProfile { chat, .. }
                | ServerFrame::Draft { chat, .. }
                | ServerFrame::Findable { chat, .. }
                | ServerFrame::Invitation { chat, .. }
                | ServerFrame::Marks { chat, .. }
                | ServerFrame::Topic { chat, .. }
                | ServerFrame::Topics { chat, .. } => Some((InboxPriority::Update, Some(*chat))),
                ServerFrame::JoinRequest(request) => {
                    Some((InboxPriority::Update, Some(request.chat)))
                }
                ServerFrame::ChatFolders(_)
                | ServerFrame::Kv {
                    reference: None, ..
                }
                | ServerFrame::Profile { .. } => Some((InboxPriority::Update, None)),
                ServerFrame::Chats {
                    reference,
                    message_list,
                    ..
                } if matches!(self.waiting.get(reference), Some(Waiting::Sync { .. })) => {
                    Some((self.inbox_row_priority(message_list), None))
                }
                ServerFrame::Sent { reference, .. }
                | ServerFrame::DirectCreated { reference, .. }
                | ServerFrame::Done { reference, .. }
                | ServerFrame::Refused { reference, .. }
                | ServerFrame::FolderId { reference, .. }
                | ServerFrame::Kv {
                    reference: Some(reference),
                    ..
                } => {
                    let waiting = self.waiting.get(reference);
                    match waiting {
                        None if self.management_local(*reference).is_some()
                            || self.in_flight.iter().any(|(&local, attempt)| {
                                attempt.frame.reference == *reference
                                    && self.outbox(local).is_some()
                            }) =>
                        {
                            Some((InboxPriority::Result, None))
                        }
                        None
                        | Some(
                            Waiting::Transient
                            | Waiting::Presence
                            | Waiting::RecordingKey { .. }
                            | Waiting::Members
                            | Waiting::ScriptClaim { .. }
                            | Waiting::Sync { .. }
                            | Waiting::Range { .. },
                        ) => None,
                        Some(Waiting::Content { local, .. })
                            if self.in_flight.get(local).is_some_and(|flight| {
                                flight.frame.content_kind == Some(ContentKind::Call)
                            }) =>
                        {
                            None
                        }
                        _ => Some((InboxPriority::Result, None)),
                    }
                }
                _ => None,
            };
            if let Some((priority, chat)) = durable {
                return self.save_inbox(InboxPayload::Frame(Box::new(frame)), priority, chat, None);
            }
        }
        self.frame(frame, None);
    }

    fn process_saved_frame(&mut self, frame: ServerFrame, record: InboxRecord) {
        if matches!(
            frame,
            ServerFrame::Chats { .. } | ServerFrame::Revoked { .. }
        ) {
            return self.frame(frame, Some(record));
        }
        self.consume_frame(record);
        if let Some(reference) = frame.reference()
            && let Some(local) = self.management_local(reference)
        {
            return self.apply_outbox_frame(local, frame, true);
        }
        if let ServerFrame::Refused { reference, .. } = &frame
            && !self.waiting.contains_key(reference)
            && let Some((local, attempt)) = self
                .in_flight
                .iter()
                .find(|(_, attempt)| attempt.frame.reference == *reference)
        {
            self.waiting.insert(*reference, attempt.waiting(*local));
        }
        self.frame(frame, None);
    }

    fn management_local(&self, id: Ulid) -> Option<u64> {
        self.storage
            .as_ref()?
            .outbox
            .iter()
            .find_map(|(&local, entry)| {
                entry
                    .payload
                    .management
                    .front()
                    .is_some_and(|attempt| {
                        matches!(attempt, ManagementAttempt::Frame { .. }) && attempt.id() == id
                    })
                    .then_some(local)
            })
    }

    fn apply_outbox_frame(&mut self, local: u64, frame: ServerFrame, confirmed_attempt: bool) {
        if let ServerFrame::Refused {
            reference,
            code,
            seconds,
            ..
        } = &frame
        {
            self.waiting.remove(reference);
            if let Some(seconds) = seconds {
                return self.retry_management(local, code.clone(), Some(*seconds));
            }
            if code == "internal" {
                return self.wait_for_outbox_evidence(local);
            }
        }
        let Some(entry) = self
            .storage
            .as_mut()
            .and_then(|storage| storage.outbox.get_mut(&local))
        else {
            return;
        };
        let Some(ManagementAttempt::Frame {
            id,
            frame: sent,
            waiting,
            ..
        }) = entry.payload.management.pop_front()
        else {
            return;
        };
        entry.payload.status = OutboxStatus::Attempting;
        let rules_seen = if confirmed_attempt
            && matches!(frame, ServerFrame::Done { .. })
            && let OutboxIntent::User { command, .. } = &entry.payload.intent
        {
            match (command.as_ref(), sent.as_ref()) {
                (
                    Command::ChatProfile {
                        rules: Some(rules), ..
                    },
                    ClientFrame::ChatProfile { chat, .. },
                ) if !rules.trim().is_empty() => Some(RulesSeen {
                    chat: *chat,
                    topic: None,
                }),
                (
                    Command::TopicProfile {
                        rules: Some(rules), ..
                    },
                    ClientFrame::TopicProfile { chat, topic, .. },
                ) if !rules.trim().is_empty() => Some(RulesSeen {
                    chat: *chat,
                    topic: Some(*topic),
                }),
                (
                    Command::CreateTopic {
                        rules: Some(rules), ..
                    },
                    ClientFrame::CreateTopic { topic, .. },
                ) if !rules.trim().is_empty() => Some(RulesSeen {
                    chat: topic.chat,
                    topic: Some(topic.topic),
                }),
                _ => None,
            }
        } else {
            None
        };
        self.waiting.remove(&id);
        self.building_outbox = Some(local);
        match (&frame, &waiting) {
            (ServerFrame::FolderId { folder, .. }, Waiting::OutboxId { draft }) => {
                entry.payload.allocated.insert(*draft, *folder);
                self.set_outbox_status(local, OutboxStatus::Queued);
            }
            (ServerFrame::Refused { code, .. }, _) => {
                if code == "already_member"
                    && let ClientFrame::Invite { chat, account, .. } = sent.as_ref()
                    && self.finish_suggestion_invitation(*chat, *account, true)
                {
                    self.building_outbox = None;
                    return;
                }
                if code == "topics_changed"
                    && let ClientFrame::Topics { chat, .. } = sent.as_ref()
                {
                    self.start_sync(Some(*chat), self.since);
                }
                if matches!(
                    waiting,
                    Waiting::KvSet | Waiting::CreatedGroup { .. } | Waiting::CreatedDirect { .. }
                ) {
                    self.waiting.insert(id, waiting);
                    self.frame(frame.clone(), None);
                }
                self.set_outbox_status(local, OutboxStatus::Failed { code: code.clone() });
            }
            (ServerFrame::Done { .. }, Waiting::Folders { folders }) => {
                let after = entry.payload.after_folders.take();
                self.folders_listed(folders.clone());
                if let Some((chat, ack)) = after {
                    self.send_ack(chat, ack);
                }
            }
            (ServerFrame::Kv { version, .. }, Waiting::KvSet) => {
                if let ClientFrame::KvSet { change, .. } = sent.as_ref()
                    && self.kv_version.is_none_or(|current| current <= *version)
                {
                    apply_change(&mut self.kv, &change.set, &change.remove);
                    self.show_kv();
                }
                self.waiting.insert(id, waiting);
                self.frame(frame, None);
            }
            (
                ServerFrame::Done { .. }
                | ServerFrame::DirectCreated { .. }
                | ServerFrame::FolderId { .. },
                _,
            ) => {
                self.waiting.insert(id, waiting);
                self.frame(frame, None);
            }
            _ => self.set_outbox_status(local, OutboxStatus::OutcomeUnknown),
        }
        if (confirmed_attempt || matches!(sent.as_ref(), ClientFrame::ChatRole { .. }))
            && let Some(progress) = self
                .outbox(local)
                .filter(|entry| entry.payload.status == OutboxStatus::Attempting)
                .and_then(|entry| entry.payload.chat_suggestion)
        {
            match (progress.step, sent.as_ref()) {
                (ChatSuggestionStep::Create, ClientFrame::CreateGroup { .. }) => {
                    self.advance_chat_suggestion(
                        local,
                        ChatSuggestionStep::Create,
                        ChatSuggestionStep::AddMember,
                    );
                }
                (ChatSuggestionStep::Invite, ClientFrame::Invite { .. }) => {
                    self.advance_chat_suggestion(
                        local,
                        ChatSuggestionStep::Invite,
                        ChatSuggestionStep::WaitForInvitation,
                    );
                    self.set_outbox_status(local, OutboxStatus::WaitingForInvitation);
                }
                (ChatSuggestionStep::SetModerator, ClientFrame::ChatRole { .. }) => {
                    self.advance_chat_suggestion(
                        local,
                        ChatSuggestionStep::SetModerator,
                        ChatSuggestionStep::Acknowledge,
                    );
                }
                _ => {}
            }
        }
        self.building_outbox = None;
        self.finish_management(local);
        if let Some(marker) = rules_seen
            && let Some(storage) = self.storage.as_mut()
            && storage
                .outbox
                .get(&local)
                .is_some_and(|entry| matches!(entry.payload.status, OutboxStatus::Succeeded { .. }))
        {
            storage.rules_seen.push(marker);
        }
    }

    fn consume_frame(&mut self, record: InboxRecord) {
        if let Some(storage) = self.storage.as_mut() {
            storage
                .consumed
                .insert(record.order, (record, ArchiveRows::default()));
            self.dirty = true;
        }
    }

    fn frame(&mut self, frame: ServerFrame, inbox: Option<InboxRecord>) {
        if let Some(reference) = frame.reference()
            && let Some(tag) = self.untag(TagKey::Frame(reference))
        {
            self.tagging = Some(tag);
        }
        match frame {
            ServerFrame::ChatEvent(event) => {
                let last = SyncPosition {
                    at: event.server_at,
                    chat: event.chat,
                    seq: 0,
                    n: event.n,
                };
                let rows = ArchiveRows {
                    chat_event_list: vec![*event],
                    ..ArchiveRows::default()
                };
                self.save_rows(rows, Some(last), None);
            }
            ServerFrame::Members {
                reference,
                chat,
                member_list,
            } => {
                if self.waiting.remove(&reference).is_some() {
                    self.know(member_list.iter().map(|item| item.account));
                    self.event(Event::Members { chat, member_list });
                }
            }
            ServerFrame::Topics { chat, topics } => {
                let topic_list = self.named_topics(chat, &topics.topic_list);
                let on = topics.on;
                self.cache_topics(chat, on, &topics.topic_list);
                let state = self.chat(chat);
                // A removed topic's messages were wiped with no delete sent, so this chat is synced
                // to drop them from the archive at once.
                let removed = state.topics.as_ref().is_some_and(|old| {
                    old.topic_list
                        .iter()
                        .any(|topic| !topics.topic_list.contains(topic))
                });
                state.topics = Some(topics);
                self.dirty = true;
                if removed {
                    let since = self.chat(chat).known_at.or(self.since);
                    self.refresh_topic_archive(chat, since);
                }
                self.event(Event::Topics {
                    chat,
                    on,
                    topic_list,
                });
            }
            ServerFrame::ChatProfile { chat, profile } => self.chat_profile_in(chat, profile),
            ServerFrame::Topic { chat, item } => self.topic_in(chat, *item),
            ServerFrame::ChatOptions { chat, options } => {
                self.show_chat_options(chat, options);
            }
            ServerFrame::Findable { chat, findable } => {
                let findable = match (findable.findable, findable.name) {
                    (true, Some(name)) => Some(FindableItem {
                        name,
                        bio: findable.bio,
                    }),
                    _ => None,
                };
                self.show_findable(chat, findable);
            }
            ServerFrame::JoinRequest(request) => {
                if Some(request.account) == self.account {
                    self.asked(*request);
                } else {
                    self.know([request.account]);
                    self.event(Event::JoinRequest { request: *request });
                }
            }
            ServerFrame::Invitation { chat, invitation } => {
                match invitation {
                    Some(invitation) => self.invitation_in(invitation),
                    None => {
                        self.invitations.remove(&chat);
                        self.dirty = true;
                        self.event(Event::Invitation { chat, invitation: None });
                    }
                }
            }
            ServerFrame::Features {
                ping_after,
                ping_every,
                ping_timeout,
            } => {
                let seconds =
                    |value: u64| i64::try_from(value.saturating_mul(1000)).unwrap_or(i64::MAX);
                self.ping = Some((
                    seconds(ping_after),
                    seconds(ping_every),
                    seconds(ping_timeout),
                ));
                self.send_call_keys();
            }
            ServerFrame::Sent {
                reference,
                seq,
                server_saved_at,
            } => {
                if let Some(Waiting::Content { local, .. } | Waiting::Commit { local, .. }) =
                    self.waiting.remove(&reference)
                {
                    self.keep_own(local, seq, server_saved_at);
                } else if self.storage.is_some()
                    && let Some(local) = self.in_flight.iter().find_map(|(local, flight)| {
                        (flight.frame.reference == reference).then_some(*local)
                    })
                {
                    // A saved success still identifies this live attempt after socket close.
                    self.keep_own(local, seq, server_saved_at);
                }
            }
            ServerFrame::DirectCreated { reference, chat, .. } => {
                if let Some(Waiting::CreatedDirect { peer, candidate }) = self.waiting.remove(&reference) {
                    self.open_direct(peer, chat, Some(candidate));
                }
            }
            ServerFrame::Done { reference } => {
                if let Some(waiting) = self.waiting.remove(&reference) {
                    self.done(waiting);
                }
            }
            ServerFrame::Refused {
                reference,
                code,
                message,
                version,
                kv_list,
                account_list,
                seconds,
                ..
            } => match self.waiting.remove(&reference) {
                Some(Waiting::KvSet) => self.kv_refused(&code, &message, version, kv_list),
                Some(Waiting::Content { local, .. } | Waiting::Commit { local, .. })
                    if code == "internal" && self.outbox(local).is_some() =>
                {
                    self.wait_for_outbox_evidence(local);
                }
                Some(Waiting::Content { chat, local }) if seconds.is_some() => {
                    self.fail_waiting(chat, local, &code, seconds);
                }
                Some(Waiting::Commit { chat, local, plan })
                    if code == "invite_needed" && account_list.is_some() =>
                {
                    let durable = self.outbox(local).is_some();
                    if durable {
                        self.set_outbox_status(local, OutboxStatus::Queued);
                        if let Some(entry) = self
                            .storage
                            .as_mut()
                            .and_then(|store| store.outbox.get_mut(&local))
                        {
                            entry.payload.key_plan = None;
                        }
                        self.building_outbox = Some(local);
                    }
                    self.invite_needed(chat, local, plan, account_list.unwrap_or_default());
                    self.building_outbox = None;
                    if durable
                        && self.outbox(local).is_some_and(|entry| {
                            entry.payload.key_plan.is_none() && entry.payload.management.is_empty()
                        })
                    {
                        self.set_outbox_status(
                            local,
                            OutboxStatus::Failed {
                                code: "invite_unavailable".to_string(),
                            },
                        );
                    }
                }
                Some(waiting) => self.refused(waiting, &code, &message),
                None => {}
            },
            ServerFrame::Presence(presence) => self.presence_shown(*presence),
            ServerFrame::PresenceOf {
                reference,
                presence,
            } => {
                if self.waiting.remove(&reference).is_some() {
                    self.presence_shown(presence);
                }
            }
            ServerFrame::Kv {
                reference,
                version,
                kv_list,
                from,
                set,
                remove,
            } => match reference {
                Some(reference) => match self.waiting.remove(&reference) {
                    Some(Waiting::Kv) => self.kv_answered(version, kv_list),
                    Some(Waiting::KvSet) => {
                        self.kv_version = Some(version);
                        self.kv_flight = None;
                        self.dirty = true;
                        if self.kv_ready {
                            self.send_kv();
                        } else {
                            self.ask_kv(self.kv_version);
                        }
                    }
                    _ => {}
                },
                None => self.kv_pushed(
                    from,
                    version,
                    set.unwrap_or_default(),
                    remove.unwrap_or_default(),
                ),
            },
            ServerFrame::ScriptClaimState { reference, chat, seq, claim } => {
                if reference.is_none_or(|reference| matches!(
                    self.waiting.remove(&reference),
                    Some(Waiting::ScriptClaim { chat: asked, seq: wanted }) if asked == chat && wanted == seq
                )) {
                    #[cfg(feature = "script")]
                    if claim.as_ref().is_some_and(|claim| {
                        claim.action == ScriptClaimAction::Run
                            && self.device.as_ref().is_some_and(|device| device.record().device == claim.device)
                    }) {
                        self.script_claims.insert((chat, seq));
                    } else {
                        self.script_claims.remove(&(chat, seq));
                    }
                    self.event(Event::ScriptClaimState { chat, seq, claim });
                }
            }
            ServerFrame::OwnershipOfferState { reference, chat, seq, state, joined_list } => {
                if let Some(reference) = reference
                    && !matches!(self.waiting.remove(&reference), Some(Waiting::Done))
                {
                    return;
                }
                self.event(Event::OwnershipOfferState { chat, seq, state, joined_list });
            }
            ServerFrame::Message(message) => self.live(*message),
            ServerFrame::MessageRange {
                reference,
                chat,
                message_list,
                more,
            } => self.range_page(reference, chat, message_list, more),
            ServerFrame::Chats {
                reference,
                chat_list,
                message_list,
                call_list,
                more,
                chat_folders,
                chat_event_list,
                asked_list,
                invitation_list,
            } => {
                let rows = ArchiveRows {
                    message_list,
                    call_list,
                    chat_event_list,
                    ..ArchiveRows::default()
                };
                // A saved reply from a previous connection still has archive data. Its list is
                // refreshed by current sync and its request id cannot advance that sync.
                if self.storage.is_some()
                    && !matches!(self.waiting.get(&reference), Some(Waiting::Sync { .. }))
                {
                    return self.synced(reference, chat_list, rows, more, inbox);
                }
                if let Some(folders) = chat_folders {
                    self.folders_listed(folders);
                }
                // Pending requests and invitations come whole with the first page only, so one shown
                // before and no longer listed, expired or its chat removed meanwhile, is shown gone.
                // An invitation being accepted stays: the server dropped it, and the join still
                // carries its signature.
                let first = matches!(self.waiting.get(&reference), Some(Waiting::Sync { .. }))
                    && self.sync_run.as_ref().is_some_and(|run| run.first);
                if first {
                    let gone: Vec<RequestItem> = self
                        .own_requests
                        .values()
                        .filter(|item| !asked_list.iter().any(|listed| listed.chat == item.chat))
                        .cloned()
                        .collect();
                    for mut request in gone {
                        request.state = RequestState::Gone;
                        self.asked(request);
                    }
                    let gone: Vec<Ulid> = self
                        .invitations
                        .keys()
                        .filter(|chat| {
                            !invitation_list.iter().any(|listed| listed.chat == **chat)
                                && !self.chats.get(*chat).is_some_and(|state| state.joining)
                        })
                        .copied()
                        .collect();
                    for chat in gone {
                        self.invitations.remove(&chat);
                        self.dirty = true;
                        self.event(Event::Invitation {
                            chat,
                            invitation: None,
                        });
                    }
                }
                for request in asked_list {
                    self.asked(request);
                }
                for invitation in invitation_list {
                    self.invitation_in(invitation);
                }
                self.synced(reference, chat_list, rows, more, inbox)
            }
            ServerFrame::Welcome { id, chat, body } => self.welcome(id, chat, &body.0),
            ServerFrame::Typing {
                chat,
                account,
                on,
                topic,
                thread_seq,
            } => self.event(Event::Typing {
                chat,
                account,
                on,
                topic,
                thread: thread_seq,
            }),
            ServerFrame::Marks { chat, mark } => {
                self.update_cached_chat(chat, |item| {
                    if let Some(old) = item
                        .mark_list
                        .iter_mut()
                        .find(|old| old.account == mark.account)
                    {
                        old.received_seq = old.received_seq.max(mark.received_seq);
                        old.seen_seq = old.seen_seq.max(mark.seen_seq);
                    } else {
                        item.mark_list.push(mark.clone());
                    }
                });
                self.event(Event::Marks { chat, mark });
            }
            ServerFrame::Draft { chat, draft } => {
                self.update_cached_chat(chat, |item| item.draft = draft.clone());
                self.show_draft(chat, draft);
            }
            ServerFrame::ChatFolders(folders) => self.folders_listed(*folders),
            ServerFrame::FolderId { reference, folder } => match self.waiting.remove(&reference) {
                Some(Waiting::FolderId) => self.event(Event::FolderId { folder }),
                Some(Waiting::SuggestionFolder {
                    chat,
                    seq,
                    folder: suggested,
                }) => self.accept(chat, seq, suggested, Some(folder)),
                _ => {}
            },
            ServerFrame::Times {
                reference,
                chat,
                seq,
                member_list,
                more,
            } => {
                self.waiting.remove(&reference);
                self.event(Event::Times {
                    chat,
                    seq,
                    member_list,
                    more,
                });
            }
            ServerFrame::Revoked {
                account,
                device,
                statement,
            } => self.revoked(account, device, &statement.0, inbox),
            ServerFrame::CallEvent(event) => self.call_row(*event, true),
            ServerFrame::Profile {
                account,
                version,
                username,
                display_name,
            } => {
                self.names_changed(account, username, display_name);
                if self.profile_moved(account, version) {
                    self.ask_profile(account);
                }
            }
            ServerFrame::ProfileKeys {
                chat,
                profile_key_list,
            } => self.profile_keys_pushed(chat, profile_key_list),
        }
    }

    fn cache_topics(&mut self, chat: Ulid, on: bool, topics: &[Ulid]) {
        let mut added = Vec::new();
        self.update_cached_chat(chat, |item| {
            item.topics_on = on;
            item.topic_setting_list
                .retain(|entry| entry.topic == GENERAL_TOPIC || topics.contains(&entry.topic));
            for &topic in topics {
                // A new topic has the default settings until a separate settings write changes it.
                if !item.topic_list.contains(&topic)
                    && !item
                        .topic_setting_list
                        .iter()
                        .any(|entry| entry.topic == topic)
                {
                    let default = TopicItem {
                        topic,
                        options: TopicOptionsBody::default(),
                        mod_list: Vec::new(),
                        profile: None,
                    };
                    added.push(default.clone());
                    item.topic_setting_list.push(default);
                }
            }
            item.topic_list = topics.to_vec();
            if item
                .last_content
                .as_ref()
                .and_then(|row| row.topic)
                .is_some_and(|topic| topic != GENERAL_TOPIC && !topics.contains(&topic))
            {
                item.last_content = None;
                item.last_content_seq = None;
            }
        });
        if !added.is_empty() {
            let settings = &mut self.chat(chat).topic_settings;
            for item in added {
                settings.entry(item.topic).or_insert(item);
            }
        }
    }

    fn show_chat_options(&mut self, chat: Ulid, options: ChatOptions) {
        self.update_cached_chat(chat, |item| item.options = Some(options.clone()));
        self.event(Event::ChatOptions { chat, options });
    }

    fn show_findable(&mut self, chat: Ulid, findable: Option<FindableItem>) {
        self.update_cached_chat(chat, |item| item.findable = findable.clone());
        self.event(Event::Findable { chat, findable });
    }

    fn welcome(&mut self, id: Ulid, chat: Ulid, body: &[u8]) {
        let now = self.now;
        let Some(device) = self.device.as_mut() else {
            return;
        };
        if device.epoch(chat).is_ok() {
            self.welcome_acks.insert(id);
            self.dirty = true;
            return;
        }
        match device.join_welcome(chat, body, now) {
            Ok(()) => {
                self.welcome_acks.insert(id);
                self.dirty = true;
                self.ready(chat);
                self.devices_of(chat);
                self.restore_chat(chat);
                if !self.restoring.contains(&chat) {
                    let waiting = std::mem::take(&mut self.chat(chat).waiting);
                    self.open_list(chat, waiting, true, true);
                }
            }
            Err(error) if refused_for_safety(&error) => {
                self.error("bad_welcome", &error.to_string())
            }
            Err(_) => self.rejoin(chat),
        }
    }

    /// What was sent got its sequence id, from the server's answer or found in a `sync` page.
    fn stored(&mut self, waiting: Waiting, row: &MessageFrame) {
        let seq = row.seq;
        let saved_at = row.server_saved_at.unwrap_or(0);
        if row.kind == Some(Kind::Delete)
            && let Some(target) = row.pointer_seq
        {
            self.verified_delete(row, target);
        }
        match waiting {
            Waiting::Content { chat, local } => {
                self.in_flight.remove(&local);
                self.queue.confirm(local, seq);
                let durable = self.outbox(local).is_some();
                self.set_outbox_status(local, OutboxStatus::Succeeded { seq: Some(seq) });
                // A pending file needs the confirmed row's playable description and key.
                if row.kind == Some(Kind::Content)
                    && matches!(
                        row.content_kind,
                        Some(
                            ContentKind::Voice
                                | ContentKind::Image
                                | ContentKind::Music
                                | ContentKind::Video
                                | ContentKind::Doc
                                | ContentKind::File
                                | ContentKind::MediaBundle
                        )
                    )
                    && let Some(message) = self.open_copy(row)
                {
                    self.event(Event::Message { message });
                }
                if !durable {
                    self.event(Event::Sent {
                        chat,
                        local,
                        seq,
                        saved_at,
                    });
                }
            }
            Waiting::Commit { chat, local, plan } => self.commit_stored(chat, local, plan, seq),
            _ => {}
        }
    }

    /// This device's own message, stored: the server never sends it back, so it is kept here as
    /// the row others receive.
    fn keep_own(&mut self, local: u64, seq: u64, saved_at: i64) {
        let Some(flight) = self.in_flight.get(&local) else {
            return;
        };
        let device = self.device.as_ref().map(|device| device.record().device);
        let frame = (*flight.frame).clone();
        let row = MessageFrame {
            chat: frame.chat,
            seq,
            hidden: false,
            device,
            kind: Some(frame.kind),
            content_kind: frame.content_kind,
            encrypted: Some(frame.encrypted),
            epoch: frame.epoch,
            pointer_seq: frame.pointer_seq,
            topic: frame.topic,
            thread_seq: frame.thread_seq,
            client_sent_at: Some(frame.client_sent_at),
            server_saved_at: Some(saved_at),
            body: Some(frame.body),
            signature: Some(frame.signature),
        };
        self.live(row);
    }

    fn commit_stored(&mut self, chat: Ulid, local: u64, plan: Plan, seq: u64) {
        self.in_flight.remove(&local);
        self.queue.confirm(local, seq);
        self.commit_busy = false;
        if !self.advance_chat_suggestion(
            local,
            ChatSuggestionStep::AddMember,
            ChatSuggestionStep::SetModerator,
        ) {
            self.set_outbox_status(local, OutboxStatus::Succeeded { seq: Some(seq) });
        }
        let now = self.now;
        let Some(device) = self.device.as_mut() else {
            return;
        };
        // The server stored the group info with the commit, so nothing more goes up for it.
        let accepted = device.commit_accepted(chat, now);
        self.dirty = true;
        if accepted.is_err() {
            return self.rejoin(chat);
        }
        match plan {
            Plan::Join { invite, .. } => {
                if invite.is_some() {
                    self.invitations.remove(&chat);
                }
                self.ready(chat);
                self.devices_of(chat);
                self.restore_chat(chat);
                if !self.restoring.contains(&chat) {
                    let waiting = std::mem::take(&mut self.chat(chat).waiting);
                    self.open_list(chat, waiting, true, true);
                }
            }
            Plan::Add { added, .. } if added.is_empty() => self.ready(chat),
            // The profile sealed under the new key went with the commit.
            Plan::Add { .. } => {}
            Plan::Rotate => self.chat(chat).rotating = false,
            Plan::Remove { .. } | Plan::Create { .. } => {}
        }
    }

    fn done(&mut self, waiting: Waiting) {
        match waiting {
            Waiting::CreatedDirect { peer, candidate } => {
                self.direct_failed(
                    peer,
                    Some(candidate),
                    "bad_reply",
                    "Could not open the direct chat",
                );
            }
            Waiting::CreatedGroup {
                chat,
                chat_type,
                profile,
            } => {
                let Some(account) = self.account else {
                    return;
                };
                let state = self.chat(chat);
                state.chat_type = Some(chat_type);
                state.known.get_or_insert(0);
                if !state.members_known {
                    state.member_list = vec![account];
                    state.members_known = true;
                }
                if state.profile.is_none() {
                    self.chat_profile_in(chat, *profile);
                }
                self.event(Event::Started { chat, account });
                self.ready(chat);
                self.start_sync(None, self.since);
            }
            Waiting::RecordingKey {
                chat,
                call_seq,
                epoch,
            } => self.call_key_saved(chat, call_seq, epoch),
            Waiting::GroupInfo { chat, epoch } => {
                let state = self.chat(chat);
                state.uploading = false;
                if matches!(state.group_info_out, Some((out, _)) if out == epoch) {
                    state.group_info_out = None;
                }
                self.send_outs(chat);
            }
            Waiting::Wraps { chat, epoch } => {
                let state = self.chat(chat);
                state.uploading = false;
                if matches!(state.wraps_out, Some((out, _)) if out == epoch) {
                    state.wraps_out = None;
                }
                self.send_outs(chat);
            }
            Waiting::Position { chat, which, up_to } => self.position_done(chat, which, up_to),
            Waiting::Folders { folders } => {
                let (taken, kept) = std::mem::take(&mut self.acks_waiting)
                    .into_iter()
                    .partition::<Vec<_>, _>(|waiting| waiting.folders == folders);
                self.acks_waiting = kept;
                if self.folders_out.as_ref() == Some(&folders) {
                    self.folders = Some(folders);
                    self.folders_out = None;
                    self.dirty = true;
                }
                for waiting in taken {
                    self.send_ack(waiting.chat, waiting.ack);
                }
            }
            Waiting::Left { chat } => self.drop_chat(chat),
            Waiting::TopicsSaved {
                chat,
                on,
                topic_list,
                removed,
            } => {
                let topics: Vec<Ulid> = topic_list.iter().map(|topic| topic.id).collect();
                self.cache_topics(chat, on, &topics);
                self.chat(chat).topics = Some(TopicsBody {
                    on,
                    topic_list: topics,
                });
                self.rename_topics(chat, &topic_list);
                if removed {
                    let since = self.chat(chat).known_at.or(self.since);
                    self.refresh_topic_archive(chat, since);
                }
                self.event(Event::Topics {
                    chat,
                    on,
                    topic_list,
                });
            }
            Waiting::InviteAnswer { chat, accept } => self.invite_answered(chat, accept),
            Waiting::OptionsSaved { chat, options } => self.show_chat_options(chat, options),
            Waiting::FindableSaved { chat, findable } => self.show_findable(chat, findable),
            _ => {}
        }
    }

    fn position_done(&mut self, chat: Ulid, which: Which, up_to: u64) {
        let state = self.chat(chat);
        let position = match which {
            Which::Received => &mut state.received,
            Which::Seen => &mut state.seen,
        };
        position.asked = false;
        position.acked = position.acked.max(up_to);
        self.report(chat);
    }

    /// Sends this chat's received and seen positions, if higher than the server has confirmed.
    fn report(&mut self, chat: Ulid) {
        if self.socket != Socket::Up {
            return;
        }
        for which in [Which::Received, Which::Seen] {
            let state = self.chat(chat);
            let (up_to, position) = match which {
                Which::Received => (state.received_durable, &mut state.received),
                Which::Seen => (state.seen.wanted, &mut state.seen),
            };
            if position.asked || up_to <= position.acked {
                continue;
            }
            position.asked = true;
            let at = position.at;
            let reference = reference();
            let frame = match which {
                Which::Received => ClientFrame::Received {
                    reference,
                    chat,
                    up_to_seq: up_to,
                    client_received_at: at,
                    topic: None,
                    thread_seq: None,
                },
                Which::Seen => ClientFrame::Seen {
                    reference,
                    chat,
                    up_to_seq: up_to,
                    client_seen_at: at,
                    topic: None,
                    thread_seq: None,
                },
            };
            self.ask(frame, reference, Waiting::Position { chat, which, up_to });
        }
    }

    fn refused(&mut self, waiting: Waiting, code: &str, message: &str) {
        match waiting {
            Waiting::RecordingKey {
                chat,
                call_seq,
                epoch,
            } => {
                self.call_key_saved(chat, call_seq, epoch);
                self.error(code, message);
            }
            // Sealed under a key older than the chat's: the commits it missed are fetched, then it
            // is sealed again under the newest.
            Waiting::Content { chat, local } if code == "stale_epoch" => {
                self.in_flight.remove(&local);
                self.set_outbox_status(local, OutboxStatus::Queued);
                self.queue.put_back(local);
                self.chat(chat).catching_up = true;
                let since = self.chat(chat).known_at.or(self.since);
                self.start_sync(Some(chat), since);
            }
            Waiting::Content { local, .. }
                if matches!(code, "no_such_file" | "file_incomplete")
                    && self
                        .outbox(local)
                        .is_some_and(|entry| !entry.payload.uploads.is_empty()) =>
            {
                // An explicit refusal proves this send did not consume the uploads.
                self.in_flight.remove(&local);
                if let Some(entry) = self
                    .storage
                    .as_mut()
                    .and_then(|store| store.outbox.get_mut(&local))
                {
                    entry.payload.uploads_ready = false;
                }
                self.set_outbox_status(local, OutboxStatus::Queued);
            }
            Waiting::Content { chat, local } => self.fail(chat, local, code),
            Waiting::Commit { chat, local, plan } => {
                self.commit_busy = false;
                if let Some(device) = self.device.as_mut() {
                    let _ = device.commit_rejected(chat);
                }
                self.dirty = true;
                if code != "commit_lost" {
                    self.commit_failed(chat, local, code);
                    return self.error(code, message);
                }
                self.in_flight.remove(&local);
                self.queue.drop_with_dependents(local);
                self.set_outbox_status(local, OutboxStatus::Queued);
                if self.outbox(local).is_some() {
                    if matches!(plan, Plan::Join { .. }) {
                        if let Some(entry) = self
                            .storage
                            .as_mut()
                            .and_then(|store| store.outbox.get_mut(&local))
                        {
                            entry.payload.key_plan = None;
                        }
                        self.building_outbox = Some(local);
                        self.get(
                            format!("/api/v1/chats/{chat}/group_info"),
                            Asked::JoinInfo { chat },
                        );
                        self.building_outbox = None;
                        return;
                    }
                    self.chat(chat).catching_up = true;
                    let since = self.chat(chat).known_at.or(self.since);
                    return self.start_sync(Some(chat), since);
                }
                match plan {
                    Plan::Join { .. } => {
                        let now = self.now;
                        let state = self.chat(chat);
                        state.join_at = Some(backoff(now, state.join_attempt));
                        state.join_attempt += 1;
                    }
                    plan => {
                        // The winning commit is fetched, then this plan runs again on top of it.
                        self.chat(chat).retry = Some(plan);
                        let since = self.chat(chat).known_at.or(self.since);
                        self.start_sync(Some(chat), since);
                    }
                }
            }
            Waiting::Sync { chat } => {
                if let Some(chat) = chat {
                    let state = self.chat(chat);
                    state.retry = None;
                    state.rotating = false;
                    self.fail_chat(chat, code);
                }
                self.error(code, message);
                self.sync_ended(false);
            }
            Waiting::Range { chat, .. } => self.repair_failed(chat, code, message),
            Waiting::GroupInfo { chat, epoch } => {
                let state = self.chat(chat);
                state.uploading = false;
                if matches!(state.group_info_out, Some((out, _)) if out == epoch) {
                    state.group_info_out = None;
                }
                match code {
                    // Someone else started this chat first: join theirs instead.
                    "chat_started" => {
                        let state = self.chat(chat);
                        state.wraps_out = None;
                        state.start_packages = None;
                        state.joining = false;
                        self.rejoin(chat);
                    }
                    _ => {
                        self.upload_failed(chat);
                        self.error(code, message);
                    }
                }
            }
            Waiting::Wraps { chat, epoch } => {
                let state = self.chat(chat);
                state.uploading = false;
                if matches!(state.wraps_out, Some((out, _)) if out == epoch) {
                    state.wraps_out = None;
                }
                self.error(code, message);
                // A start's first key opens nothing yet: adding its devices commits a new one,
                // wrapped again. Failing here would leave the server a group with nobody to add.
                if matches!(&self.chat(chat).start_packages, Some(list) if !list.is_empty()) {
                    return self.send_outs(chat);
                }
                self.upload_failed(chat);
            }
            Waiting::Position { chat, which, up_to } => {
                self.error(code, message);
                self.position_done(chat, which, up_to);
            }
            Waiting::FolderId | Waiting::SuggestionFolder { .. } => self.error(code, message),
            Waiting::OutboxId { .. }
            | Waiting::Members
            | Waiting::ScriptClaim { .. }
            | Waiting::Left { .. }
            | Waiting::InviteAnswer { .. } => self.error(code, message),
            // Refused, it would be refused again, so it goes, and the server's shows instead, with
            // no ack for a suggestion it accepted.
            Waiting::Folders { folders } => {
                self.error(code, message);
                self.acks_waiting
                    .retain(|waiting| waiting.folders != folders);
                if self.folders_out.as_ref() == Some(&folders) {
                    self.folders_out = None;
                    self.dirty = true;
                    self.show_folders();
                }
            }
            Waiting::Presence => {
                self.failure_scope = Some(FailureScope::Presence);
                self.error(code, message);
                self.failure_scope = None;
            }
            Waiting::Kv => self.error(code, message),
            Waiting::KvSet => self.kv_refused(code, message, None, None),
            Waiting::TopicsSaved { chat, .. } => {
                self.error(code, message);
                if code == "topics_changed" {
                    self.start_sync(Some(chat), self.since);
                }
            }
            Waiting::OptionsSaved { .. }
            | Waiting::FindableSaved { .. }
            | Waiting::Transient
            | Waiting::Done => self.error(code, message),
            Waiting::CreatedGroup { chat, .. } => {
                if let Some(device) = self.device.as_mut() {
                    let _ = device.forget_chat(chat);
                    self.dirty = true;
                }
                self.error(code, message);
            }
            Waiting::CreatedDirect { peer, candidate } => {
                self.direct_failed(peer, Some(candidate), code, message);
            }
        }
    }

    /// A start's group info or wraps were refused, so the start has failed.
    fn upload_failed(&mut self, chat: Ulid) {
        let state = self.chat(chat);
        if state.start_packages.take().is_some() {
            state.joining = false;
            state.wraps_out = None;
            state.group_info_out = None;
            // The group never got going, so starting again begins from the server's state.
            if let Some(device) = self.device.as_mut()
                && device.forget_chat(chat).is_ok()
            {
                self.dirty = true;
            }
            self.fail_chat(chat, "start_failed");
        } else {
            self.send_outs(chat);
        }
    }

    /// Resends this chat's unanswered frames, in the order they were first sent.
    fn resend(&mut self, chat: Ulid) {
        let mut list = Vec::new();
        for (local, flight) in &self.in_flight {
            if flight.frame.chat == chat {
                list.push((*local, flight.frame.clone(), flight.plan.clone()));
            }
        }
        list.sort_by_key(|(local, _, _)| *local);
        for (local, frame, plan) in list {
            if let Some(entry) = self.outbox(local) {
                if self
                    .storage
                    .as_ref()
                    .is_none_or(|store| !store.outbox_synced)
                {
                    continue;
                }
                // A proposal's add can reuse its saved commit when the completed sync proves
                // that the server is still at the preceding epoch. The server checks that epoch
                // again in its write transaction.
                let saved_add = entry.payload.chat_suggestion.is_some_and(|progress| {
                    progress.step == ChatSuggestionStep::AddMember && progress.group == chat
                }) && matches!(plan, Some(Plan::Add { .. }));
                let previous_epoch = frame.epoch.and_then(|epoch| epoch.checked_sub(1));
                let synced_epoch = self
                    .chat_cache
                    .iter()
                    .find(|item| item.chat == chat)
                    .and_then(|item| item.epoch);
                if !saved_add || previous_epoch.is_none() || previous_epoch != synced_epoch {
                    self.set_outbox_status(local, OutboxStatus::OutcomeUnknown);
                    continue;
                }
                self.commit_busy = true;
                self.set_outbox_status(local, OutboxStatus::Attempting);
            }
            let reference = frame.reference;
            let waiting = match plan {
                Some(plan) => Waiting::Commit { chat, local, plan },
                None => Waiting::Content { chat, local },
            };
            self.ask(ClientFrame::Send(frame), reference, waiting);
        }
    }

    /// Seals a draft and sends it, or clears it. A draft is best effort, so nothing waits for an
    /// answer, and a chat this device cannot seal for keeps no draft on the server.
    fn keep_draft(&mut self, chat: Ulid, draft: Option<Draft>) {
        let body = match draft {
            None => None,
            Some(draft) => {
                let Some(device) = self.device.as_ref() else {
                    return;
                };
                let mut plain = serde_json::Map::new();
                plain.insert(
                    "text".to_string(),
                    serde_json::Value::String(draft.text.0.clone()),
                );
                if let Some(reply) = draft.reply {
                    plain.insert("reply".to_string(), reply.into());
                }
                if let Some(edit) = draft.edit {
                    plain.insert("edit".to_string(), edit.into());
                }
                let Ok(plaintext) = serde_json::to_vec(&plain).map(zeroize::Zeroizing::new) else {
                    return;
                };
                let Ok((epoch, body)) = device.seal_draft(chat, &plaintext) else {
                    return;
                };
                Some(DraftBody {
                    epoch,
                    body: Bytes(body),
                })
            }
        };
        let reference = reference();
        let frame = ClientFrame::Draft {
            reference,
            chat,
            draft: body,
        };
        self.ask(frame, reference, Waiting::Done);
    }

    /// Opens a draft the server holds, for the platform to show. One this device cannot open, for
    /// want of the epoch's key, is not shown.
    fn show_draft(&mut self, chat: Ulid, item: Option<DraftItem>) {
        let Some(item) = item else {
            self.event(Event::Draft {
                chat,
                draft: None,
                saved_at: self.now,
            });
            return;
        };
        let Some(device) = self.device.as_ref() else {
            return;
        };
        let Ok(plaintext) = device.open_draft(chat, item.epoch, &item.body.0) else {
            return;
        };
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&plaintext) else {
            return;
        };
        let Some(text) = value.get("text").and_then(serde_json::Value::as_str) else {
            return;
        };
        let draft = Draft {
            text: Secret(text.to_string()),
            reply: value.get("reply").and_then(serde_json::Value::as_u64),
            edit: value.get("edit").and_then(serde_json::Value::as_u64),
        };
        self.event(Event::Draft {
            chat,
            draft: Some(draft),
            saved_at: item.saved_at,
        });
    }

    /// Asks for this account's settings: the whole set unless `version` is the server's. Nothing
    /// pending goes out until the answer.
    fn ask_kv(&mut self, version: Option<u64>) {
        self.kv_ready = false;
        let reference = reference();
        self.ask(
            ClientFrame::Kv { reference, version },
            reference,
            Waiting::Kv,
        );
    }

    /// The answer to `kv`. A whole set replaces what this device holds, and a change of its own made
    /// on an older version gives way to it, as the server would refuse it. One made before this
    /// device ever had the settings, as a new account's first language, stays on top.
    fn kv_answered(&mut self, version: u64, kv_list: Option<Vec<KvItem>>) {
        if let Some(mut kv_list) = kv_list {
            kv_list.sort_by(|one, other| one.key.cmp(&other.key));
            if self.kv_version.is_some() {
                self.kv_out = None;
            }
            self.kv = kv_list;
            if let Some(out) = &self.kv_out {
                apply_change(&mut self.kv, &out.set, &out.remove);
            }
            self.dirty = true;
            self.show_kv();
        }
        self.kv_version = Some(version);
        self.kv_ready = true;
        self.send_kv();
    }

    /// Another device's change. On this device's version it applies, with this device's own still
    /// waiting on top; on another, the whole set is asked for. While an answer is awaited, it waits
    /// for that answer.
    fn kv_pushed(
        &mut self,
        from: Option<u64>,
        version: u64,
        set: Vec<KvItem>,
        remove: Vec<String>,
    ) {
        if self.kv_flight.is_some() || !self.kv_ready {
            self.kv_ready = false;
            return;
        }
        if from.is_none() || from != self.kv_version {
            return self.ask_kv(self.kv_version);
        }
        apply_change(&mut self.kv, &set, &remove);
        if let Some(out) = &self.kv_out {
            apply_change(&mut self.kv, &out.set, &out.remove);
        }
        self.kv_version = Some(version);
        self.dirty = true;
        self.show_kv();
        self.send_kv();
    }

    /// A refused change. On `kv_stale` the server's set wins, and comes with the refusal; any
    /// other refusal is reported, and the whole set is asked for again.
    fn kv_refused(
        &mut self,
        code: &str,
        message: &str,
        version: Option<u64>,
        kv_list: Option<Vec<KvItem>>,
    ) {
        self.kv_flight = None;
        self.dirty = true;
        if code == "kv_stale"
            && let (Some(version), Some(mut kv_list)) = (version, kv_list)
        {
            kv_list.sort_by(|one, other| one.key.cmp(&other.key));
            self.kv = kv_list;
            self.kv_version = Some(version);
            self.kv_out = None;
            self.kv_ready = true;
            return self.show_kv();
        }
        self.error(code, message);
        self.ask_kv(None);
    }

    /// Sends this device's own change still waiting, once the settings are known on this
    /// connection and nothing else is in flight.
    fn send_kv(&mut self) {
        if !self.kv_ready || self.kv_flight.is_some() {
            return;
        }
        let Some(mut change) = self.kv_out.take() else {
            return;
        };
        change.version = self.kv_version.unwrap_or(0);
        let reference = reference();
        let frame = ClientFrame::KvSet {
            reference,
            change: change.clone(),
        };
        if self.ask(frame, reference, Waiting::KvSet) {
            self.kv_flight = Some(change);
        } else {
            self.kv_out = Some(change);
        }
    }

    /// Shows this account's settings, opened. One that does not open or read is left out.
    fn show_kv(&mut self) {
        let Some(device) = self.device.as_ref() else {
            return;
        };
        let mut setting_list = Vec::with_capacity(self.kv.len());
        for item in &self.kv {
            let opened = if unsealed(&item.key) {
                zeroize::Zeroizing::new(item.value.0.clone())
            } else {
                let Ok(opened) = device.open_kv(&item.key, &item.value.0) else {
                    continue;
                };
                opened
            };
            if let Ok(value) = serde_json::from_slice(&opened) {
                setting_list.push(Setting {
                    key: item.key.clone(),
                    value,
                });
            }
        }
        self.event(Event::Kv { setting_list });
    }

    /// Shows and sends this account's whole arrangement, with plain names: only a changed name is
    /// sealed again. False when it could not be sealed, which is reported.
    fn arrange(&mut self, folder_list: Vec<Folder>, default: Ulid) -> bool {
        let Some(device) = self.device.as_ref() else {
            return false;
        };
        // A name the same as the one shown keeps its sealed bytes, so the server sees no
        // rename.
        let mut shown = HashMap::new();
        let current = match &self.folders_out {
            Some(folders) => Some(folders),
            None => self.folders.as_ref(),
        };
        if let Some(current) = current {
            for folder in &current.folder_list {
                if let Some(name) = &folder.name {
                    shown.insert(folder.id, name.clone());
                }
            }
        }
        let mut sealed_list = Vec::with_capacity(folder_list.len());
        for folder in folder_list {
            let name = match &folder.name {
                None => None,
                Some(name) => {
                    let kept = match shown.get(&folder.id) {
                        Some(sealed) => match device.open_folder_name(folder.id, &sealed.0) {
                            Ok(opened) if opened.as_slice() == name.0.as_bytes() => {
                                Some(sealed.clone())
                            }
                            _ => None,
                        },
                        None => None,
                    };
                    match kept {
                        Some(sealed) => Some(sealed),
                        None => match device.seal_folder_name(folder.id, &name.0) {
                            Ok(sealed) => Some(Bytes(sealed)),
                            Err(_) => {
                                self.error("seal", "A folder name could not be sealed");
                                return false;
                            }
                        },
                    }
                }
            };
            sealed_list.push(FolderItem {
                id: folder.id,
                name,
                chat_list: folder.chat_list.clone(),
                pin_list: folder.pin_list.clone(),
            });
        }
        let folders = ChatFolders {
            folder_list: sealed_list,
            default,
        };
        if self.building_outbox.is_some() {
            let reference = reference();
            self.ask(
                ClientFrame::ChatFolders {
                    reference,
                    folders: folders.clone(),
                },
                reference,
                Waiting::Folders { folders },
            );
            return true;
        }
        // An ack waiting on the arrangement this one replaces waits on this one, made from
        // what was shown, its change included.
        for waiting in &mut self.acks_waiting {
            if self.folders_out.as_ref() == Some(&waiting.folders) {
                waiting.folders = folders.clone();
            }
        }
        self.folders_out = Some(folders);
        self.dirty = true;
        self.show_folders();
        self.send_folders();
        true
    }

    /// Accepts a folder suggestion: its folder found by its folded name, or `made` once its id has
    /// come, and the ack sent once the server took the arrangement, or at once when nothing changes.
    fn accept(&mut self, chat: Ulid, seq: u64, folder: FolderSuggestion, made: Option<Ulid>) {
        let opened = match (
            self.device.as_ref(),
            self.folders_out.as_ref().or(self.folders.as_ref()),
        ) {
            (Some(device), Some(shown)) => {
                let mut folder_list = Vec::with_capacity(shown.folder_list.len() + 1);
                for item in &shown.folder_list {
                    let name = item.name.as_ref().map(|sealed| {
                        match device.open_folder_name(item.id, &sealed.0) {
                            Ok(opened) => Secret(String::from_utf8_lossy(&opened).into_owned()),
                            Err(_) => Secret(String::new()),
                        }
                    });
                    folder_list.push(Folder {
                        id: item.id,
                        name,
                        chat_list: item.chat_list.clone(),
                        pin_list: item.pin_list.clone(),
                    });
                }
                Some((folder_list, shown.default))
            }
            _ => None,
        };
        let Some((mut folder_list, default)) = opened else {
            return self.error("offline", "This account's folders have not arrived yet");
        };
        let name = folder.name.trim();
        let wanted = fold_name(name);
        let found = match made {
            Some(_) => None,
            None => folder_list.iter().position(
                |item| matches!(&item.name, Some(shown) if fold_name(&shown.0) == wanted),
            ),
        };
        let (target, created) = match (found, made) {
            (Some(target), _) => (target, false),
            (None, Some(id)) => {
                folder_list.push(Folder {
                    id,
                    name: Some(Secret(name.to_string())),
                    chat_list: Some(Vec::new()),
                    pin_list: Vec::new(),
                });
                (folder_list.len() - 1, true)
            }
            (None, None) => {
                let reference = reference();
                let frame = ClientFrame::FolderId { reference };
                if !self.ask(
                    frame,
                    reference,
                    Waiting::SuggestionFolder { chat, seq, folder },
                ) {
                    self.error("offline", "A new folder needs a connection");
                }
                return;
            }
        };
        // Pins follow the folders' rules: one in a folder left goes with it, and the target's stays.
        let mut changed = created;
        let mut left = 0;
        for (at, item) in folder_list.iter_mut().enumerate() {
            let Some(chat_list) = item.chat_list.as_mut() else {
                continue;
            };
            if at == target {
                if !chat_list.contains(&chat) {
                    chat_list.push(chat);
                    changed = true;
                }
            } else if folder.r#move && chat_list.contains(&chat) {
                chat_list.retain(|one| *one != chat);
                item.pin_list.retain(|one| *one != chat);
                left += 1;
                changed = true;
            }
        }
        let ack = Ack {
            suggestion: seq,
            accepted: true,
            created: Some(created),
            left: Some(left),
            chat: None,
        };
        if !changed {
            return self.send_ack(chat, ack);
        }
        if self.arrange(folder_list, default) {
            if let Some(local) = self.building_outbox
                && let Some(entry) = self
                    .storage
                    .as_mut()
                    .and_then(|store| store.outbox.get_mut(&local))
            {
                entry.payload.after_folders = Some((chat, ack));
            } else if let Some(folders) = self.folders_out.clone() {
                self.acks_waiting.push(WaitingAck { folders, chat, ack });
            }
        }
    }

    fn accept_chat_suggestion(&mut self, chat: Ulid, seq: u64, request: CreateChatSuggestion) {
        let Some(local) = self.building_outbox else {
            return self.error(
                "not_durable",
                "Save the accepted chat suggestion before creating it",
            );
        };
        let Some(entry) = self.outbox(local) else {
            return;
        };
        let group = entry.record.id;
        let progress = entry.payload.chat_suggestion;
        let progress = match progress {
            Some(progress) => progress,
            None => {
                let Some(me) = self.account else {
                    return self.error("not_logged_in", "Log in first");
                };
                let Some(agent) = self
                    .chats
                    .get(&chat)
                    .filter(|state| state.chat_type == Some(ChatType::Direct))
                    .and_then(|state| state.member_list.iter().copied().find(|peer| *peer != me))
                else {
                    return self
                        .error("bad_suggestion", "This needs a direct chat with your agent");
                };
                if self
                    .accounts
                    .get(&agent)
                    .is_none_or(|info| info.owner != Some(me))
                {
                    return self.error(
                        "no_permission",
                        "Only the agent's owner can accept this suggestion",
                    );
                }
                let progress = ChatSuggestionProgress {
                    group,
                    agent,
                    step: ChatSuggestionStep::Create,
                };
                if let Some(entry) = self
                    .storage
                    .as_mut()
                    .and_then(|store| store.outbox.get_mut(&local))
                {
                    entry.payload.chat_suggestion = Some(progress);
                }
                progress
            }
        };
        match progress.step {
            ChatSuggestionStep::Create => self.command(Command::CreateChat {
                chat_type: request.chat_type,
                username: request.username,
                name: request.name,
                bio: request.bio,
                link_list: request.link_list,
                rules: request.rules,
                topics: request.topics,
                findable: request.findable,
                options: request.options,
            }),
            ChatSuggestionStep::AddMember => {
                if self
                    .chats
                    .get(&group)
                    .is_some_and(|state| state.member_list.contains(&progress.agent))
                {
                    self.advance_chat_suggestion(
                        local,
                        ChatSuggestionStep::AddMember,
                        ChatSuggestionStep::SetModerator,
                    );
                } else {
                    self.add_members(group, vec![progress.agent], None);
                }
            }
            ChatSuggestionStep::Invite => self.invite(group, progress.agent),
            ChatSuggestionStep::WaitForInvitation => {
                self.set_outbox_status(local, OutboxStatus::WaitingForInvitation);
            }
            ChatSuggestionStep::SetModerator => self.command(Command::SetRole {
                chat: group,
                account: progress.agent,
                role: ChatRole::Moderator,
            }),
            ChatSuggestionStep::Acknowledge => self.send_ack(
                chat,
                Ack {
                    suggestion: seq,
                    accepted: true,
                    created: None,
                    left: None,
                    chat: Some(group),
                },
            ),
        }
    }

    fn advance_chat_suggestion(
        &mut self,
        local: u64,
        from: ChatSuggestionStep,
        to: ChatSuggestionStep,
    ) -> bool {
        let Some(storage) = self.storage.as_mut() else {
            return false;
        };
        let Some(entry) = storage.outbox.get_mut(&local) else {
            return false;
        };
        let Some(progress) = entry.payload.chat_suggestion.as_mut() else {
            return false;
        };
        if progress.step != from {
            return false;
        }
        progress.step = to;
        entry.payload.signed = None;
        entry.payload.management.clear();
        entry.payload.key_plan = None;
        entry.payload.status = OutboxStatus::Queued;
        storage.outbox_changes.insert(local, false);
        self.dirty = true;
        true
    }

    fn finish_suggestion_invitation(&mut self, chat: Ulid, account: Ulid, accepted: bool) -> bool {
        let Some((local, step)) = self.storage.as_ref().and_then(|store| {
            store.outbox.iter().find_map(|(&local, entry)| {
                let progress = entry.payload.chat_suggestion?;
                (progress.group == chat
                    && progress.agent == account
                    && matches!(
                        progress.step,
                        ChatSuggestionStep::Invite | ChatSuggestionStep::WaitForInvitation
                    )
                    && !matches!(
                        entry.payload.status,
                        OutboxStatus::Failed { .. } | OutboxStatus::Discarded
                    ))
                .then_some((local, progress.step))
            })
        }) else {
            return false;
        };
        if accepted {
            self.advance_chat_suggestion(local, step, ChatSuggestionStep::SetModerator)
        } else {
            self.set_outbox_status(
                local,
                OutboxStatus::Failed {
                    code: "invitation_declined".to_string(),
                },
            );
            true
        }
    }

    fn send_ack(&mut self, chat: Ulid, ack: Ack) {
        let fields = match serde_json::to_string(&ack) {
            Ok(fields) => fields,
            Err(_) => return self.error("internal", "Could not write the ack"),
        };
        self.push_content(
            chat,
            Kind::Content,
            None,
            Content {
                content_kind: Some(ContentKind::Ack),
                fields: Some(Secret(fields)),
                ack: Some(ack),
                ..Content::default()
            },
        );
    }

    /// Sends the arrangement still waiting, if connected. Offline, the next connection sends it.
    fn send_folders(&mut self) {
        let Some(folders) = self.folders_out.clone() else {
            return;
        };
        let reference = reference();
        let frame = ClientFrame::ChatFolders {
            reference,
            folders: folders.clone(),
        };
        self.ask(frame, reference, Waiting::Folders { folders });
    }

    /// The server's arrangement, from a list or another device. One of this device's own still
    /// waiting stays shown, and goes when it can.
    fn folders_listed(&mut self, folders: ChatFolders) {
        self.folders = Some(folders);
        self.dirty = true;
        if self.folders_out.is_none() {
            self.show_folders();
        }
    }

    /// Shows this account's folders, its own unsent arrangement over the server's, names opened.
    fn show_folders(&mut self) {
        let shown = match &self.folders_out {
            Some(folders) => folders,
            None => match &self.folders {
                Some(folders) => folders,
                None => return,
            },
        };
        let mut folder_list = Vec::with_capacity(shown.folder_list.len());
        for folder in &shown.folder_list {
            let name = match &folder.name {
                None => None,
                Some(sealed) => {
                    let opened = match self.device.as_ref() {
                        Some(device) => device.open_folder_name(folder.id, &sealed.0).ok(),
                        None => None,
                    };
                    match opened {
                        Some(opened) => Some(Secret(String::from_utf8_lossy(&opened).into_owned())),
                        None => Some(Secret(String::new())),
                    }
                }
            };
            folder_list.push(Folder {
                id: folder.id,
                name,
                chat_list: folder.chat_list.clone(),
                pin_list: folder.pin_list.clone(),
            });
        }
        let default = shown.default;
        self.event(Event::Folders {
            folder_list,
            default,
        });
    }

    fn chats_listed(&mut self, chat_list: Vec<ChatItem>) {
        let Some(me) = self.account else {
            return;
        };
        if let Some(store) = self.storage.as_mut() {
            store.preview_list = None;
        }
        self.chat_cache = chat_list.clone();
        self.dirty = true;
        let mut shown = Vec::with_capacity(chat_list.len());
        let mut preview_list = Vec::new();
        let mut draft_list = Vec::new();
        let mut join_list = Vec::new();
        let mut profile_list = Vec::new();
        let mut topics_list = Vec::new();
        let mut setting_list = Vec::new();
        // A group or channel this device was in and the list no longer has went while it was away.
        let mut gone_list = Vec::new();
        for (chat, state) in &self.chats {
            if state.chat_type.is_some_and(grouped)
                && !chat_list.iter().any(|item| item.chat == *chat)
            {
                gone_list.push(*chat);
            }
        }
        for chat in gone_list {
            self.drop_chat(chat);
        }
        for mut item in chat_list {
            let own_epoch = match self.device.as_ref() {
                Some(device) => device.epoch(item.chat).ok(),
                None => None,
            };
            let state = self.chats.entry(item.chat).or_default();
            state.chat_type = Some(item.chat_type);
            state.latest_seq = state.latest_seq.max(item.last_seq.unwrap_or(0));
            let mut member_list = vec![me];
            if grouped(item.chat_type) {
                // Its members come from the server's device list, asked for before any commit,
                // as some may have left while this device was away.
                state.members_known = false;
                let topics = TopicsBody {
                    on: item.topics_on,
                    topic_list: item.topic_list.clone(),
                };
                // Topics this device has not shown yet, a change made while it was away too, are
                // shown as a live change is.
                if state.topics.as_ref() != Some(&topics) {
                    topics_list.push((item.chat, topics.on));
                }
                state.topics = Some(topics);
                setting_list.push((item.chat, item.topic_setting_list.clone()));
                let known = state.profile.as_ref().map(|(_, version)| *version);
                if let Some(profile) = item.profile.take()
                    && known != Some(profile.version)
                {
                    profile_list.push((item.chat, profile));
                }
            } else {
                for mark in &item.mark_list {
                    if !member_list.contains(&mark.account) {
                        member_list.push(mark.account);
                    }
                }
                if state.member_list.is_empty() || member_list.len() > 1 {
                    state.member_list = member_list.clone();
                }
            }
            if let Some(message) = item.last_content.take() {
                preview_list.push(*message);
            }
            if let Some(draft) = item.draft.take() {
                draft_list.push((item.chat, draft));
            }
            match (own_epoch, item.epoch) {
                // The `sync` this list came with brings the commits; any still missing once it
                // ends mean this device rejoins.
                (Some(own), Some(epoch)) if epoch > own => self.behind.push((item.chat, epoch)),
                (Some(_), _) => {}
                (None, _) if !state.joining => join_list.push(item.chat),
                (None, _) => {}
            }
            for account in member_list {
                if !self.accounts.contains_key(&account) {
                    self.asked_accounts.remove(&account);
                    self.ask_account(account);
                }
            }
            shown.push(item);
        }
        self.event(Event::Chats { chat_list: shown });
        for (chat, draft) in draft_list {
            self.show_draft(chat, Some(draft));
        }
        if self.keys.is_some() {
            for chat in &join_list {
                self.restoring.insert(*chat);
            }
            if self.restoring.is_empty() {
                self.keys = None;
            }
        }
        for chat in join_list {
            self.chat(chat).joining = true;
            self.get(
                format!("/api/v1/chats/{chat}/group_info"),
                Asked::JoinInfo { chat },
            );
        }
        for message in preview_list {
            let chat = message.chat;
            if message.seq <= self.chat(chat).received_durable {
                self.open_list(chat, vec![message], true, true);
            }
        }
        for (chat, profile) in profile_list {
            self.chat_profile_in(chat, profile);
        }
        for (chat, list) in setting_list {
            self.topic_settings_in(chat, list);
        }
        // After the profiles, so the topics carry their new names. The reconnect's sync brings any
        // removed topic's wiped rows.
        for (chat, on) in topics_list {
            let ids = self
                .chat(chat)
                .topics
                .as_ref()
                .map(|topics| topics.topic_list.clone())
                .unwrap_or_default();
            let topic_list = self.named_topics(chat, &ids);
            self.event(Event::Topics {
                chat,
                on,
                topic_list,
            });
        }
        let chat_list: Vec<Ulid> = self.chat_cache.iter().map(|item| item.chat).collect();
        for chat in chat_list {
            self.profile_pass(chat);
        }
        // Saving a bio or links keeps the photo, so this account's own is always known.
        if !self.profiles.contains_key(&me) {
            self.ask_profile(me);
        }
    }

    /// Asks for the messages and call rows saved after `since`, of every chat or only `chat`, unless
    /// a `sync` already runs, in which case this one follows it. Live frames of the chats it covers
    /// wait for it.
    fn start_sync(&mut self, chat: Option<Ulid>, since: Option<i64>) {
        if self.sync_run.is_some() {
            if let Some((_, queued)) = self.sync_next.iter_mut().find(|(scope, _)| *scope == chat) {
                *queued = (*queued).min(since);
            } else {
                self.sync_next.push((chat, since));
            }
            return;
        }
        let reference = reference();
        let frame = ClientFrame::Sync {
            reference,
            since,
            after: None,
            chat,
        };
        if !self.ask(frame, reference, Waiting::Sync { chat }) {
            return;
        }
        self.sync_run = Some(SyncRun {
            chat,
            full: since.is_none(),
            first: true,
        });
    }

    /// Whether a `sync` covering this chat runs.
    fn syncing(&self, chat: Ulid) -> bool {
        match &self.sync_run {
            Some(run) => run.chat.is_none_or(|only| only == chat),
            None => false,
        }
    }

    /// A `sync` page waits for storage before its rows are handled or the next page is requested.
    fn synced(
        &mut self,
        reference: Ulid,
        chat_list: Vec<ChatItem>,
        rows: ArchiveRows,
        more: bool,
        inbox: Option<InboxRecord>,
    ) {
        let page = match (self.waiting.remove(&reference), self.sync_run.as_mut()) {
            (Some(Waiting::Sync { chat }), Some(run)) => {
                let first = std::mem::replace(&mut run.first, false);
                if first && chat.is_none() {
                    self.chats_listed(chat_list);
                }
                Some(PageSaved::Sync {
                    chat,
                    more,
                    generation: self.sync_generation,
                })
            }
            _ if inbox.is_some() => None,
            _ => return,
        };
        let mut last: Option<SyncPosition> = None;
        for message in &rows.message_list {
            let position = SyncPosition {
                at: message.server_saved_at.unwrap_or(0),
                chat: message.chat,
                seq: message.seq,
                n: 0,
            };
            last = last.max(Some(position));
        }
        for event in &rows.call_list {
            let position = SyncPosition {
                at: event.server_at,
                chat: event.chat,
                seq: event.call_seq,
                n: event.n,
            };
            last = last.max(Some(position));
        }
        // A group's or channel's events sit at seq 0, numbered by their own n.
        for event in &rows.chat_event_list {
            let position = SyncPosition {
                at: event.server_at,
                chat: event.chat,
                seq: 0,
                n: event.n,
            };
            last = last.max(Some(position));
        }
        if let Some(record) = inbox {
            self.process_rows(RowsSave {
                rows,
                last,
                page,
                inbox: Some(record),
                live: false,
            });
        } else if last.is_some() {
            self.save_rows(rows, last, page);
        } else {
            self.sync_ended(true);
        }
    }

    /// Hands rows to the platform to keep. A delete the server has saved, this device's own once
    /// answered or another's as it arrives, brings its target's removed row with it, as the server
    /// already wiped it, so the archive never holds a deleted message until the next `sync`.
    fn save_rows(
        &mut self,
        rows: ArchiveRows,
        last: Option<SyncPosition>,
        page: Option<PageSaved>,
    ) {
        let live = page.is_none();
        if self.storage.is_some() {
            let mut chats = rows
                .message_list
                .iter()
                .map(|message| message.chat)
                .chain(rows.call_list.iter().map(|event| event.chat))
                .chain(rows.chat_event_list.iter().map(|event| event.chat));
            let chat = chats
                .next()
                .filter(|chat| chats.all(|other| other == *chat));
            let priority = self.inbox_row_priority(&rows.message_list);
            return self.save_inbox(
                InboxPayload::Rows { rows, last, live },
                priority,
                chat,
                page,
            );
        }
        let id = self.next_id;
        self.next_id += 1;
        let mut archive = ArchiveRows::default();
        archive.append_archive_effects(&rows, |_| true);
        self.out.push(Output::SaveRows {
            id,
            message_list: archive.message_list,
            call_list: archive.call_list,
            chat_event_list: archive.chat_event_list,
        });
        self.rows_saving.insert(
            id,
            RowsSave {
                rows,
                last,
                page,
                inbox: None,
                live,
            },
        );
    }

    fn inbox_row_priority(&self, messages: &[MessageFrame]) -> InboxPriority {
        if messages.iter().any(|row| row.kind == Some(Kind::Commit)) {
            InboxPriority::Keys
        } else if messages.iter().any(|row| {
            row.device == self.device.as_ref().map(|own| own.record().device)
                && self
                    .in_flight
                    .values()
                    .any(|flight| row.signature.as_ref() == Some(&flight.frame.signature))
        }) {
            InboxPriority::Result
        } else {
            InboxPriority::Update
        }
    }

    fn save_inbox(
        &mut self,
        payload: InboxPayload,
        priority: InboxPriority,
        chat: Option<Ulid>,
        page: Option<PageSaved>,
    ) {
        let (Some(storage), Some(device)) = (&mut self.storage, &self.device) else {
            return self.storage_failed(StorageError::Corrupt);
        };
        let Ok(plain) = serde_json::to_vec(&payload).map(zeroize::Zeroizing::new) else {
            return self.storage_failed(StorageError::Corrupt);
        };
        let Ok(record_id) = Ulid::new() else {
            return self.storage_failed(StorageError::Io);
        };
        let Ok(sealed) = device.inbox_payload(&storage.scope.hostname, record_id, &plain, false)
        else {
            return self.storage_failed(StorageError::Io);
        };
        let Some(order) = storage.order.checked_add(1) else {
            return self.storage_failed(StorageError::Corrupt);
        };
        storage.order = order;
        let record = InboxRecord {
            id: record_id,
            order,
            priority,
            chat,
            sealed: Bytes(sealed.to_vec()),
        };
        let id = self.next_id;
        self.next_id += 1;
        storage.inserting.insert(
            id,
            InboxSave {
                record: record.clone(),
                payload,
                page,
            },
        );
        self.write_store(
            EventWriteFor::Inbox(id),
            EventStoreRequest::Commit {
                transaction: Box::new(EventTransaction {
                    inbox_insert: Some(record),
                    ..EventTransaction::default()
                }),
            },
        );
    }

    /// Dispatch saved work by priority. Live messages wait for a sync covering their chat.
    fn drain_inbox(&mut self) {
        while let Some(storage) = self.storage.as_ref().filter(|store| {
            store.status == StorageStatus::Ready
                && !store
                    .waiting
                    .values()
                    .any(|wait| matches!(wait, EventStoreWait::Previews))
        }) {
            let next = storage
                .ready
                .iter()
                .enumerate()
                .filter(|(_, save)| {
                    !matches!(save.payload, InboxPayload::Rows { live: true, .. })
                        || save.rows().iter().all(|row| !self.syncing(row.chat))
                })
                .min_by_key(|(_, save)| (save.record.priority, save.record.order));
            let Some((index, _)) = next else {
                break;
            };
            let Some(storage) = self.storage.as_mut() else {
                break;
            };
            let InboxSave {
                record,
                payload,
                page,
            } = storage.ready.swap_remove(index);
            match payload {
                InboxPayload::Rows { rows, last, live } => self.process_rows(RowsSave {
                    rows,
                    last,
                    live,
                    page,
                    inbox: Some(record),
                }),
                InboxPayload::Frame(frame) => self.process_saved_frame(*frame, record),
                InboxPayload::Rest {
                    job,
                    attempt,
                    status,
                    body,
                } => {
                    self.consume_frame(record);
                    self.apply_outbox_rest(job, attempt, status, &body.0);
                }
            }
        }
    }

    fn rows_saved(&mut self, id: u64) {
        if let Some(save) = self.rows_saving.remove(&id) {
            self.process_rows(save);
        }
    }

    /// The platform kept the raw rows. A sync page can advance and the consumer can apply them.
    fn process_rows(&mut self, save: RowsSave) {
        if let Some(record) = save.inbox
            && let Some(storage) = self.storage.as_mut()
        {
            storage
                .consumed
                .insert(record.order, (record, save.rows.clone()));
            self.dirty = true;
        }
        let live = save.live;
        for event in save.rows.call_list {
            self.call_row(event, false);
        }
        for event in save.rows.chat_event_list {
            self.chat_event(event, live);
        }
        let mut affected = Vec::new();
        for message in save.rows.message_list {
            if message.kind.is_none() {
                self.clear_cached_preview(message.chat, message.seq);
            }
            let state = self.chat(message.chat);
            state.latest_seq = state.latest_seq.max(message.seq);
            if message.kind.is_none() {
                state.reopen_rows.remove(&message.seq);
            }
            let chat = message.chat;
            let handled = message.seq <= state.known.unwrap_or(0);
            if message.kind.is_none() {
                self.cancel_downloads(|file| {
                    file.attachment.chat == chat && file.attachment.seq == message.seq
                });
            }
            if handled {
                self.handle(chat, vec![message]);
            } else {
                self.chat(chat).saved_ahead.insert(message.seq, message);
            }
            if !affected.contains(&chat) {
                affected.push(chat);
            }
        }
        for chat in &affected {
            let state = self.chat(*chat);
            let mut seq = state.known.unwrap_or(0);
            let mut ready = Vec::new();
            while let Some(message) = state.saved_ahead.remove(&seq.saturating_add(1)) {
                ready.push(message);
                seq += 1;
            }
            self.handle(*chat, ready);
        }
        if let Some(last) = save.last
            && self.since.is_none_or(|since| since < last.at)
        {
            self.since = Some(last.at);
            if let Some(device) = self.device.as_mut() {
                device.set_since(last.at);
                self.dirty = true;
            }
        }
        match save.page {
            Some(PageSaved::Sync {
                chat,
                more,
                generation,
            }) if generation == self.sync_generation && self.sync_run.is_some() => {
                let Some(after) = save.last.filter(|_| more) else {
                    return self.sync_ended(!more);
                };
                let reference = reference();
                let frame = ClientFrame::Sync {
                    reference,
                    since: None,
                    after: Some(after),
                    chat,
                };
                if !self.ask(frame, reference, Waiting::Sync { chat }) {
                    self.sync_ended(false);
                }
            }
            Some(PageSaved::Range { chat, generation }) if generation == self.sync_generation => {
                self.chat(chat).repairing = false;
                self.settle(chat);
            }
            None => {
                for chat in affected {
                    self.settle(chat);
                }
            }
            _ => {}
        }
        self.archive_synced();
    }

    /// The platform could not keep rows. `since` stays, so the next `sync` brings them again.
    fn rows_save_failed(&mut self, id: u64) {
        let Some(save) = self.rows_saving.remove(&id) else {
            return;
        };
        self.fail_rows(save.page);
    }

    fn fail_rows(&mut self, page: Option<PageSaved>) {
        self.error(
            "archive_failed",
            "These messages could not be kept on this device",
        );
        match page {
            Some(PageSaved::Sync { generation, .. }) if generation == self.sync_generation => {
                self.sync_ended(false);
            }
            Some(PageSaved::Range { chat, generation }) if generation == self.sync_generation => {
                let state = self.chat(chat);
                state.repairing = false;
                state.repair_failed = true;
            }
            _ => {}
        }
    }

    /// The `sync` ended. Its chats settle or repair their sequence gaps before they settle.
    fn sync_ended(&mut self, complete: bool) {
        let Some(run) = self.sync_run.take() else {
            return;
        };
        let mut chat_list: Vec<Ulid> = match run.chat {
            Some(chat) => vec![chat],
            None => self.chats.keys().copied().collect(),
        };
        chat_list.sort();
        if run.chat.is_none() {
            self.archive_sync_pending = true;
            if let Some(storage) = self.storage.as_mut() {
                storage.outbox_synced = complete;
            }
        }
        let refill_queued = self
            .sync_next
            .iter()
            .any(|(scope, since)| *scope == run.chat && since.is_none());
        for chat in &chat_list {
            let state = self.chat(*chat);
            state.repair_failed = false;
            if run.chat.is_some()
                && !refill_queued
                && (!state.refresh_archive || (run.full && complete))
            {
                state.refill.clear();
                if state.refresh_archive {
                    state.refresh_archive = false;
                    self.dirty = true;
                }
            }
        }
        for chat in chat_list {
            self.settle(chat);
        }
        self.archive_synced();
        if !self.sync_next.is_empty() {
            let (scope, since) = self.sync_next.remove(0);
            self.start_sync(scope, since);
        }
    }

    fn archive_synced(&mut self) {
        if self.archive_sync_pending
            && self.storage.as_ref().is_none_or(|storage| {
                storage.ready.is_empty()
                    && storage.inserting.is_empty()
                    && storage.consumed.is_empty()
                    && self.rows_saving.is_empty()
            })
            && self.chats.values().all(|state| {
                !state.repairing
                    && !state.repair_failed
                    && state.known.unwrap_or(0) >= state.latest_seq
            })
        {
            self.archive_sync_pending = false;
            self.event(Event::ArchiveSynced);
        }
    }

    /// The chat has caught up with what it knew of: live frames kept meanwhile are handled, a
    /// commit that lost goes again, and what was in flight is resent if it was not found.
    fn settle(&mut self, chat: Ulid) {
        if self.syncing(chat) || !self.chats.contains_key(&chat) {
            return;
        }
        let mut buffer = std::mem::take(&mut self.chat(chat).buffer);
        buffer.sort_by_key(|message| message.seq);
        for message in buffer {
            self.live(message);
        }
        let state = self.chat(chat);
        if state.repairing || state.repair_failed {
            return;
        }
        let known = state.known.unwrap_or(0);
        if known < state.latest_seq {
            if self
                .rows_saving
                .values()
                .any(|save| save.rows.message_list.iter().any(|row| row.chat == chat))
                || self.storage.as_ref().is_some_and(|storage| {
                    storage
                        .inserting
                        .values()
                        .chain(&storage.ready)
                        .any(|save| save.rows().iter().any(|row| row.chat == chat))
                })
            {
                return;
            }
            let state = self.chat(chat);
            let last_seq = state
                .saved_ahead
                .first_key_value()
                .map_or(state.latest_seq, |(seq, _)| seq - 1);
            self.repair_range(chat, known + 1, last_seq);
            return;
        }
        self.chat(chat).catching_up = false;
        let listed_epoch = self
            .behind
            .iter()
            .position(|(listed_chat, _)| *listed_chat == chat)
            .map(|i| self.behind.swap_remove(i).1);
        let current = self
            .device
            .as_ref()
            .and_then(|device| device.epoch(chat).ok());
        if let Some(current) = current
            && (listed_epoch.is_some_and(|epoch| epoch > current)
                || self
                    .chat(chat)
                    .waiting
                    .iter()
                    .any(|message| message.epoch.unwrap_or(0) > current))
        {
            self.rejoin(chat);
        } else if self.storage.is_some()
            && current.is_none()
            && self.socket == Socket::Up
            && !self.restoring.contains(&chat)
            && self
                .chats
                .get(&chat)
                .is_some_and(|state| !state.joining && !state.waiting.is_empty())
        {
            // A saved page from a previous connection can precede the first current chat list.
            // Once the current sync ends, the chat either has a join in progress or cannot open it.
            self.release(chat);
        }
        if let Some(plan) = self.chat(chat).retry.take() {
            let due = match self.device.as_ref() {
                Some(device) => matches!(device.rotation_due(chat, self.now), Ok(true)),
                None => false,
            };
            match plan {
                // Someone else rotated meanwhile.
                Plan::Rotate if !due => self.chat(chat).rotating = false,
                plan => self.chat(chat).plan_list.push(plan),
            }
        }
        let state = self.chat(chat);
        if state.verify {
            state.verify = false;
            self.verifying = self.verifying.saturating_sub(1);
            self.resend(chat);
        }
    }

    /// A message pushed live. It is saved before processing, and waits for its predecessors.
    fn live(&mut self, message: MessageFrame) {
        let chat = message.chat;
        if self.storage.is_none() && self.syncing(chat) {
            self.chat(chat).buffer.push(message);
            return;
        }
        let state = self.chat(chat);
        state.latest_seq = state.latest_seq.max(message.seq);
        let last = SyncPosition {
            at: message.server_saved_at.unwrap_or(0),
            chat,
            seq: message.seq,
            n: 0,
        };
        self.save_rows(ArchiveRows::messages(vec![message]), Some(last), None);
    }

    fn repair_range(&mut self, chat: Ulid, first_seq: u64, last_seq: u64) {
        let reference = reference();
        let sent = self.ask(
            ClientFrame::MessageRange {
                reference,
                chat,
                first_seq,
                last_seq,
            },
            reference,
            Waiting::Range {
                chat,
                first_seq,
                last_seq,
            },
        );
        self.chat(chat).repairing = sent;
    }

    fn range_page(&mut self, reference: Ulid, chat: Ulid, messages: Vec<MessageFrame>, more: bool) {
        let Some(Waiting::Range {
            chat: scope,
            first_seq,
            last_seq,
        }) = self.waiting.remove(&reference)
        else {
            return;
        };
        let expected = first_seq..=last_seq;
        let valid = chat == scope
            && !messages.is_empty()
            && u64::try_from(messages.len()).is_ok_and(|len| len <= last_seq - first_seq + 1)
            && messages
                .iter()
                .zip(expected)
                .all(|(row, seq)| row.chat == chat && row.seq == seq)
            && messages
                .last()
                .is_some_and(|row| more == (row.seq < last_seq));
        if !valid {
            return self.repair_failed(
                scope,
                "bad_frame",
                "The server returned an incomplete message range",
            );
        }
        self.save_rows(
            ArchiveRows::messages(messages),
            None,
            Some(PageSaved::Range {
                chat,
                generation: self.sync_generation,
            }),
        );
    }

    fn repair_failed(&mut self, chat: Ulid, code: &str, message: &str) {
        let state = self.chat(chat);
        state.repairing = false;
        state.repair_failed = true;
        self.error(code, message);
    }

    /// A device whose stamp checked out: if it is this account's, the platform hears of it, so it
    /// counts unread without this account's own messages.
    fn own_device(&mut self, account: Ulid, device: Ulid) {
        if self.account == Some(account) && !self.own_devices.contains(&device) {
            self.own_devices.push(device);
            self.event(Event::OwnDevices {
                device_list: self.own_devices.clone(),
            });
        }
    }

    /// One row of a call: its end noted, shown once, and, when it came live, kept.
    fn call_row(&mut self, event: CallEvent, live: bool) {
        if live {
            let last = SyncPosition {
                at: event.server_at,
                chat: event.chat,
                seq: event.call_seq,
                n: event.n,
            };
            let rows = ArchiveRows {
                call_list: vec![event],
                ..ArchiveRows::default()
            };
            return self.save_rows(rows, Some(last), None);
        }
        if let Some(call) = self
            .call
            .as_mut()
            .filter(|call| call.chat == event.chat && call.call_seq == event.call_seq)
            && event.n > call.recording_n
        {
            match event.kind {
                CallEventKind::RecordingStarted => {
                    call.recording_n = event.n;
                    call.recording = true;
                    self.save_call_key();
                }
                CallEventKind::RecordingLimit | CallEventKind::RecordingFailed => {
                    call.recording_n = event.n;
                    call.recording = false;
                }
                _ => {}
            }
        }
        if event.kind == CallEventKind::End {
            let outcome = event.outcome.unwrap_or(CallOutcome::Missed);
            self.call_ends
                .insert((event.chat, event.call_seq), (outcome, event.server_at));
        }
        self.call_event(event);
    }

    /// Handles messages in order from the next one: commits applied, what was in flight matched,
    /// and the rest opened.
    fn handle(&mut self, chat: Ulid, message_list: Vec<MessageFrame>) {
        let mut opened = Vec::new();
        let mut changed = false;
        for message in message_list {
            if self.match_flight(chat, &message) {
                let state = self.chat(chat);
                if message.seq > state.known.unwrap_or(0) {
                    state.known = Some(message.seq);
                    state.known_at = message.server_saved_at.or(state.known_at);
                }
                continue;
            }
            if let Some(known) = self.chat(chat).known
                && message.seq <= known
            {
                // A topic shown again: what was withheld from it opens now.
                let state = self.chat(chat);
                let withheld = matches!(message.kind, Some(Kind::Edit | Kind::Delete))
                    || message
                        .topic
                        .is_some_and(|topic| state.refill.contains(&topic));
                if message.hidden
                    || (withheld && !state.refill.is_empty())
                    || state.reopen_rows.contains(&message.seq)
                {
                    opened.push(message);
                }
                continue;
            }
            let state = self.chat(chat);
            state.known = Some(message.seq);
            state.known_at = message.server_saved_at.or(state.known_at);
            if message.kind == Some(Kind::Commit) {
                if let Applied::Changed = self.apply_commit(chat, &message) {
                    changed = true;
                }
            } else {
                opened.push(message);
            }
        }
        self.open_list(chat, opened, true, true);
        if changed {
            self.after_commits(chat);
        }
    }

    /// Whether this is one of this device's own unanswered messages, now found stored.
    fn match_flight(&mut self, chat: Ulid, message: &MessageFrame) -> bool {
        let mine = match self.device.as_ref() {
            Some(device) => device.record().device,
            None => return false,
        };
        if message.device != Some(mine) {
            return false;
        }
        let mut found = None;
        for (local, flight) in &self.in_flight {
            if flight.matches(message) {
                found = Some((*local, flight.frame.reference, flight.plan.clone()));
            }
        }
        let Some((local, reference, plan)) = found else {
            return false;
        };
        self.waiting.remove(&reference);
        let waiting = match plan {
            Some(plan) => Waiting::Commit { chat, local, plan },
            None => Waiting::Content { chat, local },
        };
        self.stored(waiting, message);
        true
    }

    /// Applies one commit in order. One this device cannot process makes it rejoin, unless the
    /// commit is refused for what it brings in.
    fn apply_commit(&mut self, chat: Ulid, message: &MessageFrame) -> Applied {
        let now = self.now;
        let Some(device) = self.device.as_mut() else {
            return Applied::Nothing;
        };
        // Not in the group: joining takes the newest state anyway.
        let Ok(current) = device.epoch(chat) else {
            return Applied::Nothing;
        };
        let Some(epoch) = message.epoch else {
            self.track_row_problem(message, Some(Problem::Malformed));
            return Applied::Nothing;
        };
        if epoch <= current {
            return Applied::Nothing;
        }
        // Commits are missing below this one, though rows come in order: this device's state is
        // behind what it has kept, so it rejoins.
        if epoch > current + 1 {
            self.wait_commit_repair(message, Problem::MissingKey);
            self.rejoin(chat);
            return Applied::Nothing;
        }
        let mine = message.device == Some(device.record().device);
        let body = match &message.body {
            Some(body) if !mine => body.0.clone(),
            // This device's own commit, from a state it no longer has.
            _ => {
                self.wait_commit_repair(message, Problem::BadCommit);
                self.rejoin(chat);
                return Applied::Nothing;
            }
        };
        match device.process_commit(chat, &body, now) {
            Ok(processed) => {
                self.dirty = true;
                let lost: Vec<_> = self
                    .in_flight
                    .iter()
                    .filter_map(|(&local, attempt)| {
                        (attempt.frame.chat == chat
                            && attempt.frame.epoch == Some(epoch)
                            && attempt.plan.is_some()
                            && self.outbox(local).is_some())
                        .then_some(local)
                    })
                    .collect();
                for local in lost {
                    if let Some(attempt) = self.in_flight.remove(&local) {
                        self.waiting.remove(&attempt.frame.reference);
                    }
                    self.set_outbox_status(local, OutboxStatus::Queued);
                }
                if processed.removed_self {
                    self.event(Event::ChatLeft { chat });
                    return Applied::Nothing;
                }
                Applied::Changed
            }
            Err(error) if refused_for_safety(&error) => {
                self.error("bad_commit", &error.to_string());
                self.track_row_problem(message, Some(Problem::BadCommit));
                Applied::Nothing
            }
            Err(_) => {
                self.wait_commit_repair(message, Problem::BadCommit);
                self.rejoin(chat);
                Applied::Nothing
            }
        }
    }

    fn wait_commit_repair(&mut self, message: &MessageFrame, problem: Problem) {
        if self.storage.is_some() {
            self.chat(message.chat)
                .commit_waiting
                .push((message.clone(), problem));
        }
    }

    fn finish_commit_repair(&mut self, chat: Ulid) {
        let current = self
            .device
            .as_ref()
            .and_then(|device| device.epoch(chat).ok());
        let waiting = std::mem::take(&mut self.chat(chat).commit_waiting);
        for (message, problem) in waiting {
            if current
                .zip(message.epoch)
                .is_none_or(|(have, needed)| have < needed)
            {
                // Commits do not open with a history key. A failed rejoin leaves the signed
                // commit and the failure without putting it on the content reopen list.
                self.track_row_problem(&message, Some(Problem::BadCommit));
                if problem == Problem::MissingKey {
                    self.error(
                        "bad_commit",
                        "The missing MLS epochs could not be recovered",
                    );
                }
            }
        }
    }

    /// After applying commits: check the new key's wraps, refresh the devices, and open what
    /// waited for the key.
    fn after_commits(&mut self, chat: Ulid) {
        self.get(format!("/api/v1/chats/{chat}/wraps"), Asked::Wraps { chat });
        self.devices_of(chat);
        if self.storage.is_some() {
            let waiting = std::mem::take(&mut self.chat(chat).waiting);
            self.open_list(chat, waiting, true, true);
        } else {
            self.release(chat);
        }
    }

    /// Shows what waited for this chat's keys as it is, since nothing more is coming for it.
    fn release(&mut self, chat: Ulid) {
        let waiting = std::mem::take(&mut self.chat(chat).waiting);
        self.open_list(chat, waiting, false, false);
    }

    /// Opens what it can. With `wait_device`, holds what comes from a device not yet known for one
    /// fresh device list. With `wait_key`, holds what waits for its epoch, the chat's join or its
    /// restore. Anything else is shown as it is.
    fn open_list(
        &mut self,
        chat: Ulid,
        message_list: Vec<MessageFrame>,
        wait_device: bool,
        wait_key: bool,
    ) {
        self.open_list_with_problems(
            chat,
            message_list,
            wait_device,
            wait_key,
            true,
            &HashMap::new(),
        );
    }

    fn open_list_with_problems(
        &mut self,
        chat: Ulid,
        message_list: Vec<MessageFrame>,
        wait_device: bool,
        wait_key: bool,
        reply_to_capabilities: bool,
        problems: &HashMap<(Ulid, u64), Problem>,
    ) {
        let mut need_devices = false;
        let mut need_catch_up = false;
        let joining = self.chat(chat).joining;
        let restoring = self.restoring.contains(&chat);
        for message in message_list {
            let Some(kind) = message.kind else {
                self.chat(chat).reopen_rows.remove(&message.seq);
                #[cfg(feature = "script")]
                if !message.hidden {
                    self.forget_script_request(chat, message.seq);
                }
                self.event(Event::Removed {
                    chat,
                    seq: message.seq,
                });
                continue;
            };
            if let Some(problem) = problems.get(&(chat, message.seq)) {
                let account = message
                    .device
                    .and_then(|id| self.devices.get(&id))
                    .map(|device| device.account);
                self.show_problem(&message, account, *problem);
                continue;
            }
            if kind == Kind::Commit {
                continue;
            }
            let Some(device) = message.device else {
                self.problem(&message, None, Problem::Malformed);
                continue;
            };
            let Some(known) = self.devices.get(&device).copied() else {
                if wait_device {
                    need_devices = true;
                    self.chat(chat).unknown.push(message);
                } else {
                    self.problem(&message, None, Problem::UnknownDevice);
                }
                continue;
            };
            if kind == Kind::DeviceNotice {
                self.notice(&message, device, known);
                continue;
            }
            if kind == Kind::Line {
                let body = match &message.body {
                    Some(body) => serde_json::from_slice::<LineBody>(&body.0).ok(),
                    None => None,
                };
                let Some(body) = body else {
                    self.problem(&message, Some(known.account), Problem::Malformed);
                    continue;
                };
                for account in &body.account_list {
                    if !self.accounts.contains_key(account) {
                        self.ask_account(*account);
                    }
                }
                self.event(Event::Line {
                    chat,
                    seq: message.seq,
                    device,
                    account: known.account,
                    action: body.action,
                    account_list: body.account_list,
                    saved_at: message.server_saved_at.unwrap_or(0),
                    mine: self.account == Some(known.account),
                });
                continue;
            }
            let signature = match &message.signature {
                Some(signature) => fixed::<64>(&signature.0),
                None => None,
            };
            let (Some(header), Some(signature)) = (message.header(), signature) else {
                self.problem(&message, Some(known.account), Problem::Malformed);
                continue;
            };
            let body = match &message.body {
                Some(body) => body.0.clone(),
                None => Vec::new(),
            };
            if verify_message(&header, &body, &signature, &known.public).is_err() {
                self.problem(&message, Some(known.account), Problem::BadSignature);
                continue;
            }
            if kind == Kind::Delete {
                match message.pointer_seq {
                    Some(target_seq) => {
                        self.verified_delete(&message, target_seq);
                        self.event(Event::Deleted {
                            chat,
                            seq: message.seq,
                            target_seq,
                        });
                    }
                    None => self.problem(&message, Some(known.account), Problem::Malformed),
                }
                continue;
            }
            let mut content = if !header.encrypted {
                content_of(&body, message.content_kind)
            } else {
                let Some(own) = self.device.as_ref() else {
                    return;
                };
                let current = own.epoch(chat).ok();
                match own.open(&header, &body, &signature, &known.public) {
                    Ok(plaintext) => content_of(&plaintext, message.content_kind),
                    Err(error)
                        if wait_key
                            && (self.storage.is_none()
                                || matches!(error, MlsError::NoEpochKey { .. }))
                            && (restoring
                                || (current.is_none()
                                    && (joining
                                        || (self.storage.is_some()
                                            && self.chat(chat).chat_type.is_none())))) =>
                    {
                        self.chat(chat).waiting.push(message);
                        continue;
                    }
                    Err(error)
                        if wait_key
                            && (self.storage.is_none()
                                || matches!(error, MlsError::NoEpochKey { .. }))
                            && matches!(current, Some(current) if header.epoch.unwrap_or(0) > current) =>
                    {
                        need_catch_up = true;
                        self.chat(chat).waiting.push(message);
                        continue;
                    }
                    Err(error) => Opened {
                        problem: self.storage.as_ref().map(|_| match error {
                            MlsError::NoEpochKey { .. } => Problem::MissingKey,
                            MlsError::Decrypt => Problem::CannotDecrypt,
                            _ => Problem::Malformed,
                        }),
                        ..Opened::default()
                    },
                }
            };
            if self.storage.is_none() && content.problem == Some(Problem::Malformed) {
                content.problem = None;
            }
            self.track_row_problem(&message, content.problem);
            let mine = self.account == Some(known.account);
            let end = self.call_ends.get(&(chat, message.seq)).copied();
            let shown = shown(&message, Some(known.account), mine, content, end);
            #[cfg(feature = "script")]
            self.keep_script_receipt(&shown);
            if reply_to_capabilities
                && kind == Kind::Content
                && shown.encrypted
                && !mine
                && self.agent_token.is_none()
                && self
                    .chats
                    .get(&chat)
                    .and_then(|state| state.chat_type)
                    .is_none_or(|chat_type| chat_type == ChatType::Direct)
                && let Some(ScriptCapability::Request { api_version }) =
                    shown.script_capability.as_deref()
                && let Some(own) = self.device.as_ref().map(Device::record)
            {
                let command = Command::ReplyScriptCapabilities {
                    chat,
                    agent: known.account,
                    request: message.seq,
                    api_version: *api_version,
                };
                if let Some(store) = self.storage.as_ref() {
                    // The inbox and saved-row repair can both deliver the same request.
                    let mut digest = Sha256::new();
                    digest.update(b"keryx script capability response");
                    digest.update(own.device.bytes());
                    digest.update(chat.bytes());
                    digest.update(message.seq.to_be_bytes());
                    let hash = digest.finalize();
                    let mut bytes = [0; 16];
                    bytes.copy_from_slice(&hash[..16]);
                    let id = Ulid::from_bytes(bytes);
                    if !store.outbox.values().any(|entry| entry.record.id == id) {
                        self.insert_outbox(
                            id,
                            Some(chat),
                            OutboxPriority::Action,
                            OutboxIntent::User {
                                command: Box::new(command),
                                depends_on: Vec::new(),
                                new_ids: Vec::new(),
                            },
                            ResolvedDependencies::default(),
                        );
                    }
                } else {
                    self.command(command);
                }
            }
            #[cfg(feature = "script")]
            let offer_script = reply_to_capabilities
                && kind == Kind::Content
                && shown.encrypted
                && !mine
                && shown.script_request.is_some()
                && self.agent_token.is_none();
            match (kind, message.pointer_seq) {
                (Kind::Edit, Some(target_seq)) => {
                    if shown.problem.is_none()
                        && self.storage.as_ref().is_some_and(|store| {
                            store
                                .consumed
                                .values()
                                .any(|(_, rows)| rows.message_list.contains(&message))
                        })
                    {
                        let ids: HashSet<_> = shown.files.iter().map(|file| file.id).collect();
                        self.cancel_downloads(|file| {
                            file.attachment.chat == chat
                                && file.attachment.seq == target_seq
                                && !ids.contains(&file.attachment.file)
                        });
                    }
                    self.event(Event::Edited {
                        message: shown,
                        target_seq,
                    });
                }
                _ => self.event(Event::Message { message: shown }),
            }
            #[cfg(feature = "script")]
            if offer_script {
                self.event(Event::ScriptOffered {
                    chat,
                    seq: message.seq,
                });
            }
        }
        if need_devices && !self.chat(chat).fetching_devices {
            self.devices_of(chat);
        }
        if need_catch_up && (self.storage.is_none() || !self.syncing(chat)) {
            let since = self.chat(chat).known_at.or(self.since);
            self.start_sync(Some(chat), since);
        }
    }

    fn problem(&mut self, message: &MessageFrame, account: Option<Ulid>, problem: Problem) {
        self.track_row_problem(message, Some(problem));
        self.show_problem(message, account, problem);
    }

    fn show_problem(&mut self, message: &MessageFrame, account: Option<Ulid>, problem: Problem) {
        if message.kind == Some(Kind::DeviceNotice)
            && let Some(device) = message.device
        {
            self.event(Event::Notice {
                chat: message.chat,
                seq: message.seq,
                device,
                saved_at: message.server_saved_at.unwrap_or(0),
                problem: Some(problem),
            });
            return;
        }
        let mine = account.is_some() && account == self.account;
        let mut shown = shown(message, account, mine, Opened::default(), None);
        shown.problem = Some(problem);
        self.event(Event::Message { message: shown });
    }

    fn track_row_problem(&mut self, message: &MessageFrame, problem: Option<Problem>) {
        let Some(storage) = self.storage.as_mut() else {
            return;
        };
        if !storage
            .consumed
            .values()
            .any(|(_, rows)| rows.message_list.contains(message))
        {
            return;
        }
        let state = self.chats.entry(message.chat).or_default();
        let key = (message.chat, message.seq);
        match problem {
            Some(Problem::MissingKey) => {
                state.reopen_rows.insert(message.seq);
                storage.problems.insert(key, problem);
            }
            Some(_) => {
                state.reopen_rows.remove(&message.seq);
                storage.problems.insert(key, problem);
            }
            None if state.reopen_rows.remove(&message.seq) => {
                storage.problems.insert(key, None);
            }
            None => return,
        }
        self.dirty = true;
    }

    #[cfg(feature = "script")]
    fn keep_script_receipt(&mut self, shown: &Shown) {
        if self.storage.is_some()
            && self.agent_token.is_none()
            && shown.mine
            && shown.encrypted
            && shown.problem.is_none()
            && let (Some(result), Some(device)) = (&shown.script_result, shown.device)
            && result.request < shown.seq
        {
            let key = (shown.chat, result.request);
            if let std::collections::btree_map::Entry::Vacant(entry) =
                self.script_completions.entry(key)
            {
                entry.insert(crate::script::Completion {
                    chat: shown.chat,
                    request: result.request,
                    status: result.status.clone(),
                    result: shown.seq,
                    device,
                });
                self.dirty = true;
            }
        }
    }

    #[cfg(feature = "script")]
    fn forget_script_request(&mut self, chat: Ulid, seq: u64) {
        let key = (chat, seq);
        self.script_claims.remove(&key);
        if self.script_runs.remove(&key).is_some() {
            self.script_cleanup_pending = true;
            self.dirty = true;
        }
        if self.script_completions.remove(&key).is_some() {
            self.dirty = true;
        }
    }

    fn verified_delete(&mut self, message: &MessageFrame, target: u64) {
        if let Some(storage) = self.storage.as_mut()
            && storage
                .consumed
                .values()
                .any(|(_, rows)| rows.message_list.contains(message))
        {
            storage.verified_deletes.insert((message.chat, message.seq));
            #[cfg(feature = "script")]
            self.forget_script_request(message.chat, target);
            self.chat(message.chat).reopen_rows.remove(&target);
            self.clear_cached_preview(message.chat, target);
            self.cancel_downloads(|file| {
                file.attachment.chat == message.chat && file.attachment.seq == target
            });
        }
    }

    fn clear_cached_preview(&mut self, chat: Ulid, seq: u64) {
        self.update_cached_chat(chat, |item| {
            if item.last_content_seq == Some(seq) {
                item.last_content = None;
                item.last_content_seq = None;
            }
        });
    }

    /// A new device's notice, whose signature is the device's stamp from this account's master
    /// key.
    fn notice(&mut self, message: &MessageFrame, device: Ulid, known: KnownDevice) {
        let problem =
            (!self.notice_verified(message, device, known)).then_some(Problem::BadSignature);
        self.track_row_problem(message, problem);
        self.event(Event::Notice {
            chat: message.chat,
            seq: message.seq,
            device,
            saved_at: message.server_saved_at.unwrap_or(0),
            problem,
        });
    }

    fn notice_verified(
        &mut self,
        message: &MessageFrame,
        device: Ulid,
        known: KnownDevice,
    ) -> bool {
        let stamp = match &message.signature {
            Some(signature) => fixed::<64>(&signature.0),
            None => None,
        };
        if let (Some(stamp), Some(own)) = (stamp, self.device.as_mut())
            && Some(known.account) == self.account
        {
            let record = DeviceRecord {
                account: known.account,
                device,
                device_public: known.public,
                master_public: known.master,
                stamp,
            };
            return own.check_device(&record).is_ok();
        }
        false
    }

    /// Checks a device's ending statement, then commits its removal from every chat it is in.
    fn revoked(
        &mut self,
        account: Ulid,
        ended: Ulid,
        statement: &[u8],
        inbox: Option<InboxRecord>,
    ) {
        let Some(signature) = fixed::<64>(statement) else {
            return self.bad_revocation(inbox);
        };
        let master = match self.accounts.get(&account) {
            Some(info) => match &info.master_public {
                Some(master) => fixed::<32>(&master.0),
                None => None,
            },
            None => {
                // Checked once the account's keys arrive.
                self.revocations.push(Revocation {
                    account,
                    ended,
                    statement: statement.to_vec(),
                    inbox,
                });
                return self.ask_account(account);
            }
        };
        let mut proven = false;
        if let Some(master) = master {
            proven = verify_revocation(&master, &account, &ended, &signature).is_ok();
        }
        if !proven && let Some(known) = self.devices.get(&ended) {
            proven = known.account == account
                && verify_logout(&known.public, &account, &ended, &signature).is_ok();
        }
        if !proven {
            return self.bad_revocation(inbox);
        }
        let Some(device) = self.device.as_ref() else {
            return;
        };
        if device.record().device == ended {
            return self.ended();
        }
        let mut chat_list = device.chats_with_device(ended);
        chat_list.sort();
        if let Some(record) = inbox
            && let Some(storage) = self.storage.as_mut()
        {
            storage.revoking.push(Revoking {
                record,
                device: ended,
                chats: chat_list.clone(),
            });
        }
        for chat in chat_list {
            if self.in_flight.values().any(|flight| {
                flight.frame.chat == chat
                    && matches!(&flight.plan, Some(Plan::Remove { device_list, .. })
                        if device_list.contains(&ended))
            }) {
                continue;
            }
            let state = self.chat(chat);
            if state.plan_list.iter().any(|plan| {
                matches!(plan, Plan::Remove { device_list, .. } if device_list.contains(&ended))
            }) {
                continue;
            }
            state.plan_list.push(Plan::Remove {
                device_list: vec![ended],
                removed: Vec::new(),
            });
        }
    }

    fn bad_revocation(&mut self, inbox: Option<InboxRecord>) {
        if let Some(record) = inbox {
            self.consume_frame(record);
        }
        self.error(
            "bad_signature",
            "A device's ending statement does not verify",
        );
    }

    fn finish_revocations(&mut self) {
        let (Some(storage), Some(device)) = (&mut self.storage, &self.device) else {
            return;
        };
        let mut finished = Vec::new();
        storage.revoking.retain(|pending| {
            if pending.chats.iter().any(|chat| {
                self.chats.get(chat).is_some_and(|state| state.joining)
                    || device.member_list(*chat).is_ok_and(|members| {
                        members.iter().any(|member| member.device == pending.device)
                    })
            }) {
                return true;
            }
            finished.push(pending.record.clone());
            false
        });
        for record in finished {
            self.consume_frame(record);
        }
    }

    /// With the words' keys, unwraps every key this account was given in this chat.
    fn restore_chat(&mut self, chat: Ulid) {
        if self.keys.is_some() {
            self.restoring.insert(chat);
            self.get(format!("/api/v1/chats/{chat}/wraps"), Asked::Wraps { chat });
        }
    }

    /// Once no chat is left to restore, the words' keys go.
    fn restore_done(&mut self, chat: Ulid) {
        if self.restoring.remove(&chat) && self.restoring.is_empty() {
            self.keys = None;
        }
    }

    /// This chat's restore cannot finish, so what waited for it is shown as it is.
    fn restored_without(&mut self, chat: Ulid) {
        if self.restoring.contains(&chat) {
            self.restore_done(chat);
            self.release(chat);
        }
    }

    // ---------------------------------------------------------------------------------------------
    // REST replies
    // ---------------------------------------------------------------------------------------------

    fn replied(&mut self, id: u64, status: u16, body: &str) {
        let Some(mut request) = self.asked.remove(&id) else {
            return;
        };
        let transient = status == 0 || status == 429 || status >= 500;
        if transient
            && (background(&request.asked)
                || matches!(
                    request.asked,
                    Asked::Challenge {
                        credentials: Credentials::Agent { .. }
                    } | Asked::Login {
                        credentials: Credentials::Agent { .. },
                        ..
                    }
                ))
        {
            if let Asked::PutChunk { upload, .. } = request.asked
                && let Some(going) = self.uploads.get(&upload)
                && going.retained
                && let Some(file) = going.files.get(going.current)
            {
                request.method = "GET".to_string();
                request.path = format!("/api/v1/files/{}", file.info.id);
                request.bytes = None;
                request.asked = Asked::UploadStatus { upload };
            }
            let at = backoff(self.now, request.attempt);
            request.attempt += 1;
            self.later.push((at, request));
            return;
        }
        let scope = match &request.asked {
            Asked::Setup { .. }
            | Asked::Register { .. }
            | Asked::Challenge { .. }
            | Asked::Login { .. }
            | Asked::Captcha => Some(FailureScope::Account),
            Asked::AccountKeys
            | Asked::KeysCheck
            | Asked::DeviceId { .. }
            | Asked::RegisterDevice { .. } => Some(FailureScope::Recovery),
            _ => None,
        };
        let prior_scope = std::mem::replace(&mut self.failure_scope, scope);
        if !(200..300).contains(&status) {
            let (code, message) = if status == 0 {
                (
                    "offline".to_string(),
                    "The server could not be reached".to_string(),
                )
            } else {
                match serde_json::from_str::<RefusedReply>(body) {
                    Ok(refused) => (refused.code, refused.message),
                    Err(_) => (
                        format!("http_{status}"),
                        "The server's reply could not be read".to_string(),
                    ),
                }
            };
            self.rest_refused(request, status, &code, &message);
        } else {
            self.reply(request.asked, body);
        }
        self.failure_scope = prior_scope;
    }

    fn reply(&mut self, asked: Asked, body: &str) {
        match asked {
            Asked::OutboxProbe { local, attempt } => self.outbox_probe(local, attempt, body),
            Asked::CreateFile { upload } => {
                if let Some(FileReply { file }) = self.data(body) {
                    self.file_created(upload, file);
                } else {
                    self.upload_stopped(upload, "bad_reply");
                }
            }
            Asked::UploadStatus { upload } => {
                let Some(FileStatusReply {
                    size,
                    chunks,
                    received,
                }) = self.data(body)
                else {
                    return self.upload_stopped(upload, "bad_reply");
                };
                let Some(going) = self.uploads.get_mut(&upload) else {
                    return;
                };
                let Some(current) = going.files.get_mut(going.current) else {
                    return;
                };
                if size != file::sealed_size(current.info.size)
                    || chunks != current.info.chunks
                    || received > chunks
                {
                    return self.upload_stopped(upload, "bad_file");
                }
                current.next = received;
                self.upload_progress(upload);
            }
            Asked::PutChunk { upload, n } => self.chunk_put(upload, n),
            // A chunk's reply arrives as `Fetched`, so only a refusal's text reaches here.
            Asked::GetChunk { handle, .. } => self.download_failed(handle, "bad_reply"),
            Asked::Register {
                username,
                password,
                captcha,
            } => {
                if let Some(AccountReply { .. }) = self.data(body) {
                    // Registering used the captcha up. Login checks another one.
                    if captcha.is_some() {
                        self.event(Event::Registered { username });
                    } else {
                        self.log_in(username, password, None);
                    }
                }
            }
            Asked::Setup { password, captcha } => {
                if let Some(SetupReply { username, .. }) = self.data(body) {
                    self.log_in(username, password, captcha);
                }
            }
            Asked::Captcha => {
                if let Some(CaptchaReply { id, image }) = self.data(body) {
                    self.event(Event::Captcha { id, image });
                }
            }
            Asked::Challenge { credentials } => {
                let Some(ChallengeReply { challenge, account }) = self.data(body) else {
                    return;
                };
                if let Some(storage) = &self.storage {
                    if account != storage.scope.account {
                        return self
                            .error("wrong_account", "This worker belongs to another account");
                    }
                    return self.prove_and_log_in(credentials, challenge);
                }
                if self.device.is_some() {
                    return self.prove_and_log_in(credentials, challenge);
                }
                // The platform loads this account's slots, if it keeps any, and answers.
                self.opening = Some(Opening {
                    account,
                    credentials,
                    challenge,
                });
                self.out.push(Output::Open { account });
            }
            Asked::Login { credentials, .. } => {
                let Some(LoginReply {
                    account,
                    device,
                    token,
                    bootstrap,
                }) = self.data(body)
                else {
                    return;
                };
                if self
                    .device
                    .as_ref()
                    .is_some_and(|own| own.record().account != account)
                    || self
                        .storage
                        .as_ref()
                        .is_some_and(|storage| storage.scope.account != account)
                {
                    return self.error("wrong_account", "This device belongs to another account");
                }
                if let Some(bootstrap) = bootstrap {
                    if !matches!(credentials, Credentials::Agent { .. })
                        || device.is_some()
                        || self.device.is_some()
                    {
                        return self.error("bad_reply", "Unexpected agent bootstrap");
                    }
                    self.agent_activation = Some(AgentActivation::AwaitingWords(bootstrap));
                } else if device.is_some() {
                    self.agent_activation = None;
                }
                let kept = token.map(Secret);
                if kept.is_some() {
                    self.token = kept.clone();
                }
                self.account = Some(account);
                self.stopped = false;
                self.session_lost = false;
                self.limited = false;
                // An agent learns its username from its own info, so its `SignedIn` waits for it.
                let signed_in = match credentials {
                    Credentials::Password { username, .. } => {
                        self.username = Some(username.clone());
                        self.event(Event::SignedIn {
                            account,
                            username,
                            device,
                        });
                        None
                    }
                    Credentials::Agent { .. } => Some(device),
                };
                if kept.is_some()
                    && !matches!(
                        self.agent_activation,
                        Some(AgentActivation::AwaitingWords(_))
                    )
                {
                    self.event(Event::Token { token: kept });
                }
                self.asked_accounts.insert(account);
                self.get(
                    format!("/api/v1/accounts/{account}"),
                    Asked::Me { signed_in },
                );
            }
            Asked::Me { signed_in } => {
                let Some(info) = self.data::<AccountInfo>(body) else {
                    return;
                };
                if let Some(device) = signed_in {
                    self.username = Some(info.username.clone());
                    self.event(Event::SignedIn {
                        account: info.id,
                        username: info.username.clone(),
                        device,
                    });
                }
                let restore = info.master_public.is_some();
                self.account_known(info);
                if self.device.is_some() {
                    if self.socket == Socket::Down {
                        self.connect();
                    }
                } else {
                    self.event(Event::NeedWords { restore });
                }
            }
            Asked::Account { .. } => {
                if let Some(info) = self.data::<AccountInfo>(body) {
                    self.account_known(info);
                }
            }
            Asked::AccountKeys => self.keys_set(),
            Asked::KeysCheck => {
                let Some(info) = self.data::<AccountInfo>(body) else {
                    return;
                };
                let (Some(account), Some(keys)) = (self.account, self.keys.as_ref()) else {
                    return;
                };
                let ours = self.keys_body(keys, account);
                if info.master_public == Some(ours.master_public)
                    && info.account_public == Some(ours.account_public)
                {
                    return self.keys_set();
                }
                self.keys = None;
                self.error("keys_set", "This account already has other words");
            }
            Asked::DeviceId { restore } => {
                let Some(DeviceReply { device: id }) = self.data(body) else {
                    return;
                };
                let (Some(account), Some(keys)) = (self.account, self.keys.as_ref()) else {
                    return;
                };
                let device = match Device::create(keys, account, id) {
                    Ok(device) => device,
                    Err(error) => return self.error("device_failed", &error.to_string()),
                };
                let record = device.record();
                let body = RegisterDeviceBody {
                    device: id,
                    public_key: Bytes(record.device_public.to_vec()),
                    stamp: Bytes(record.stamp.to_vec()),
                    platform: self.platform.platform,
                    os: self.platform.os.clone(),
                    os_version: self.platform.os_version.clone(),
                    web_platform: self.platform.web_platform.clone(),
                    web_platform_version: self.platform.web_platform_version.clone(),
                };
                self.request(
                    "POST",
                    "/api/v1/devices".to_string(),
                    Some(&body),
                    Asked::RegisterDevice {
                        device: Box::new(device),
                        restore,
                    },
                );
            }
            Asked::RegisterDevice { device, restore } => self.registered(*device, restore),
            Asked::KeyPackageCount => {
                let Some(CountReply { count }) = self.data(body) else {
                    return;
                };
                if count >= KEY_PACKAGES {
                    return;
                }
                let Some(device) = self.device.as_ref() else {
                    return;
                };
                let mut body_list = Vec::new();
                for _ in count..KEY_PACKAGES {
                    match device.key_package() {
                        Ok(package) => body_list.push(Bytes(package)),
                        Err(error) => return self.error("key_package_failed", &error.to_string()),
                    }
                }
                self.dirty = true;
                let body = KeyPackagesBody { body_list };
                self.request(
                    "POST",
                    "/api/v1/key_packages".to_string(),
                    Some(&body),
                    Asked::KeyPackageUpload,
                );
            }
            Asked::KeyPackageUpload => {}
            Asked::CreateChat { account } => {
                let Some(ChatReply { chat, .. }) = self.data(body) else {
                    self.starting.remove(&account);
                    return;
                };
                self.open_direct(account, chat, None);
            }
            Asked::DirectPackages {
                peer,
                own,
                mut packages,
            } => {
                let Some(KeyPackageListReply { key_package_list }) = self.data(body) else {
                    return self.direct_failed(
                        peer,
                        None,
                        "bad_reply",
                        "Could not prepare chat encryption",
                    );
                };
                if !own && key_package_list.is_empty() {
                    return self.direct_failed(
                        peer,
                        None,
                        "no_key_packages",
                        "That person has no device ready to join the chat",
                    );
                }
                packages.extend(key_package_list);
                if own {
                    self.publish_direct(peer, packages);
                } else {
                    self.ask_direct_packages(peer, true, packages);
                }
            }
            Asked::PublishDirect { peer, candidate } => {
                let Some(ChatReply { chat, .. }) = self.data(body) else {
                    return self.direct_failed(
                        peer,
                        Some(candidate),
                        "bad_reply",
                        "Could not open the direct chat",
                    );
                };
                self.open_direct(peer, chat, Some(candidate));
            }
            Asked::StartInfo { chat } | Asked::JoinInfo { chat } => {
                let Some(GroupInfoReply { group_info, .. }) = self.data(body) else {
                    self.chat(chat).joining = false;
                    self.restored_without(chat);
                    return self.fail_chat(chat, "bad_reply");
                };
                // A Welcome brought this device in meanwhile.
                if self.joined(chat) {
                    return;
                }
                // An invited account joins with its invitation.
                let mut invite = None;
                if let (Some(me), Some(invitation)) = (self.account, self.invitations.get(&chat)) {
                    invite = Some(InviteStatement {
                        account: me,
                        device: invitation.device,
                        signature: invitation.signature.clone(),
                    });
                }
                self.queue_plan(
                    chat,
                    Plan::Join {
                        group_info: group_info.0,
                        invite,
                    },
                );
            }
            Asked::Claim {
                chat,
                mut account_list,
                mut package_list,
                ..
            } => {
                if let Some(KeyPackageListReply { key_package_list }) = self.data(body) {
                    let own = self.device.as_ref().map(|device| device.record().device);
                    for package in key_package_list {
                        if Some(package.device) != own {
                            package_list.push(package);
                        }
                    }
                }
                self.claim_next(chat, &mut account_list, package_list);
            }
            Asked::ChatPhotoFile { chat, topic, photo } => {
                let Some(FileReply { file }) = self.data(body) else {
                    return self.error("bad_reply", "No file came back");
                };
                let sealed = photo.sealed.clone();
                self.issue(Request {
                    method: "PUT".to_string(),
                    path: format!("/api/v1/files/{file}/chunks/0"),
                    body: None,
                    bytes: Some(sealed),
                    raw: false,
                    asked: Asked::ChatPhotoChunk {
                        chat,
                        topic,
                        file,
                        photo,
                    },
                    attempt: 0,
                });
            }
            Asked::ChatPhotoChunk {
                chat,
                topic,
                file,
                photo,
            } => self.chat_photo_up(chat, topic, file, *photo),
            Asked::Requests { chat } => {
                if let Some(RequestListReply { request_list }) = self.data(body) {
                    self.know(request_list.iter().map(|item| item.account));
                    self.event(Event::Requests { chat, request_list });
                }
            }
            Asked::AddClaim {
                chat,
                account,
                claim,
            } => {
                let mut package_list = Vec::new();
                if let Some(KeyPackageListReply { key_package_list }) = self.data(body) {
                    package_list = key_package_list;
                }
                self.add_claimed(chat, account, claim, package_list);
            }
            Asked::ChatDevices { chat, judged } => {
                self.chat(chat).fetching_devices = false;
                let Some(ChatDeviceListReply { device_list }) = self.data(body) else {
                    return;
                };
                self.chat_devices(chat, device_list, judged);
            }
            Asked::Wraps { chat } => {
                let Some(WrapListReply { wrap_list }) = self.data(body) else {
                    return self.restored_without(chat);
                };
                self.wraps(chat, wrap_list);
            }
            Asked::Stickers => {
                if let Some(StickerListReply { pack_list }) = self.data(body) {
                    self.event(Event::Stickers { pack_list });
                }
            }
            // An image's reply arrives as `Fetched`, so only a refusal's text reaches here.
            Asked::StickerImage { .. } => self.error("bad_reply", "The sticker could not be read"),
            Asked::Photo { photo, .. } | Asked::ChatPhotoGet { photo, .. } => {
                self.photo_asked.remove(&photo);
                self.error("bad_reply", "The photo could not be read");
            }
            Asked::Profile { account } => {
                self.profile_asked.remove(&account);
                if let Some(reply) = self.data::<ProfileReply>(body) {
                    self.profile_got(reply);
                }
            }
            Asked::PutProfile {
                account,
                body: profile,
            } => {
                if let Some(VersionReply { version }) = self.data(body) {
                    self.profile_saved(account, version, *profile);
                }
            }
            Asked::AddPhoto {
                account,
                key,
                size,
                blurhash,
            } => {
                let Some(PhotoReply { photo }) = self.data(body) else {
                    return;
                };
                let Some(mut profile) = self.profile_body(account) else {
                    return;
                };
                profile.photo = Some(ProfilePhoto {
                    id: photo,
                    key: Bytes(key.to_vec()),
                    size,
                    blurhash,
                });
                self.put_profile(account, profile);
            }
            // The server's `profile` frame brings the names, and a moved version the rest.
            Asked::Names => self.event(Event::ProfileSaved),
            Asked::Search => {
                if let Some(AccountListReply {
                    account_list,
                    chat_list,
                }) = self.data(body)
                {
                    self.event(Event::SearchResults {
                        account_list,
                        chat_list,
                    });
                }
            }
            Asked::Devices => {
                if let Some(reply) = self.data::<DevicesReply>(body) {
                    self.event(Event::DeviceList { reply });
                }
            }
            Asked::CreateAgent {
                account,
                username,
                words,
            } => {
                if let Some(CreatedAgentReply {
                    account: created,
                    token,
                }) = self.data(body)
                {
                    if created != account {
                        return self
                            .error("bad_reply", "The server returned a different agent account");
                    }
                    self.agent_made(account, username, Secret(token), words);
                }
            }
            Asked::Agents => {
                if let Some(AgentListReply {
                    agent_list,
                    capabilities,
                }) = self.data(body)
                {
                    self.known_agents = agent_list
                        .iter()
                        .map(|agent| (agent.id, agent.clone()))
                        .collect();
                    for agent in &agent_list {
                        self.names_changed(
                            agent.id,
                            agent.username.clone(),
                            agent.display_name.clone(),
                        );
                        if !self.accounts.contains_key(&agent.id) {
                            self.ask_account(agent.id);
                        }
                        if !self.profiles.contains_key(&agent.id) {
                            self.ask_profile(agent.id);
                        }
                    }
                    self.event(Event::Agents {
                        agent_list,
                        capabilities,
                    });
                }
            }
            Asked::AgentChanged => self.get("/api/v1/agents".to_string(), Asked::Agents),
            Asked::AgentDevice { agent, words, end } => {
                if let Some(AgentListReply { agent_list, .. }) = self.data(body) {
                    self.agent_device_known(agent, words, end, agent_list);
                }
            }
            Asked::AgentEnded { agent, end } => match end {
                AgentEnd::Renew => {
                    if let Some(AgentTokenReply { token }) = self.data(body) {
                        self.event(Event::AgentToken {
                            agent,
                            token: Secret(token),
                        });
                    }
                }
                AgentEnd::Revoke | AgentEnd::Disable => {
                    if self.data::<EmptyReply>(body).is_some() {
                        self.get("/api/v1/agents".to_string(), Asked::Agents);
                    }
                }
            },
            Asked::OutboxAgentTarget {
                target,
                end,
                statement,
            } => {
                let Some(reply) = self.data::<AgentListReply>(body) else {
                    return;
                };
                let Some(current) = reply
                    .agent_list
                    .into_iter()
                    .find(|item| item.id == target.id)
                else {
                    return self.error("no_such_account", "This agent is unavailable");
                };
                if current.token_at != target.token_at
                    || current.device != target.device
                    || current.disabled != target.disabled
                {
                    return self.error(
                        "agent_target_changed",
                        "The agent's token or device changed",
                    );
                }
                let agent = target.id;
                let body = AgentEndBody {
                    statement,
                    target: Some(AgentEndTarget {
                        token_at: target.token_at,
                        device: target.device,
                    }),
                };
                let (method, path) = match end {
                    AgentEnd::Revoke => ("DELETE", format!("/api/v1/agents/{agent}/token")),
                    AgentEnd::Disable => ("POST", format!("/api/v1/agents/{agent}/disable")),
                    AgentEnd::Renew => {
                        return self.error("not_durable", "Token renewal needs interaction");
                    }
                };
                self.request(method, path, Some(&body), Asked::AgentEnded { agent, end });
            }
            Asked::Terminate { device } => {
                self.event(Event::Terminated { device });
                if !self.limited {
                    return;
                }
                self.limited = false;
                if self.device.is_some() {
                    self.stopped = false;
                    if self.socket == Socket::Down {
                        self.connect();
                    }
                } else if let Some(restore) = self.register_restore.take() {
                    self.request::<EmptyReply>(
                        "POST",
                        "/api/v1/devices/id".to_string(),
                        None,
                        Asked::DeviceId { restore },
                    );
                }
            }
            Asked::LogOut => self.ended(),
            Asked::Features => {
                if let Some(FeaturesReply {
                    registration,
                    captcha,
                    name,
                }) = self.data(body)
                {
                    self.event(Event::Features {
                        registration,
                        captcha,
                        name,
                    });
                }
            }
        }
    }

    /// The account holds these words' keys: the device comes next.
    fn keys_set(&mut self) {
        let (Some(account), Some(keys)) = (self.account, self.keys.as_ref()) else {
            return;
        };
        let body = self.keys_body(keys, account);
        if let Some(info) = self.accounts.get_mut(&account) {
            info.master_public = Some(body.master_public);
            info.account_public = Some(body.account_public);
            info.account_stamp = Some(body.account_stamp);
        }
        self.request::<EmptyReply>(
            "POST",
            "/api/v1/devices/id".to_string(),
            None,
            Asked::DeviceId { restore: false },
        );
    }

    fn keep_device(&mut self, device: Device) {
        let id = device.record().device;
        let account = device.record().account;
        let record = device.record();
        self.devices.insert(
            id,
            KnownDevice {
                account,
                public: record.device_public,
                master: record.master_public,
            },
        );
        self.device = Some(device);
        self.own_device(account, id);
        self.dirty = true;
    }

    fn registered(&mut self, device: Device, restore: bool) {
        let id = device.record().device;
        let account = device.record().account;
        self.keep_device(device);
        if !restore {
            // New words: there is no history to unwrap, so their keys go at once.
            self.keys = None;
        }
        let username = self.username.clone().unwrap_or_default();
        self.event(Event::SignedIn {
            account,
            username,
            device: Some(id),
        });
        self.connect();
    }

    fn data<T: DeserializeOwned>(&mut self, body: &str) -> Option<T> {
        match serde_json::from_str::<Wrapped<T>>(body) {
            Ok(wrapped) => Some(wrapped.data),
            Err(_) => {
                self.error("bad_reply", "The server's reply could not be read");
                None
            }
        }
    }

    fn account_known(&mut self, info: AccountInfo) {
        let account = info.id;
        let agent = info.owner.is_some();
        // A reload keeps the device and loses the name, so the page hears `signed_in` when it comes back.
        let device_id = self.device.as_ref().map(|device| device.record().device);
        if self.account == Some(account) && self.username.is_none() {
            self.username = Some(info.username.clone());
            if let Some(id) = device_id {
                self.event(Event::SignedIn {
                    account,
                    username: info.username.clone(),
                    device: Some(id),
                });
            }
        }
        self.event(Event::Account {
            account: AccountBrief {
                id: info.id,
                username: info.username.clone(),
                display_name: info.display_name.clone(),
            },
        });
        self.accounts.insert(info.id, info);
        self.dirty = true;
        let mut pending = Vec::new();
        let mut index = 0;
        while index < self.revocations.len() {
            if self.revocations[index].account == account {
                pending.push(self.revocations.remove(index));
            } else {
                index += 1;
            }
        }
        for pending in pending {
            self.revoked(
                pending.account,
                pending.ended,
                &pending.statement,
                pending.inbox,
            );
        }
        let mut waiting = Vec::new();
        self.inviting.retain(|(chat, invited)| {
            if *invited == account {
                waiting.push(*chat);
            }
            *invited != account
        });
        for chat in waiting {
            self.invite(chat, account);
        }
        // A sealed profile waits for its account's master key.
        if self
            .profiles
            .get(&account)
            .is_some_and(|state| state.signed.is_some())
        {
            self.open_stored(account);
        } else if agent {
            self.show_profile(account);
        }
    }

    fn rest_refused(&mut self, request: Request, status: u16, code: &str, message: &str) {
        let attempt = request.attempt;
        match request.asked {
            Asked::OutboxProbe { local, attempt } => {
                if self.outbox(local).is_some_and(|entry| {
                    entry
                        .payload
                        .management
                        .front()
                        .is_some_and(|current| current.id() == attempt)
                }) {
                    if status == 404 && self.outbox(local).is_some_and(|entry| matches!(entry.payload.management.front(),
                        Some(ManagementAttempt::Rest { request, .. }) if serde_json::from_str::<Request>(&request.0).is_ok_and(|request| matches!(request.asked, Asked::ChatPhotoChunk { .. }))))
                    {
                        self.apply_outbox_recovery(local, Recovery::Restart);
                    } else {
                        self.apply_outbox_recovery(local, Recovery::Unknown);
                    }
                }
            }
            Asked::Login {
                credentials: Credentials::Agent { token },
                with_device: true,
            } if code == "bad_device_proof" && attempt > 0 => {
                // The previous request may have used the challenge before its reply was lost.
                self.log_in_agent(token);
            }
            Asked::Login {
                credentials,
                with_device: true,
            } if code == "device_ended" => {
                if self.storage.is_some() {
                    return self.ended();
                }
                self.device = None;
                self.wipe();
                let credentials = match credentials {
                    Credentials::Password {
                        username, password, ..
                    } => Credentials::Password {
                        username,
                        password,
                        captcha: None,
                    },
                    agent => agent,
                };
                self.post_login(credentials, None);
            }
            // Said as the login says it, so asking first shows the same as before.
            Asked::Challenge { .. } if code == "no_such_account" => {
                self.error("bad_login", "That username or password is wrong")
            }
            Asked::Register { .. }
            | Asked::Setup { .. }
            | Asked::Challenge { .. }
            | Asked::Login { .. } => self.error(code, message),
            // A wrong password is 401 here, and the session is still good.
            Asked::Names if code == "bad_password" => self.error(code, message),
            // The socket opened and this count went out before the server closed it. A session
            // with no device is the login screen, and that refusal is not something they did.
            Asked::KeyPackageCount if code == "no_device" => {
                if !self.session_lost {
                    self.session_gone();
                }
            }
            _ if status == 401 => self.session_gone(),
            _ if code == "device_ended" => self.ended(),
            // An earlier try did register it, and only its answer was lost.
            Asked::RegisterDevice { device, restore } if code == "has_device" && attempt > 0 => {
                self.registered(*device, restore)
            }
            // The id expired while nothing answered: ask for another.
            Asked::RegisterDevice { restore, .. } if code == "unknown_device_id" && attempt > 0 => {
                self.request::<EmptyReply>(
                    "POST",
                    "/api/v1/devices/id".to_string(),
                    None,
                    Asked::DeviceId { restore },
                );
            }
            Asked::RegisterDevice { restore, .. } if code == "device_limit" => {
                self.limited = true;
                self.register_restore = Some(restore);
                self.event(Event::DeviceLimit {
                    message: message.to_string(),
                });
            }
            _ if code == "device_limit" => {
                self.limited = true;
                self.stopped = true;
                self.event(Event::DeviceLimit {
                    message: message.to_string(),
                });
            }
            Asked::AccountKeys if code == "keys_set" => {
                let Some(account) = self.account else {
                    return;
                };
                self.get(format!("/api/v1/accounts/{account}"), Asked::KeysCheck);
            }
            Asked::Account { account } => {
                self.asked_accounts.remove(&account);
                self.inviting.retain(|(_, invited)| *invited != account);
                let mut pending = Vec::new();
                self.revocations.retain_mut(|revocation| {
                    if revocation.account == account && revocation.inbox.is_some() {
                        pending.push(revocation.inbox.take());
                        return false;
                    }
                    true
                });
                for record in pending {
                    self.bad_revocation(record);
                }
                self.error(code, message);
            }
            Asked::CreateChat { account }
                if code == "direct_missing" && Some(account) != self.account =>
            {
                self.ask_direct_packages(account, false, Vec::new());
            }
            Asked::CreateChat { account } => self.direct_failed(account, None, code, message),
            Asked::DirectPackages {
                peer,
                own: true,
                packages,
            } if code == "no_key_packages" => {
                self.publish_direct(peer, packages);
            }
            Asked::DirectPackages { peer, .. } => self.direct_failed(peer, None, code, message),
            Asked::PublishDirect { peer, candidate } => {
                self.direct_failed(peer, Some(candidate), code, message)
            }
            Asked::UploadStatus { upload } | Asked::PutChunk { upload, .. }
                if code == "no_such_file"
                    && self
                        .uploads
                        .get(&upload)
                        .is_some_and(|going| going.retained && !going.ready) =>
            {
                let Some(going) = self.uploads.get_mut(&upload) else {
                    return;
                };
                let Some(current) = going.files.get_mut(going.current) else {
                    return;
                };
                let Ok(key) = file::new_key() else {
                    return self.upload_stopped(upload, "seal_failed");
                };
                let Ok(allocation) = Ulid::new() else {
                    return self.upload_stopped(upload, "internal");
                };
                current.allocation = allocation;
                current.info.id = Ulid::from_bytes([0; 16]);
                current.info.key.0.zeroize();
                current.info.key = Bytes(key.to_vec());
                current.next = 0;
                self.continue_upload(upload);
            }
            Asked::CreateFile { upload }
            | Asked::PutChunk { upload, .. }
            | Asked::UploadStatus { upload } => self.upload_stopped(upload, code),
            Asked::ChatPhotoFile { .. } | Asked::ChatPhotoChunk { .. } => self.error(code, message),
            Asked::GetChunk { handle, .. } => self.download_failed(handle, code),
            Asked::StartInfo { chat } if code == "no_group_info" => {
                let Some(me) = self.account else {
                    return;
                };
                let mut account_list = Vec::new();
                for account in &self.chat(chat).member_list {
                    if *account != me {
                        account_list.push(*account);
                    }
                }
                account_list.push(me);
                self.claim_next(chat, &mut account_list, Vec::new());
            }
            Asked::JoinInfo { chat } if code == "no_group_info" => {
                self.chat(chat).joining = false;
                self.restore_done(chat);
                let me = self.account;
                let state = self.chat(chat);
                let mut account_list: Vec<_> = state
                    .member_list
                    .iter()
                    .copied()
                    .filter(|account| Some(*account) != me)
                    .collect();
                if state.chat_type == Some(ChatType::SelfChat)
                    || (state.chat_type == Some(ChatType::Direct) && account_list.len() == 1)
                {
                    self.chat(chat).joining = true;
                    if let Some(me) = me {
                        account_list.push(me);
                    }
                    self.claim_next(chat, &mut account_list, Vec::new());
                } else {
                    self.fail_chat(chat, "not_joined");
                    self.release(chat);
                }
            }
            // This account's other devices may have none left, and they join by themselves later.
            // Anyone else having none means the chat cannot start yet.
            Asked::Claim {
                chat,
                account,
                mut account_list,
                package_list,
            } if code == "no_key_packages" && Some(account) == self.account => {
                self.claim_next(chat, &mut account_list, package_list);
            }
            // That account cannot be added yet, or only by invitation, and the rest still can.
            Asked::AddClaim {
                chat,
                account,
                claim,
            } => {
                if code == "invite_needed" {
                    self.invite(chat, account);
                    self.claim_add(chat, claim);
                } else {
                    if code != "no_key_packages" {
                        self.error(code, message);
                    }
                    self.add_claimed(chat, account, claim, Vec::new());
                }
            }
            Asked::Requests { .. } => self.error(code, message),
            Asked::StartInfo { chat } | Asked::JoinInfo { chat } | Asked::Claim { chat, .. } => {
                self.chat(chat).joining = false;
                self.finish_commit_repair(chat);
                self.restore_done(chat);
                self.fail_chat(chat, code);
                self.release(chat);
                self.error(code, message);
            }
            // No list is coming, so what waited for one is shown as from an unknown device.
            Asked::ChatDevices { chat, .. } => {
                let state = self.chat(chat);
                state.fetching_devices = false;
                let waiting = std::mem::take(&mut state.unknown);
                let calls = std::mem::take(&mut state.unknown_calls);
                self.open_list(chat, waiting, false, true);
                for event in calls {
                    self.call_event_with(event, false);
                }
                self.finish_call_archive(chat);
                self.error(code, message);
            }
            Asked::Wraps { chat } => {
                self.restored_without(chat);
                self.error(code, message);
            }
            // Someone who no longer shares a chat: what was known stays.
            Asked::Profile { account } => {
                self.profile_asked.remove(&account);
                if code != "not_shared" {
                    self.error(code, message);
                }
            }
            Asked::Photo { photo, .. } | Asked::ChatPhotoGet { photo, .. } => {
                self.photo_asked.remove(&photo);
                self.error(code, message);
            }
            _ => self.error(code, message),
        }
    }

    /// Claims one package per device of each account in turn, then starts the group.
    fn claim_next(
        &mut self,
        chat: Ulid,
        account_list: &mut Vec<Ulid>,
        package_list: Vec<KeyPackageItem>,
    ) {
        let Some(account) = account_list.first().copied() else {
            self.chat(chat)
                .plan_list
                .push(Plan::Create { package_list });
            return;
        };
        account_list.remove(0);
        self.request::<EmptyReply>(
            "POST",
            format!("/api/v1/accounts/{account}/key_packages/claim"),
            None,
            Asked::Claim {
                chat,
                account,
                account_list: std::mem::take(account_list),
                package_list,
            },
        );
    }

    /// Checks each device's stamp, acts on ended ones, then opens what waited for a device: what
    /// this list was asked for is decided, and what came after waits for the next one.
    fn chat_devices(&mut self, chat: Ulid, device_list: Vec<ChatDevice>, judged: usize) {
        let mut ended_list = Vec::new();
        let mut member_list = Vec::new();
        for item in device_list {
            let (Some(public), Some(master), Some(stamp)) = (
                fixed::<32>(&item.public_key.0),
                fixed::<32>(&item.master_public.0),
                fixed::<64>(&item.stamp.0),
            ) else {
                continue;
            };
            let record = DeviceRecord {
                account: item.account,
                device: item.device,
                device_public: public,
                master_public: master,
                stamp,
            };
            let Some(device) = self.device.as_mut() else {
                return;
            };
            if let Err(error) = device.check_device(&record) {
                self.error("bad_device", &error.to_string());
                continue;
            }
            self.dirty = true;
            if !member_list.contains(&item.account) {
                member_list.push(item.account);
            }
            self.devices.insert(
                item.device,
                KnownDevice {
                    account: item.account,
                    public,
                    master,
                },
            );
            self.own_device(item.account, item.device);
            if let Some(statement) = item.statement {
                ended_list.push((item.account, item.device, statement));
            }
        }
        let state = self.chat(chat);
        if state.chat_type.is_some_and(grouped) {
            state.members_known = true;
            if let Some(me) = self.account
                && !member_list.contains(&me)
            {
                member_list.push(me);
            }
            // Devices of accounts the server no longer lists, which left or were taken out: the
            // first member online commits their removal, trusting the server.
            let mut stray = Vec::new();
            if let Some(device) = self.device.as_ref()
                && let Ok(in_group) = device.member_list(chat)
            {
                for member in in_group {
                    if !member_list.contains(&member.account) {
                        stray.push(member.device);
                    }
                }
            }
            let state = self.chat(chat);
            state.member_list = member_list;
            let planned = state.plan_list.iter().any(
                |plan| matches!(plan, Plan::Remove { device_list, .. } if *device_list == stray),
            );
            if !stray.is_empty() && !planned {
                state.plan_list.push(Plan::Remove {
                    device_list: stray,
                    removed: Vec::new(),
                });
            }
        } else if !member_list.is_empty() {
            state.member_list = member_list;
        }
        for (account, ended, statement) in ended_list {
            let in_group = match self.device.as_ref() {
                Some(device) => match device.member_list(chat) {
                    Ok(list) => list.iter().any(|member| member.device == ended),
                    Err(_) => false,
                },
                None => false,
            };
            if in_group {
                self.revoked(account, ended, &statement.0, None);
            }
        }
        let state = self.chat(chat);
        let judged = judged.min(state.unknown.len());
        let later = state.unknown.split_off(judged);
        let decided = std::mem::take(&mut state.unknown);
        let calls = std::mem::take(&mut state.unknown_calls);
        self.open_list(chat, decided, false, true);
        self.open_list(chat, later, true, true);
        for event in calls {
            self.call_event_with(event, false);
        }
        self.finish_call_archive(chat);
    }

    /// Unwraps this account's keys while restoring, and repairs any wrap that is wrong.
    fn wraps(&mut self, chat: Ulid, wrap_list: Vec<WrapEntry>) {
        let account_list = self.account_list(chat);
        let Some(me) = self.account else {
            return;
        };
        let Some(device) = self.device.as_mut() else {
            return;
        };
        if let Some(keys) = self.keys.as_ref() {
            for entry in &wrap_list {
                if entry.account == me
                    && device
                        .unwrap_history(keys, chat, entry.epoch, &entry.wrapped.0)
                        .is_ok()
                {
                    self.dirty = true;
                }
            }
            self.restore_done(chat);
            self.release(chat);
            // Profile keys shared at an epoch before this device joined open only now, and so does
            // the chat's own profile key.
            self.profile_pass(chat);
            if let Some(item) = self.chat(chat).profile_waiting.take() {
                self.chat_profile_in(chat, item);
            }
        }
        let Some(device) = self.device.as_mut() else {
            return;
        };
        let Ok(epoch) = device.epoch(chat) else {
            return;
        };
        let mut stored = Vec::new();
        for entry in &wrap_list {
            if entry.epoch == epoch
                && let Some(wrapped) = fixed(&entry.wrapped.0)
            {
                stored.push(crate::mls::AccountWrap {
                    account: entry.account,
                    wrapped,
                });
            }
        }
        let repair_list = match device.check_wraps(chat, &stored, &account_list) {
            Ok(repair_list) => repair_list,
            Err(error) => return self.error("bad_wraps", &error.to_string()),
        };
        if repair_list.is_empty() {
            return;
        }
        let mut wrap_list = Vec::new();
        for wrap in repair_list {
            wrap_list.push(WrapItem {
                account: wrap.account,
                wrapped: Bytes(wrap.wrapped.to_vec()),
            });
        }
        let state = self.chat(chat);
        match &mut state.wraps_out {
            Some((out, list)) if *out == epoch => list.extend(wrap_list),
            _ => state.wraps_out = Some((epoch, wrap_list)),
        }
        self.send_outs(chat);
    }
}

/// The account a chat event acts on. A topic's events name the topic there instead, which is no
/// account to ask the server about.
fn account_target(event: &ChatEvent) -> Option<Ulid> {
    match event.action {
        ChatAction::TopicAdded | ChatAction::TopicRemoved => None,
        _ => event.target,
    }
}
