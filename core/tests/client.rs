//! The client fed by hand: replies, frames, closes and the timer, including what a real server never
//! sends. The server's tests drive the same client against a real `keryx serve`.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use keryx_core::client::{
    ArchiveProblem, ArchiveRows, Attachment, AttachmentSource, Auth, Client, Command, Draft, Event,
    EventStoreRequest, EventStoreResult, EventTransaction, FailureScope, FileSpec,
    FileStoreRequest, FileStoreResult, Folder, Input, LoginReason, OutboxStatus, Output, Platform,
    Pointer, PreviewContent, Problem, RulesSeen, Secret, Setting, ShownCallEvent, StorageError,
    StorageScope, Thumbnail, TransferStatus,
};
use keryx_core::file::{self, FileInfo};
use keryx_core::mls::{AccountKey, Device, sign_revocation, stamp_account_key};
use keryx_core::protocol::{
    AccountKeysBody, Bytes, CallBody, CallEvent, CallEventKind, CaptchaAnswer, ChatEvent, ChatItem,
    ChatOptions, ChatProfileItem, ChatProfilePlain, ChatType, ClientFrame, ContentKind,
    CreateChatBody, CreateGroupBody, CreateTopicBody, DraftItem, Kind, KvItem, MarkItem,
    MessageFrame, SendFrame, ServerFrame, SyncPosition, TopicItem, TopicOptionsBody,
    TopicProfileItem, TopicProfilePlain, TopicsBody, WrapEntry,
};
use keryx_core::queue::{InboxPriority, InboxRecord, OutboxRecord};
use keryx_core::seed::derive;
use keryx_core::ulid::Ulid;
use serde_json::{Value, json};

const WORDS: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const NOW: i64 = 1_800_000_000_000;

fn platform() -> Platform {
    Platform {
        platform: 1,
        os: "android".to_string(),
        os_version: "15".to_string(),
        web_platform: Some("chrome".to_string()),
        web_platform_version: Some("140".to_string()),
    }
}

fn id() -> Ulid {
    Ulid::new().unwrap()
}

fn command(client: &mut Client, command: Command) -> Vec<Output> {
    client.step(Input::Command { command }, NOW)
}

fn events(outputs: &[Output]) -> Vec<Event> {
    let mut list = Vec::new();
    for output in outputs {
        if let Output::Event { event } = output {
            list.push((**event).clone());
        }
    }
    list
}

/// The one request among these: its id, method, path and body.
fn request(outputs: &[Output]) -> (u64, String, String, Value) {
    let mut found = None;
    for output in outputs {
        if let Output::Request {
            id,
            method,
            path,
            body,
            ..
        } = output
        {
            assert!(found.is_none(), "More than one request: {outputs:?}");
            let body = match body {
                Some(body) => serde_json::from_str(&body.0).unwrap(),
                None => Value::Null,
            };
            found = Some((*id, method.clone(), path.clone(), body));
        }
    }
    found.expect("a request")
}

fn requests(outputs: &[Output]) -> Vec<(u64, String)> {
    let mut list = Vec::new();
    for output in outputs {
        if let Output::Request { id, path, .. } = output {
            list.push((*id, path.clone()));
        }
    }
    list
}

fn ok(client: &mut Client, id: u64, data: Value) -> Vec<Output> {
    client.step(
        Input::Reply {
            id,
            status: 200,
            body: json!({"ok": true, "data": data}).to_string(),
        },
        NOW,
    )
}

fn frames(outputs: &[Output]) -> Vec<ClientFrame> {
    let mut list = Vec::new();
    for output in outputs {
        if let Output::Send { text } = output {
            list.push(serde_json::from_str(&text.0).unwrap());
        }
    }
    list
}

/// The challenge every login asks first, answered for this account, then the platform's answer
/// that it keeps no slots for it: what comes back is the login itself.
fn challenged(client: &mut Client, out: &[Output], account: Ulid) -> Vec<Output> {
    let (asked, method, path, body) = request(out);
    assert_eq!(
        (method.as_str(), path.as_str()),
        ("POST", "/api/v1/challenge")
    );
    assert_eq!(body["purpose"], "device_login");
    let out = ok(
        client,
        asked,
        json!({"challenge": Bytes(vec![7; 32]), "account": account}),
    );
    assert!(
        out.iter()
            .any(|output| matches!(output, Output::Open { account: opened } if *opened == account)),
        "{out:?}"
    );
    client.step(
        Input::Opened {
            first: None,
            second: None,
        },
        NOW,
    )
}

fn frame(client: &mut Client, frame: &ServerFrame, now: i64) -> Vec<Output> {
    client.step(
        Input::Frame {
            text: serde_json::to_string(frame).unwrap(),
        },
        now,
    )
}

fn storage_reply(id: u64, result: EventStoreResult) -> Input {
    Input::EventStoreResult {
        id,
        result: Box::new(result),
    }
}

/// Logged in, with new words set and a device registered, and connected.
fn ready() -> (Client, Ulid, Ulid) {
    let mut client = Client::new(Auth::Token, platform());
    let account = id();
    let device = id();
    let out = command(
        &mut client,
        Command::LogIn {
            username: "sara_x".to_string(),
            password: Secret("a long enough password".to_string()),
            captcha: None,
        },
    );
    let out = challenged(&mut client, &out, account);
    let (asked, method, path, body) = request(&out);
    assert_eq!(
        (method.as_str(), path.as_str()),
        ("POST", "/api/v1/login/token")
    );
    assert_eq!(body["username"], "sara_x");
    assert!(body.get("device").is_none());
    let out = ok(
        &mut client,
        asked,
        json!({"account": account, "device": null, "token": "t"}),
    );
    assert!(matches!(
        events(&out)[0],
        Event::SignedIn { device: None, .. }
    ));
    assert_eq!(
        events(&out)[1],
        Event::Token {
            token: Some(Secret("t".to_string()))
        }
    );
    let (asked, _, path, _) = request(&out);
    assert_eq!(path, format!("/api/v1/accounts/{account}"));
    let out = ok(
        &mut client,
        asked,
        json!({"id": account, "username": "sara_x"}),
    );
    assert!(events(&out).contains(&Event::NeedWords { restore: false }));

    let out = command(
        &mut client,
        Command::SetWords {
            words: Secret(WORDS.to_string()),
        },
    );
    let (asked, method, path, body) = request(&out);
    assert_eq!(
        (method.as_str(), path.as_str()),
        ("PUT", "/api/v1/account/keys")
    );
    assert!(body["account_stamp"].is_string());
    let out = ok(&mut client, asked, json!({"self_chat": id()}));
    let (asked, _, path, _) = request(&out);
    assert_eq!(path, "/api/v1/devices/id");
    let out = ok(&mut client, asked, json!({"device": device}));
    let (asked, _, path, body) = request(&out);
    assert_eq!(path, "/api/v1/devices");
    assert_eq!(body["platform"], 1);
    assert_eq!(body["web_platform"], "chrome");
    let out = ok(&mut client, asked, json!({"device": device}));
    let mut connected = false;
    let mut saved = false;
    for output in &out {
        match output {
            Output::Connect { bearer } => {
                assert_eq!(bearer.as_ref().unwrap().0, "t");
                connected = true;
            }
            Output::Save { .. } => saved = true,
            _ => {}
        }
    }
    assert!(connected && saved, "{out:?}");
    assert_eq!(client.device().unwrap().record().device, device);
    (client, account, device)
}

#[test]
fn signing_up_registers_then_logs_in_and_new_words_set_up_a_device() {
    let mut client = Client::new(Auth::Cookie, platform());
    let out = command(
        &mut client,
        Command::SignUp {
            username: "sara_x".to_string(),
            password: Secret("a long enough password".to_string()),
            display_name: Some("Sara".to_string()),
            captcha: None,
        },
    );
    let (asked, _, path, body) = request(&out);
    assert_eq!(path, "/api/v1/register");
    assert_eq!(body["display_name"], "Sara");
    let account = id();
    let out = ok(&mut client, asked, json!({"account": account}));
    let out = challenged(&mut client, &out, account);
    let (_, _, path, _) = request(&out);
    assert_eq!(
        path, "/api/v1/login",
        "a browser's login sets only the cookie"
    );
    for output in &out {
        if let Output::Request { bearer, .. } = output {
            assert!(bearer.is_none());
        }
    }

    let mut setup = Client::new(Auth::Cookie, platform());
    let out = command(
        &mut setup,
        Command::Setup {
            token: Secret("from-the-link".to_string()),
            password: Secret("a long enough password".to_string()),
            captcha: None,
        },
    );
    let (asked, _, path, body) = request(&out);
    assert_eq!(path, "/api/v1/setup");
    assert_eq!(body["token"], "from-the-link");
    let account = id();
    let out = ok(
        &mut setup,
        asked,
        json!({"account": account, "username": "sara_x"}),
    );
    let out = challenged(&mut setup, &out, account);
    assert_eq!(request(&out).2, "/api/v1/login");

    ready();
}

#[test]
fn secrets_never_show_in_debug_output() {
    let shown = format!("{:?}", Secret("hunter2 hunter2".to_string()));
    assert!(!shown.contains("hunter2"));
    let shown = format!(
        "{:?}",
        Command::LogIn {
            username: "sara_x".to_string(),
            password: Secret("hunter2 hunter2".to_string()),
            captcha: None,
        }
    );
    assert!(!shown.contains("hunter2"));
}

#[test]
fn words_are_generated_for_twelve_or_twenty_four_and_refused_otherwise() {
    let mut client = Client::new(Auth::Token, platform());
    for count in [12, 24] {
        let out = command(&mut client, Command::GenerateWords { count });
        let Event::Words { words } = &events(&out)[0] else {
            panic!("{out:?}");
        };
        assert_eq!(words.0.split(' ').count(), count);
    }
    let out = command(&mut client, Command::GenerateWords { count: 13 });
    assert!(matches!(&events(&out)[0], Event::Error { code, .. } if code == "bad_words"));
    let out = command(
        &mut client,
        Command::SetWords {
            words: Secret(WORDS.to_string()),
        },
    );
    assert!(matches!(&events(&out)[0], Event::Error { code, .. } if code == "not_logged_in"));
}

#[test]
fn restoring_needs_this_accounts_own_words() {
    let mut client = Client::new(Auth::Token, platform());
    let account = id();
    let out = command(
        &mut client,
        Command::LogIn {
            username: "sara_x".to_string(),
            password: Secret("a long enough password".to_string()),
            captcha: None,
        },
    );
    let out = challenged(&mut client, &out, account);
    let out = ok(
        &mut client,
        request(&out).0,
        json!({"account": account, "device": null, "token": "t"}),
    );
    let keys = keryx_core::seed::derive(WORDS).unwrap();
    let master = keryx_core::protocol::Bytes(keys.master_public().to_vec());
    let out = ok(
        &mut client,
        request(&out).0,
        json!({"id": account, "username": "sara_x", "master_public": master}),
    );
    assert!(events(&out).contains(&Event::NeedWords { restore: true }));
    let other = "legal winner thank year wave sausage worth useful legal winner thank yellow";
    let out = command(
        &mut client,
        Command::Restore {
            words: Secret(other.to_string()),
        },
    );
    assert!(matches!(&events(&out)[0], Event::Error { code, .. } if code == "wrong_words"));
    let out = command(
        &mut client,
        Command::Restore {
            words: Secret("not words".to_string()),
        },
    );
    assert!(matches!(&events(&out)[0], Event::Error { code, .. } if code == "bad_words"));
    let out = command(
        &mut client,
        Command::Restore {
            words: Secret(WORDS.to_string()),
        },
    );
    assert_eq!(request(&out).2, "/api/v1/devices/id");
}

#[test]
fn connecting_syncs_and_tops_key_packages_up_to_ten() {
    let (mut client, _, _) = ready();
    let out = client.step(Input::Connected, NOW);
    assert!(events(&out).contains(&Event::Online));
    // This device's presence goes first, then the settings are asked for, then the sync.
    assert!(matches!(
        frames(&out)[0],
        ClientFrame::Presence { in_app: false, .. }
    ));
    assert!(matches!(
        frames(&out)[1],
        ClientFrame::Kv { version: None, .. }
    ));
    assert!(matches!(frames(&out)[2], ClientFrame::Sync { .. }));
    let (asked, _, path, body) = request(&out);
    assert_eq!(path, "/api/v1/key_packages");
    assert_eq!(body["body_list"], json!([]));
    let out = ok(&mut client, asked, json!({"count": 7}));
    let (asked, _, _, body) = request(&out);
    assert_eq!(body["body_list"].as_array().unwrap().len(), 3);
    assert!(ok(&mut client, asked, json!({"count": 10})).is_empty());

    let out = client.step(Input::Connected, NOW);
    let mut asked = 0;
    for (id, path) in requests(&out) {
        if path == "/api/v1/key_packages" {
            asked = id;
        }
    }
    let out = ok(&mut client, asked, json!({"count": 10}));
    assert!(requests(&out).is_empty(), "nothing to top up");
}

#[test]
fn a_quiet_connection_is_pinged_then_given_up_and_retried_after_a_growing_wait() {
    let (mut client, _, _) = ready();
    client.step(Input::Connected, NOW);
    let features = ServerFrame::Features {
        ping_after: 5,
        ping_every: 15,
        ping_timeout: 5,
    };
    let out = frame(&mut client, &features, NOW);
    assert!(
        out.iter()
            .any(|output| matches!(output, Output::WakeAt { at } if *at == NOW + 15_000))
    );

    // Too early does nothing, then a ping goes, then silence gives the connection up.
    assert!(frames(&client.step(Input::Timer, NOW + 1_000)).is_empty());
    let out = client.step(Input::Timer, NOW + 15_000);
    assert!(matches!(frames(&out)[0], ClientFrame::Ping { .. }));
    assert!(
        out.iter()
            .any(|output| matches!(output, Output::WakeAt { at } if *at == NOW + 20_000))
    );
    assert!(
        client
            .step(Input::Timer, NOW + 16_000)
            .iter()
            .all(|output| !matches!(output, Output::Disconnect))
    );
    let out = client.step(Input::Timer, NOW + 20_000);
    assert!(matches!(out[0], Output::Disconnect));
    assert!(events(&out).contains(&Event::Offline));
    let Some(Output::WakeAt { at }) = out.last() else {
        panic!("{out:?}");
    };
    let first_wait = at - (NOW + 20_000);
    assert!((1_000..1_300).contains(&first_wait), "{first_wait}");

    // The retry connects, and failing again waits longer.
    let out = client.step(Input::Timer, *at);
    assert!(matches!(out[0], Output::Connect { .. }));
    let out = client.step(
        Input::Closed {
            code: 1006,
            reason: String::new(),
        },
        *at,
    );
    let Some(Output::WakeAt { at: later }) = out.last() else {
        panic!("{out:?}");
    };
    assert!(later - at >= 2_000);

    // "The network is back" retries at once, and a working connection resets the wait.
    let out = command(&mut client, Command::NetworkBack);
    assert!(matches!(out[0], Output::Connect { .. }));
    client.step(Input::Connected, NOW);

    // A socket that outlived the network's loss is reported online again, with no new connect.
    let out = command(&mut client, Command::NetworkBack);
    assert!(events(&out).contains(&Event::Online));
    assert!(
        !out.iter()
            .any(|output| matches!(output, Output::Connect { .. }))
    );
    let out = client.step(
        Input::Closed {
            code: 1006,
            reason: String::new(),
        },
        NOW,
    );
    let Some(Output::WakeAt { at }) = out.last() else {
        panic!("{out:?}");
    };
    assert!(at - NOW < 1_300);
}

#[test]
fn a_refused_socket_stops_retrying_and_an_ended_device_wipes_itself() {
    let (mut client, _, _) = ready();
    client.step(Input::Connected, NOW);
    let out = client.step(
        Input::Closed {
            code: 4403,
            reason: "not_logged_in".to_string(),
        },
        NOW,
    );
    assert!(events(&out).contains(&Event::NeedLogin {
        reason: LoginReason::RejectedSession
    }));
    assert!(
        !out.iter()
            .any(|output| matches!(output, Output::WakeAt { .. }))
    );

    let (mut client, _, _) = ready();
    let out = client.step(
        Input::Closed {
            code: 4403,
            reason: "device_limit".to_string(),
        },
        NOW,
    );
    assert!(matches!(events(&out)[0], Event::DeviceLimit { .. }));

    let (mut client, _, _) = ready();
    client.step(Input::Connected, NOW);
    let out = client.step(
        Input::Closed {
            code: 4403,
            reason: "device_ended".to_string(),
        },
        NOW,
    );
    assert!(out.iter().any(|output| matches!(output, Output::Wipe)));
    assert!(events(&out).contains(&Event::LoggedOut));
    assert!(client.device().is_none());
}

#[test]
fn an_http_refusal_to_resume_requires_sign_in_but_a_transport_failure_retries() {
    let (client, _, _) = ready();
    let saved = client
        .into_device()
        .unwrap()
        .export()
        .unwrap()
        .bytes
        .to_vec();

    for status in [None, Some(503), Some(401)] {
        let mut app = Client::new(Auth::Token, platform());
        let starting = app.step(
            Input::Loaded {
                first: Some(saved.clone()),
                second: None,
                resume: true,
                token: Some(Secret("a saved session".to_string())),
            },
            NOW,
        );
        assert!(
            starting
                .iter()
                .any(|output| matches!(output, Output::Connect { .. }))
        );

        let failure = app.step(Input::ConnectFailed { status }, NOW);
        assert!(app.device().is_some(), "keep the local device and archive");
        assert!(!failure.iter().any(|output| matches!(output, Output::Wipe)));
        if status == Some(401) {
            assert!(events(&failure).contains(&Event::NeedLogin {
                reason: LoginReason::RejectedSession
            }));
            assert!(events(&failure).contains(&Event::Token { token: None }));
            assert!(
                !command(&mut app, Command::NetworkBack)
                    .iter()
                    .any(|output| matches!(output, Output::Connect { .. }))
            );
        } else {
            assert!(!events(&failure).iter().any(|event| matches!(
                event,
                Event::NeedLogin { .. } | Event::Token { token: None }
            )));
            assert!(
                failure
                    .iter()
                    .any(|output| matches!(output, Output::WakeAt { .. }))
            );
            assert!(
                command(&mut app, Command::NetworkBack)
                    .iter()
                    .any(|output| matches!(output, Output::Connect { .. }))
            );
        }
    }
}

#[test]
fn a_tagged_login_keeps_its_owner_through_open_and_a_presence_error_cannot_answer_it() {
    let account = id();
    let mut client = Client::new(Auth::Token, platform());
    let tag = 42;
    let login = client.step(
        Input::Tagged {
            tag,
            command: Command::LogIn {
                username: "mina".to_string(),
                password: Secret("test password".to_string()),
                captcha: None,
            },
        },
        NOW,
    );
    let (asked, _, path, _) = request(&login);
    assert_eq!(path, "/api/v1/challenge");

    let out = command(&mut client, Command::PresenceOf { account });
    assert!(matches!(events(&out).as_slice(), [Event::Error {
        code, scope: Some(FailureScope::Presence), tag: None, ..
    }] if code == "offline"));

    let opened = ok(
        &mut client,
        asked,
        json!({"challenge": Bytes(vec![1; 32]), "account": account}),
    );
    assert!(
        opened
            .iter()
            .any(|output| matches!(output, Output::Open { account: got } if *got == account))
    );
    assert!(
        !events(&opened)
            .iter()
            .any(|event| matches!(event, Event::Answered { .. }))
    );

    let login = client.step(
        Input::Opened {
            first: None,
            second: None,
        },
        NOW,
    );
    let (asked, _, path, _) = request(&login);
    assert_eq!(path, "/api/v1/login/token");
    let result = client.step(
        Input::Reply {
            id: asked,
            status: 401,
            body: json!({"ok": false, "code": "bad_login", "message": "Test refusal"}).to_string(),
        },
        NOW,
    );
    assert!(
        events(&result)
            .iter()
            .any(|event| matches!(event, Event::Error {
        code: got, scope: Some(FailureScope::Account), tag: Some(42), ..
    } if got == "bad_login"))
    );
    assert!(
        events(&result)
            .iter()
            .any(|event| matches!(event, Event::Answered {
        tag: 42, code: Some(got), ..
    } if got == "bad_login"))
    );
    assert!(
        !events(&result)
            .iter()
            .any(|event| matches!(event, Event::NeedLogin { .. }))
    );
}

#[test]
fn the_socket_can_refuse_a_presence_lookup_with_its_own_scope() {
    let (mut client, account, _) = ready();
    client.step(Input::Connected, NOW);
    let requested = command(&mut client, Command::PresenceOf { account });
    let ClientFrame::PresenceOf { reference, .. } = frames(&requested)[0] else {
        panic!("presence lookup");
    };
    let out = client.step(
        Input::Frame {
            text: serde_json::to_string(&refused(reference, "no_permission")).unwrap(),
        },
        NOW,
    );
    assert!(matches!(events(&out).as_slice(), [Event::Error {
        code, scope: Some(FailureScope::Presence), tag: None, ..
    }] if code == "no_permission"));
}

#[test]
fn a_key_package_count_refused_for_no_device_returns_to_login_without_an_error() {
    let (mut client, _, _) = ready();
    let out = client.step(Input::Connected, NOW);
    let (asked, _, path, _) = request(&out);
    assert_eq!(path, "/api/v1/key_packages");
    let out = client.step(
        Input::Reply {
            id: asked,
            status: 403,
            body:
                json!({"ok": false, "code": "no_device", "message": "This session has no device"})
                    .to_string(),
        },
        NOW,
    );
    assert!(events(&out).contains(&Event::NeedLogin {
        reason: LoginReason::RejectedSession
    }));
    assert!(
        events(&out)
            .iter()
            .all(|event| !matches!(event, Event::Error { .. }))
    );
}

#[test]
fn what_cannot_be_read_or_done_is_an_error_event() {
    let (mut client, _, _) = ready();
    client.step(Input::Connected, NOW);
    let out = client.step(
        Input::Frame {
            text: "not a frame".to_string(),
        },
        NOW,
    );
    assert!(matches!(&events(&out)[0], Event::Error { code, .. } if code == "bad_frame"));

    let out = command(&mut client, Command::Devices);
    let (asked, _, path, _) = request(&out);
    assert_eq!(path, "/api/v1/devices");
    let out = client.step(
        Input::Reply {
            id: asked,
            status: 403,
            body: json!({"ok": false, "code": "no_device", "message": "No"}).to_string(),
        },
        NOW,
    );
    assert!(matches!(&events(&out)[0], Event::Error { code, .. } if code == "no_device"));

    let out = command(&mut client, Command::Devices);
    let out = client.step(
        Input::Reply {
            id: request(&out).0,
            status: 502,
            body: "bad gateway".to_string(),
        },
        NOW,
    );
    assert!(matches!(&events(&out)[0], Event::Error { code, .. } if code == "http_502"));

    let out = command(&mut client, Command::Devices);
    let out = client.step(
        Input::Reply {
            id: request(&out).0,
            status: 200,
            body: "{}".to_string(),
        },
        NOW,
    );
    assert!(matches!(&events(&out)[0], Event::Error { code, .. } if code == "bad_reply"));

    // A reply nobody asked for is ignored.
    assert!(
        client
            .step(
                Input::Reply {
                    id: 999,
                    status: 200,
                    body: String::new()
                },
                NOW
            )
            .is_empty()
    );

    // Sending into a chat this device is not in fails, and so does what waits on it.
    let chat = id();
    let out = command(
        &mut client,
        Command::SendText {
            mentions: Vec::new(),
            thread: None,
            topic: None,
            chat,
            text: Secret("hello".to_string()),
            reply: None,
        },
    );
    let mut local = None;
    let mut failed = Vec::new();
    for event in events(&out) {
        match event {
            Event::Pending { local: pending, .. } => local = Some(pending),
            Event::Failed { code, local, .. } => failed.push((local, code)),
            _ => {}
        }
    }
    assert_eq!(failed, vec![(local.unwrap(), "not_joined".to_string())]);
}

#[test]
fn the_directory_search_is_escaped_and_answered() {
    let (mut client, _, _) = ready();
    let out = command(
        &mut client,
        Command::Search {
            text: "سا ra&x".to_string(),
        },
    );
    let (asked, _, path, _) = request(&out);
    assert_eq!(path, "/api/v1/accounts?search=%D8%B3%D8%A7%20ra%26x");
    let found = id();
    let out = ok(
        &mut client,
        asked,
        json!({"account_list": [{"id": found, "username": "sara_x"}]}),
    );
    let Event::SearchResults { account_list, .. } = &events(&out)[0] else {
        panic!("{out:?}");
    };
    assert_eq!(account_list[0].id, found);
}

#[test]
fn the_login_screen_reads_what_the_server_allows() {
    let mut client = Client::new(Auth::Cookie, platform());
    let out = client.step(
        Input::Loaded {
            first: None,
            second: None,
            resume: true,
            token: None,
        },
        NOW,
    );
    assert_eq!(
        events(&out),
        vec![Event::NeedLogin {
            reason: LoginReason::Initial
        }]
    );
    let (asked, method, path, body) = request(&out);
    assert_eq!(method, "GET");
    assert_eq!(path, "/api/v1/public/features");
    assert!(body.is_null());
    let out = ok(
        &mut client,
        asked,
        json!({"registration": false, "captcha": true, "name": "North"}),
    );
    assert_eq!(
        events(&out),
        vec![Event::Features {
            registration: false,
            captcha: true,
            name: Some("North".to_string()),
        }]
    );
}

#[test]
fn a_captcha_is_fetched_and_signup_then_waits_for_another() {
    let mut client = Client::new(Auth::Cookie, platform());
    let out = command(&mut client, Command::Captcha);
    let (asked, method, path, _) = request(&out);
    assert_eq!(method, "GET");
    assert_eq!(path, "/api/v1/captcha");
    let captcha_id = id();
    let out = ok(
        &mut client,
        asked,
        json!({"id": captcha_id, "image": "data:image/png;base64,YQ=="}),
    );
    assert_eq!(
        events(&out),
        vec![Event::Captcha {
            id: captcha_id,
            image: "data:image/png;base64,YQ==".to_string(),
        }]
    );

    let out = command(
        &mut client,
        Command::SignUp {
            username: "sara_x".to_string(),
            password: Secret("a long enough password".to_string()),
            display_name: None,
            captcha: Some(CaptchaAnswer {
                id: captcha_id,
                answer: "THE CODE".to_string(),
            }),
        },
    );
    let (asked, _, path, body) = request(&out);
    assert_eq!(path, "/api/v1/register");
    assert_eq!(body["captcha"]["answer"], "THE CODE");
    let out = ok(&mut client, asked, json!({"account": id()}));
    assert_eq!(
        events(&out),
        vec![Event::Registered {
            username: "sara_x".to_string(),
        }]
    );
    assert!(requests(&out).is_empty());
}

#[test]
fn loading_saved_state_comes_back_or_asks_to_log_in() {
    let mut client = Client::new(Auth::Cookie, platform());
    let out = client.step(
        Input::Loaded {
            first: None,
            second: None,
            resume: true,
            token: None,
        },
        NOW,
    );
    assert_eq!(
        events(&out),
        vec![Event::NeedLogin {
            reason: LoginReason::Initial
        }]
    );
    let out = client.step(
        Input::Loaded {
            first: Some(vec![1, 2, 3]),
            second: None,
            resume: true,
            token: None,
        },
        NOW,
    );
    assert!(matches!(&events(&out)[0], Event::Error { code, .. } if code == "load_failed"));

    // What a device saved loads back, and a browser connects with its cookie at once.
    let (saver, account, _) = ready();
    let saved = saver
        .into_device()
        .unwrap()
        .export()
        .unwrap()
        .bytes
        .to_vec();
    let mut browser = Client::new(Auth::Cookie, platform());
    let out = browser.step(
        Input::Loaded {
            first: Some(saved.clone()),
            second: None,
            resume: true,
            token: None,
        },
        NOW,
    );
    assert!(
        out.iter()
            .any(|output| matches!(output, Output::Connect { bearer: None }))
    );
    let mut app = Client::new(Auth::Token, platform());
    let out = app.step(
        Input::Loaded {
            first: Some(saved.clone()),
            second: None,
            resume: true,
            token: None,
        },
        NOW,
    );
    assert_eq!(
        events(&out),
        vec![Event::NeedLogin {
            reason: LoginReason::MissingSession
        }],
        "with no token handed back, it logs in again"
    );

    // Logging in again proves the device with a signed challenge.
    let out = command(
        &mut app,
        Command::LogIn {
            username: "sara_x".to_string(),
            password: Secret("a long enough password".to_string()),
            captcha: None,
        },
    );
    let (asked, _, path, body) = request(&out);
    assert_eq!(path, "/api/v1/challenge");
    assert_eq!(body["purpose"], "device_login");
    let challenge = Bytes(vec![7; 32]);
    let out = ok(
        &mut app,
        asked,
        json!({"challenge": challenge, "account": account}),
    );
    assert!(
        !out.iter()
            .any(|output| matches!(output, Output::Open { .. })),
        "a loaded device needs no folder opened"
    );
    let (_, _, path, body) = request(&out);
    assert_eq!(path, "/api/v1/login/token");
    let device = app.device().unwrap().record().device;
    assert_eq!(body["device"]["id"], json!(device));
    assert_eq!(body["device"]["signature"].as_str().unwrap().len(), 88);

    // A phone keeps slots by account id: the challenge names the account, the phone opens that
    // folder, and the login proves the device it held.
    let log_in = |client: &mut Client| {
        command(
            client,
            Command::LogIn {
                username: "sara_x".to_string(),
                password: Secret("a long enough password".to_string()),
                captcha: None,
            },
        )
    };
    let opened = |client: &mut Client, first: Option<Vec<u8>>, of: Ulid| {
        let out = log_in(client);
        let out = ok(
            client,
            request(&out).0,
            json!({"challenge": challenge, "account": of}),
        );
        assert!(
            out.iter()
                .any(|output| matches!(output, Output::Open { account: asked } if *asked == of))
        );
        client.step(
            Input::Opened {
                first,
                second: None,
            },
            NOW,
        )
    };
    let mut phone = Client::new(Auth::Token, platform());
    let out = opened(&mut phone, Some(saved.clone()), account);
    let (_, _, path, body) = request(&out);
    assert_eq!(path, "/api/v1/login/token");
    assert_eq!(body["device"]["id"], json!(device));

    // A folder that does not load is said, and the login goes on as a new device.
    let mut phone = Client::new(Auth::Token, platform());
    let out = opened(&mut phone, Some(vec![1, 2, 3]), account);
    assert!(matches!(&events(&out)[0], Event::Error { code, .. } if code == "load_failed"));
    let (_, _, path, body) = request(&out);
    assert_eq!(path, "/api/v1/login/token");
    assert!(body.get("device").is_none());

    // So does one holding another account's device.
    let mut phone = Client::new(Auth::Token, platform());
    let out = opened(&mut phone, Some(saved), id());
    assert!(matches!(&events(&out)[0], Event::Error { code, .. } if code == "wrong_account"));
    assert!(phone.device().is_none());
    assert!(request(&out).3.get("device").is_none());

    // An Opened nobody waits for does nothing.
    let out = phone.step(
        Input::Opened {
            first: None,
            second: None,
        },
        NOW,
    );
    assert!(out.is_empty(), "{out:?}");

    // A username nobody has is said as a wrong login, as before the challenge came first.
    let mut phone = Client::new(Auth::Token, platform());
    let out = log_in(&mut phone);
    let out = phone.step(
        Input::Reply {
            id: request(&out).0,
            status: 404,
            body: json!({"ok": false, "code": "no_such_account", "message": "That account does not exist"})
                .to_string(),
        },
        NOW,
    );
    assert!(matches!(&events(&out)[0], Event::Error { code, .. } if code == "bad_login"));
}

#[test]
fn a_token_client_hands_out_its_token_takes_it_back_and_drops_it_when_the_session_goes() {
    let (client, _, _) = ready();
    let saved = client
        .into_device()
        .unwrap()
        .export()
        .unwrap()
        .bytes
        .to_vec();
    let mut app = Client::new(Auth::Token, platform());
    let out = app.step(
        Input::Loaded {
            first: Some(saved.clone()),
            second: None,
            resume: true,
            token: Some(Secret("kept".to_string())),
        },
        NOW,
    );
    assert!(
        out.iter().any(
            |output| matches!(output, Output::Connect { bearer: Some(bearer) } if bearer.0 == "kept")
        ),
        "{out:?}"
    );
    let out = app.step(
        Input::Closed {
            code: 4403,
            reason: "no_session".to_string(),
        },
        NOW,
    );
    assert_eq!(events(&out)[0], Event::Token { token: None });
    assert!(events(&out).contains(&Event::NeedLogin {
        reason: LoginReason::RejectedSession
    }));

    let mut browser = Client::new(Auth::Cookie, platform());
    let out = browser.step(
        Input::Loaded {
            first: Some(saved),
            second: None,
            resume: true,
            token: Some(Secret("ignored".to_string())),
        },
        NOW,
    );
    assert!(
        out.iter()
            .any(|output| matches!(output, Output::Connect { bearer: None }))
    );
}

#[test]
fn loading_one_username_does_not_connect_until_that_login() {
    let (saver, _, _) = ready();
    let saved = saver
        .into_device()
        .unwrap()
        .export()
        .unwrap()
        .bytes
        .to_vec();
    let mut browser = Client::new(Auth::Cookie, platform());
    let out = browser.step(
        Input::Loaded {
            first: Some(saved),
            second: None,
            resume: false,
            token: None,
        },
        NOW,
    );
    assert!(
        out.iter()
            .all(|output| !matches!(output, Output::Connect { .. }))
    );
    let out = command(
        &mut browser,
        Command::LogIn {
            username: "sara_x".to_string(),
            password: Secret("a long enough password".to_string()),
            captcha: None,
        },
    );
    assert_eq!(request(&out).2, "/api/v1/challenge");
}

#[test]
fn a_logout_waits_for_the_server_and_a_terminate_signs_with_the_words() {
    let (mut client, account, device) = ready();
    let out = command(&mut client, Command::LogOut);
    let (asked, _, path, body) = request(&out);
    assert_eq!(path, format!("/api/v1/devices/{device}/logout"));
    let signature: keryx_core::protocol::Bytes =
        serde_json::from_value(body["signature"].clone()).unwrap();
    let public = client.device().unwrap().record().device_public;
    keryx_core::mls::verify_logout(&public, &account, &device, &signature.0.try_into().unwrap())
        .unwrap();
    let out = client.step(
        Input::Reply {
            id: asked,
            status: 503,
            body: json!({"ok": false, "code": "shutting_down", "message": "Later"}).to_string(),
        },
        NOW,
    );
    assert!(
        !out.iter().any(|output| matches!(output, Output::Wipe)),
        "kept until confirmed"
    );
    assert!(client.device().is_some());
    let out = command(&mut client, Command::LogOut);
    let out = ok(&mut client, request(&out).0, json!({}));
    assert!(out.iter().any(|output| matches!(output, Output::Wipe)));
    assert!(events(&out).contains(&Event::Token { token: None }));
    assert!(events(&out).contains(&Event::LoggedOut));
    let (_, method, path, _) = request(&out);
    assert_eq!(
        (method.as_str(), path.as_str()),
        ("GET", "/api/v1/public/features")
    );
    let out = command(&mut client, Command::LogOut);
    assert!(matches!(&events(&out)[0], Event::Error { code, .. } if code == "no_device"));

    let other = id();
    let out = command(
        &mut client,
        Command::Terminate {
            device: other,
            words: Secret(WORDS.to_string()),
        },
    );
    let (asked, _, path, _) = request(&out);
    assert_eq!(path, format!("/api/v1/devices/{other}/terminate"));
    let out = ok(&mut client, asked, json!({}));
    assert_eq!(events(&out), vec![Event::Terminated { device: other }]);
    let out = command(
        &mut client,
        Command::Terminate {
            device: other,
            words: Secret("wrong".to_string()),
        },
    );
    assert!(matches!(&events(&out)[0], Event::Error { code, .. } if code == "bad_words"));
}

#[test]
fn seen_typing_and_pointers_go_out_as_frames() {
    let (mut client, _, _) = ready();
    client.step(Input::Connected, NOW);
    let chat = id();
    let out = command(
        &mut client,
        Command::Seen {
            thread: None,
            topic: None,
            chat,
            up_to_seq: 4,
        },
    );
    assert!(matches!(
        frames(&out)[0],
        ClientFrame::Seen {
            up_to_seq: 4,
            client_seen_at: NOW,
            ..
        }
    ));
    let out = command(
        &mut client,
        Command::Typing {
            thread: None,
            topic: None,
            chat,
            on: true,
        },
    );
    assert_eq!(
        frames(&out),
        vec![ClientFrame::Typing {
            thread_seq: None,
            topic: None,
            chat,
            on: true
        }]
    );
    let out = command(
        &mut client,
        Command::Delete {
            chat,
            target: Pointer::Seq(3),
            remove: Vec::new(),
        },
    );
    assert!(matches!(
        &events(&out)[0],
        Event::Pending {
            target: Some(Pointer::Seq(3)),
            ..
        }
    ));
}

// -------------------------------------------------------------------------------------------------
// The scripted server: a small in-memory stand-in for `keryx serve`, with phones running the real
// client against it, and anything dropped, lost, refused or failed on cue.
// -------------------------------------------------------------------------------------------------

const SECOND: i64 = 1_000;
const DAY: i64 = 86_400_000;
const OMID_WORDS: &str =
    "legal winner thank year wave sausage worth useful legal winner thank yellow";
const MINA_WORDS: &str =
    "letter advice cage absurd amount doctor acoustic avoid letter advice cage above";

struct HubAccount {
    id: Ulid,
    username: String,
    keys: Option<AccountKeysBody>,
}

struct HubDevice {
    id: Ulid,
    account: Ulid,
    public: Vec<u8>,
    stamp: Vec<u8>,
    statement: Option<Vec<u8>>,
}

struct HubChat {
    id: Ulid,
    chat_type: ChatType,
    member_list: Vec<Ulid>,
    message_list: Vec<MessageFrame>,
    epoch: Option<u64>,
    group_info: Option<(u64, Vec<u8>)>,
    wrap_list: Vec<WrapEntry>,
    position_list: Vec<MarkItem>,
    draft_list: Vec<(Ulid, DraftItem)>,
    profile: Option<ChatProfileItem>,
    topics: Vec<TopicItem>,
}

struct HubFile {
    id: Ulid,
    chat: Ulid,
    account: Ulid,
    chunks: u64,
    size: u64,
    held: Vec<Vec<u8>>,
    used: bool,
    removed: bool,
}

/// What happens to the next frame of a kind a phone sends.
#[derive(Clone, Copy)]
enum Fault {
    /// It never reaches the server.
    Drop,
    /// The server handles it, and its answer is lost.
    Lose,
    /// The server refuses it with this code, without handling it.
    Refuse(&'static str),
}

/// What happens to the next request for a method and path.
enum RestFault {
    /// This status and code, without handling it. Status 0 is nothing answering.
    Answer(u16, &'static str),
    /// The server handles it, and nothing answers.
    Lose,
    /// A 200 whose body cannot be read, without handling it.
    Unreadable,
}

/// A repeatable source that can change without holding a full large file in the test process.
struct SourceFile {
    size: u64,
    byte: u8,
    denied: bool,
}

impl SourceFile {
    fn read(&self, size: u64, offset: u64, length: u64) -> Result<Vec<u8>, StorageError> {
        if self.denied {
            return Err(StorageError::PermissionDenied);
        }
        if self.size != size || offset + length > size {
            return Err(StorageError::SourceChanged);
        }
        Ok(vec![self.byte; length as usize])
    }
}

#[derive(Default)]
struct FileDisk {
    sources: HashMap<String, SourceFile>,
    staged: HashMap<Ulid, Vec<u8>>,
    partial: HashMap<Ulid, BTreeMap<u64, Vec<u8>>>,
    finished: HashMap<Ulid, Vec<u8>>,
    stage_list: Vec<Ulid>,
    source_reads: Vec<(Ulid, u64)>,
    fail_write: Option<StorageError>,
    fail_remove: Option<StorageError>,
}

impl FileDisk {
    fn source(&self, source: &Secret) -> Result<&SourceFile, StorageError> {
        self.sources
            .get(&source.0)
            .ok_or(StorageError::SourceMissing)
    }

    fn run(&mut self, request: FileStoreRequest) -> Result<FileStoreResult, StorageError> {
        match request {
            FileStoreRequest::Stage { job, source, size } => {
                self.stage_list.push(job);
                if !self.staged.contains_key(&job) {
                    let bytes = self.source(&source)?.read(size, 0, size)?;
                    self.staged.insert(job, bytes);
                }
            }
            FileStoreRequest::Read {
                job,
                source,
                offset,
                length,
                size,
            } => {
                let bytes = if let Some(source) = source {
                    self.source_reads.push((job, offset));
                    self.source(&source)?.read(size, offset, length)?
                } else {
                    self.staged
                        .get(&job)
                        .ok_or(StorageError::SourceMissing)?
                        .get(offset as usize..(offset + length) as usize)
                        .ok_or(StorageError::SourceChanged)?
                        .to_vec()
                };
                return Ok(FileStoreResult::Read {
                    bytes: Bytes(bytes),
                });
            }
            FileStoreRequest::Write { job, offset, bytes } => {
                if let Some(error) = self.fail_write.take() {
                    return Err(error);
                }
                assert!(!self.finished.contains_key(&job));
                self.partial.entry(job).or_default().insert(offset, bytes.0);
            }
            FileStoreRequest::Finalize { job, size } => {
                if let Some(bytes) = self.finished.get(&job) {
                    assert_eq!(bytes.len() as u64, size);
                } else {
                    let chunks = self.partial.remove(&job).expect("partial file");
                    let mut bytes = Vec::new();
                    for (offset, chunk) in chunks {
                        assert_eq!(offset, bytes.len() as u64);
                        bytes.extend(chunk);
                    }
                    assert_eq!(bytes.len() as u64, size);
                    self.finished.insert(job, bytes);
                }
            }
            FileStoreRequest::Promote { job, size } => {
                if let Some(bytes) = self.finished.get(&job) {
                    assert_eq!(bytes.len() as u64, size);
                } else {
                    let bytes = self
                        .staged
                        .remove(&job)
                        .ok_or(StorageError::SourceMissing)?;
                    if bytes.len() as u64 != size {
                        return Err(StorageError::Corrupt);
                    }
                    self.finished.insert(job, bytes);
                }
            }
            FileStoreRequest::Remove { job } => {
                if let Some(error) = self.fail_remove.take() {
                    return Err(error);
                }
                self.staged.remove(&job);
                self.partial.remove(&job);
                self.finished.remove(&job);
            }
            FileStoreRequest::Clear => {
                self.staged.clear();
                self.partial.clear();
                self.finished.clear();
            }
        }
        Ok(FileStoreResult::Done)
    }
}

struct Phone {
    client: Client,
    /// The session, as the server knows it.
    account: Option<Ulid>,
    device: Option<Ulid>,
    up: bool,
    connecting: bool,
    network: bool,
    /// Replaced by a reload, and left alone.
    gone: bool,
    requests: VecDeque<(u64, String, String, Option<String>)>,
    sent: VecDeque<ClientFrame>,
    inbox: VecDeque<ServerFrame>,
    saves: VecDeque<(u64, u8, Vec<u8>)>,
    slots: [Option<Vec<u8>>; 2],
    events: Vec<Event>,
    wake: Option<i64>,
    rest_faults: Vec<(String, RestFault)>,
    frame_faults: Vec<(&'static str, Fault)>,
    /// The next frame of each of these kinds pushed to this phone is lost on the way.
    lost_list: Vec<&'static str>,
    failing_saves: usize,
    /// Saves are left unanswered, as if the app stopped mid-write.
    stall_saves: bool,
    /// Every request, as "METHOD path", in order.
    asked_list: Vec<String>,
    /// Every frame that reached the server, by kind, in order.
    frame_list: Vec<&'static str>,
    connects: usize,
    wiped: bool,
    /// The files the platform holds, by handle: what it uploads and what it downloads into.
    held: HashMap<u64, Vec<u8>>,
    reads: VecDeque<(u64, u64, u64, u64)>,
    puts: VecDeque<(u64, String, Vec<u8>)>,
    gets: VecDeque<(u64, String)>,
    checkpoints: HashMap<(bool, u64), (Bytes, Vec<Ulid>)>,
    retained_downloads: HashSet<u64>,
    /// The next reads come back one byte short.
    short_reads: usize,
    /// What the client handed its call code: joins, keys, leaves and text.
    call_outputs: Vec<Output>,
    /// The archive the platform keeps on disk, which a reload keeps.
    archive: BTreeMap<(Ulid, u64), MessageFrame>,
    archive_problems: BTreeMap<(Ulid, u64), Problem>,
    archive_calls: BTreeMap<(Ulid, u64, u64), CallEvent>,
    archive_chat_events: BTreeMap<(Ulid, u64), ChatEvent>,
    rules_seen: Vec<RulesSeen>,
    /// Archive and event-store requests waiting for the platform.
    archive_work: VecDeque<Output>,
    /// The next archive writes fail.
    failing_rows: usize,
    /// What the typed store keeps across workers.
    inbox_records: BTreeMap<Ulid, InboxRecord>,
    outbox_records: BTreeMap<Ulid, OutboxRecord>,
    download_records: BTreeMap<Ulid, keryx_core::client::DownloadRecord>,
    file_disk: FileDisk,
    stall_gets: bool,
    last_order: u64,
    stall_event_store: bool,
}

struct World {
    now: i64,
    phones: Vec<Phone>,
    accounts: Vec<HubAccount>,
    devices: Vec<HubDevice>,
    issued: Vec<(Ulid, Ulid)>,
    packages: Vec<(Ulid, Vec<u8>)>,
    chats: Vec<HubChat>,
    group_attempts: Vec<CreateGroupBody>,
    topic_attempts: Vec<CreateTopicBody>,
    atomic_direct_attempts: Option<Vec<CreateChatBody>>,
    welcomes: Vec<(Ulid, Ulid, Ulid, Vec<u8>)>,
    max_devices: Option<usize>,
    /// Every Welcome is stored as garbage.
    garble_welcomes: bool,
    /// Every wrap a commit carries for this account is stored as garbage.
    garble_wraps_for: Option<Ulid>,
    /// The chat list leaves out each chat's epoch, as the field is optional.
    hide_epoch: bool,
    files: Vec<HubFile>,
    /// Every chunk handed out has its first byte changed.
    garble_chunks: bool,
    /// What happened inside each call, by chat and the call's sequence id.
    call_events: HashMap<(Ulid, u64), Vec<CallEvent>>,
    settings: HashMap<Ulid, (u64, Vec<KvItem>)>,
}

fn reply_ok(data: Value) -> (u16, String) {
    (200, json!({"ok": true, "data": data}).to_string())
}

fn reply_no(status: u16, code: &str) -> (u16, String) {
    (
        status,
        json!({"ok": false, "code": code, "message": "Refused"}).to_string(),
    )
}

fn refused(reference: Ulid, code: &str) -> ServerFrame {
    ServerFrame::Refused {
        account_list: None,
        seconds: None,
        reference,
        code: code.to_string(),
        message: "Refused".to_string(),
        call_seq: None,
        version: None,
        kv_list: None,
    }
}

fn parse(text: &str) -> Ulid {
    Ulid::parse(text).unwrap()
}

fn kind_of(frame: &ClientFrame) -> &'static str {
    match frame {
        ClientFrame::CreateDirect { .. } => "create_direct",
        ClientFrame::CreateGroup { .. } => "create_group",
        ClientFrame::CreateTopic { .. } => "create_topic",
        ClientFrame::Send(send) if send.kind == Kind::Commit => "commit",
        ClientFrame::Send(_) => "send",
        ClientFrame::WelcomeReceived { .. } => "welcome_received",
        ClientFrame::ScriptClaim { .. } => "script_claim",
        ClientFrame::ScriptClaimStatus { .. } => "script_claim_status",
        ClientFrame::OwnershipOfferStatus { .. } => "ownership_offer_status",
        ClientFrame::OwnershipOfferAnswer { .. } => "ownership_offer_answer",
        ClientFrame::ChatRemovePair { .. } => "chat_remove_pair",
        ClientFrame::Seen { .. } => "seen",
        ClientFrame::Received { .. } => "received",
        ClientFrame::Typing { .. } => "typing",
        ClientFrame::Sync { .. } => "sync",
        ClientFrame::MessageRange { .. } => "message_range",
        ClientFrame::Times { .. } => "times",
        ClientFrame::Draft { .. } => "draft",
        ClientFrame::FolderId { .. } => "folder_id",
        ClientFrame::ChatFolders { .. } => "chat_folders",
        ClientFrame::GroupInfo { .. } => "group_info",
        ClientFrame::Ping { .. } => "ping",
        ClientFrame::Wraps { .. } => "wraps",
        ClientFrame::CallEvent { .. } => "call_event",
        ClientFrame::ProfileKeys { .. } => "profile_keys",
        ClientFrame::Presence { .. } => "presence",
        ClientFrame::PresenceOf { .. } => "presence_of",
        ClientFrame::Kv { .. } => "kv",
        ClientFrame::KvSet { .. } => "kv_set",
        ClientFrame::ChatRemove { .. } => "chat_remove",
        ClientFrame::Leave { .. } => "leave",
        ClientFrame::ChatRole { .. } => "chat_role",
        ClientFrame::JoinRequest { .. } => "join_request",
        ClientFrame::JoinCancel { .. } => "join_cancel",
        ClientFrame::JoinDecline { .. } => "join_decline",
        ClientFrame::Invite { .. } => "invite",
        ClientFrame::InviteAnswer { .. } => "invite_answer",
        ClientFrame::Members { .. } => "members",
        ClientFrame::Topics { .. } => "topics",
        ClientFrame::ChatProfile { .. } => "chat_profile",
        ClientFrame::ChatOptions { .. } => "chat_options",
        ClientFrame::Findable { .. } => "findable",
        ClientFrame::TopicProfile { .. } => "topic_profile",
        ClientFrame::TopicOptions { .. } => "topic_options",
        ClientFrame::TopicRole { .. } => "topic_role",
    }
}

fn reference_of(frame: &ClientFrame) -> Ulid {
    match frame {
        ClientFrame::Send(send) => send.reference,
        ClientFrame::CreateDirect { reference, .. }
        | ClientFrame::CreateGroup { reference, .. }
        | ClientFrame::CreateTopic { reference, .. }
        | ClientFrame::Seen { reference, .. }
        | ClientFrame::Received { reference, .. }
        | ClientFrame::Sync { reference, .. }
        | ClientFrame::MessageRange { reference, .. }
        | ClientFrame::ScriptClaim { reference, .. }
        | ClientFrame::ScriptClaimStatus { reference, .. }
        | ClientFrame::OwnershipOfferStatus { reference, .. }
        | ClientFrame::OwnershipOfferAnswer { reference, .. }
        | ClientFrame::ChatRemovePair { reference, .. }
        | ClientFrame::Times { reference, .. }
        | ClientFrame::Draft { reference, .. }
        | ClientFrame::FolderId { reference }
        | ClientFrame::ChatFolders { reference, .. }
        | ClientFrame::GroupInfo { reference, .. }
        | ClientFrame::Ping { reference }
        | ClientFrame::Wraps { reference, .. }
        | ClientFrame::CallEvent { reference, .. }
        | ClientFrame::ProfileKeys { reference, .. }
        | ClientFrame::PresenceOf { reference, .. }
        | ClientFrame::Kv { reference, .. }
        | ClientFrame::KvSet { reference, .. }
        | ClientFrame::ChatRemove { reference, .. }
        | ClientFrame::Leave { reference, .. }
        | ClientFrame::ChatRole { reference, .. }
        | ClientFrame::JoinRequest { reference, .. }
        | ClientFrame::JoinCancel { reference, .. }
        | ClientFrame::JoinDecline { reference, .. }
        | ClientFrame::Invite { reference, .. }
        | ClientFrame::InviteAnswer { reference, .. }
        | ClientFrame::Members { reference, .. }
        | ClientFrame::Topics { reference, .. }
        | ClientFrame::ChatProfile { reference, .. }
        | ClientFrame::ChatOptions { reference, .. }
        | ClientFrame::Findable { reference, .. }
        | ClientFrame::TopicProfile { reference, .. }
        | ClientFrame::TopicOptions { reference, .. }
        | ClientFrame::TopicRole { reference, .. } => *reference,
        ClientFrame::Typing { .. }
        | ClientFrame::Presence { .. }
        | ClientFrame::WelcomeReceived { .. } => Ulid::from_bytes([0; 16]),
    }
}

fn wiped(chat: Ulid, seq: u64, at: i64) -> MessageFrame {
    MessageFrame {
        hidden: false,
        thread_seq: None,
        topic: None,
        chat,
        seq,
        device: None,
        kind: None,
        content_kind: None,
        encrypted: None,
        epoch: None,
        pointer_seq: None,
        client_sent_at: None,
        server_saved_at: Some(at),
        body: None,
        signature: None,
    }
}

/// How many rows the fake server puts in one `sync` page, small so tests reach a second page.
const SYNC_PAGE: usize = 20;

fn message_position(message: &MessageFrame) -> SyncPosition {
    SyncPosition {
        at: message.server_saved_at.unwrap_or(0),
        chat: message.chat,
        seq: message.seq,
        n: 0,
    }
}

fn call_position(event: &CallEvent) -> SyncPosition {
    SyncPosition {
        at: event.server_at,
        chat: event.chat,
        seq: event.call_seq,
        n: event.n,
    }
}

impl Phone {
    fn commit_events(&mut self, transaction: EventTransaction) -> EventStoreResult {
        if !transaction.rules_seen.is_empty() {
            assert!(
                transaction
                    .outbox_update
                    .iter()
                    .any(|record| record.completed)
            );
            assert!(transaction.snapshot.is_some());
        }
        if let Some(record) = &transaction.outbox_insert {
            if let Some(existing) = self.outbox_records.get(&record.id) {
                return EventStoreResult::DuplicateOutbox {
                    existing: existing.clone(),
                };
            }
            assert!(transaction.inbox_insert.is_none());
        }
        if let Some(record) = transaction.inbox_insert {
            if let Some(existing) = self.inbox_records.get(&record.id) {
                return EventStoreResult::Duplicate {
                    existing: existing.clone(),
                };
            }
            assert!(record.order > self.last_order);
            self.last_order = record.order;
            self.inbox_records.insert(record.id, record);
        }
        for record in transaction.inbox_update {
            assert!(self.inbox_records.insert(record.id, record).is_some());
        }
        for id in transaction.inbox_complete {
            assert!(self.inbox_records.remove(&id).is_some());
        }
        if let Some(record) = transaction.outbox_insert {
            assert!(record.order > self.last_order);
            self.last_order = record.order;
            self.outbox_records.insert(record.id, record);
        }
        for record in transaction.outbox_update {
            assert!(self.outbox_records.insert(record.id, record).is_some());
        }
        for record in transaction.download_update {
            self.last_order = self.last_order.max(record.order);
            self.download_records.insert(record.id, record);
        }
        for id in transaction.download_remove {
            self.download_records.remove(&id);
        }
        if let Some(rows) = transaction.archive {
            assert_eq!(self.failing_rows, 0);
            for problem in rows.message_problem_list {
                let key = (problem.chat, problem.seq);
                if let Some(reason) = problem.problem {
                    self.archive_problems.insert(key, reason);
                } else {
                    self.archive_problems.remove(&key);
                }
            }
            self.archive_do(Output::SaveRows {
                id: 0,
                message_list: rows.message_list,
                call_list: rows.call_list,
                chat_event_list: rows.chat_event_list,
            });
        }
        if let Some(snapshot) = transaction.snapshot {
            self.slots[usize::from(snapshot.slot)] = Some(snapshot.bytes.0);
        }
        self.rules_seen.extend(transaction.rules_seen);
        EventStoreResult::Committed
    }

    fn event_store_do(&mut self, id: u64, request: EventStoreRequest) -> Input {
        let result = match request {
            EventStoreRequest::Load => {
                let [first, second] = self.slots.clone().map(|slot| slot.map(Bytes));
                EventStoreResult::Loaded {
                    first,
                    second,
                    last_order: self.last_order,
                    inbox: self.inbox_records.values().cloned().collect(),
                    downloads: self.download_records.values().cloned().collect(),
                    outbox: self
                        .outbox_records
                        .values()
                        .filter(|record| !record.completed)
                        .cloned()
                        .collect(),
                }
            }
            EventStoreRequest::Commit { transaction } => self.commit_events(*transaction),
            EventStoreRequest::ReadOutbox { id } => EventStoreResult::Outbox {
                record: self.outbox_records.get(&id).cloned(),
            },
            EventStoreRequest::ReadRows {
                chat,
                before_seq,
                limit,
            } => {
                let Input::RowsRead {
                    message_list,
                    call_list,
                    chat_event_list,
                    ..
                } = self.archive_do(Output::ReadRows {
                    id,
                    chat,
                    before_seq,
                    limit,
                })
                else {
                    unreachable!("archive read result")
                };
                EventStoreResult::Archive {
                    rows: ArchiveRows {
                        message_problem_list: message_list
                            .iter()
                            .filter_map(|row| {
                                self.archive_problems
                                    .get(&(row.chat, row.seq))
                                    .map(|reason| ArchiveProblem {
                                        chat: row.chat,
                                        seq: row.seq,
                                        problem: Some(*reason),
                                    })
                            })
                            .collect(),
                        message_list,
                        call_list,
                        chat_event_list,
                    },
                }
            }
            EventStoreRequest::ReadAttachment { chat, seq } => {
                let mut rows = ArchiveRows::default();
                if let Some(row) = self.archive.get(&(chat, seq)) {
                    rows.message_list.push(row.clone());
                    rows.message_list.extend(
                        self.archive
                            .values()
                            .filter(|row| {
                                row.chat == chat
                                    && row.kind == Some(Kind::Edit)
                                    && row.pointer_seq == Some(seq)
                            })
                            .cloned(),
                    );
                }
                EventStoreResult::Archive { rows }
            }
            EventStoreRequest::ReadPreviews { chat_list } => {
                let mut rows = ArchiveRows::default();
                for scope in chat_list {
                    // Return the bounded archive so core's final eligibility and access checks
                    // are exercised even when the store supplies more rows than it needs.
                    for (_, row) in self
                        .archive
                        .range((scope.chat, 1)..=(scope.chat, scope.through_seq.max(1)))
                    {
                        if row.seq > scope.through_seq {
                            continue;
                        }
                        rows.message_list.push(row.clone());
                        if let Some(reason) = self.archive_problems.get(&(row.chat, row.seq)) {
                            rows.message_problem_list.push(ArchiveProblem {
                                chat: row.chat,
                                seq: row.seq,
                                problem: Some(*reason),
                            });
                        }
                    }
                    rows.call_list.extend(
                        self.archive_calls
                            .values()
                            .filter(|row| row.chat == scope.chat)
                            .cloned(),
                    );
                }
                EventStoreResult::Previews { rows }
            }
            EventStoreRequest::ScanRows { before, limit } => {
                let Input::RowsScanned {
                    message_list,
                    total,
                    ..
                } = self.archive_do(Output::ScanRows { id, before, limit })
                else {
                    unreachable!("archive scan result")
                };
                EventStoreResult::Scanned {
                    message_list,
                    total,
                }
            }
            EventStoreRequest::Clear => {
                self.inbox_records.clear();
                self.outbox_records.clear();
                self.download_records.clear();
                self.slots = [None, None];
                self.archive.clear();
                self.archive_problems.clear();
                self.archive_calls.clear();
                self.archive_chat_events.clear();
                self.rules_seen.clear();
                self.last_order = 0;
                self.wiped = true;
                EventStoreResult::Cleared
            }
        };
        storage_reply(id, result)
    }

    /// What the platform does with an archive output, and its answer.
    fn archive_do(&mut self, work: Output) -> Input {
        match work {
            Output::EventStore { id, request } => self.event_store_do(id, *request),
            Output::FileStore { id, request } => Input::FileStoreResult {
                id,
                result: self
                    .file_disk
                    .run(*request)
                    .unwrap_or_else(|error| FileStoreResult::Failed { error }),
            },
            Output::SaveTransfer {
                id,
                upload,
                handle,
                checkpoint,
                files,
            } => {
                self.checkpoints
                    .insert((upload, handle), (checkpoint, files));
                if !upload {
                    self.retained_downloads.insert(handle);
                }
                Input::TransferSaved {
                    id,
                    upload,
                    saved: true,
                }
            }
            Output::SaveRows {
                id,
                message_list,
                call_list,
                chat_event_list,
            } => {
                if self.failing_rows > 0 {
                    self.failing_rows -= 1;
                    return Input::RowsSaveFailed { id };
                }
                for message in message_list {
                    let key = (message.chat, message.seq);
                    if message.kind.is_none() && !message.hidden {
                        self.archive_calls
                            .retain(|(chat, call_seq, _), _| (*chat, *call_seq) != key);
                        self.archive.insert(key, message);
                    } else if self
                        .archive
                        .get(&key)
                        .is_some_and(|kept| kept.hidden || (message.hidden && kept.kind.is_some()))
                    {
                        self.archive.insert(key, message);
                    } else {
                        self.archive.entry(key).or_insert(message);
                    }
                }
                for event in call_list {
                    self.archive_calls
                        .entry((event.chat, event.call_seq, event.n))
                        .or_insert(event);
                }
                for event in chat_event_list {
                    self.archive_chat_events
                        .entry((event.chat, event.n))
                        .or_insert(event);
                }
                Input::RowsSaved { id }
            }
            Output::ReadRows {
                id,
                chat,
                before_seq,
                limit,
            } => {
                let before = before_seq.unwrap_or(u64::MAX);
                let mut message_list: Vec<MessageFrame> = self
                    .archive
                    .range((chat, 0)..(chat, before))
                    .rev()
                    .take(usize::try_from(limit).unwrap())
                    .map(|(_, message)| message.clone())
                    .collect();
                message_list.reverse();
                let call_list = self
                    .archive_calls
                    .iter()
                    .filter(|((c, call_seq, _), _)| {
                        *c == chat && message_list.iter().any(|message| message.seq == *call_seq)
                    })
                    .map(|(_, event)| event.clone())
                    .collect();
                Input::RowsRead {
                    id,
                    message_list,
                    call_list,
                    chat_event_list: self
                        .archive_chat_events
                        .range((chat, 0)..=(chat, u64::MAX))
                        .map(|(_, event)| event.clone())
                        .collect(),
                }
            }
            // Newest first by server time, chat and sequence id, after where the last read stopped.
            Output::ScanRows { id, before, limit } => {
                let at = |message: &MessageFrame| {
                    (
                        message.server_saved_at.unwrap_or(0),
                        message.chat,
                        message.seq,
                    )
                };
                let mut message_list: Vec<MessageFrame> = self
                    .archive
                    .values()
                    .filter(|message| {
                        before.is_none_or(|before| {
                            at(message) < (before.saved_at, before.chat, before.seq)
                        })
                    })
                    .cloned()
                    .collect();
                message_list.sort_by_key(|message| std::cmp::Reverse(at(message)));
                message_list.truncate(usize::try_from(limit).unwrap());
                Input::RowsScanned {
                    id,
                    message_list,
                    total: u64::try_from(self.archive.len()).unwrap(),
                }
            }
            _ => unreachable!("not archive work"),
        }
    }
}

impl World {
    fn new() -> Self {
        Self {
            now: NOW,
            phones: Vec::new(),
            accounts: Vec::new(),
            devices: Vec::new(),
            issued: Vec::new(),
            packages: Vec::new(),
            chats: Vec::new(),
            group_attempts: Vec::new(),
            topic_attempts: Vec::new(),
            atomic_direct_attempts: None,
            welcomes: Vec::new(),
            max_devices: None,
            garble_welcomes: false,
            garble_wraps_for: None,
            hide_epoch: false,
            files: Vec::new(),
            garble_chunks: false,
            call_events: HashMap::new(),
            settings: HashMap::new(),
        }
    }

    fn phone(&mut self, auth: Auth) -> usize {
        self.phones.push(Phone {
            client: Client::new(auth, platform()),
            account: None,
            device: None,
            up: false,
            connecting: false,
            network: true,
            gone: false,
            requests: VecDeque::new(),
            sent: VecDeque::new(),
            inbox: VecDeque::new(),
            saves: VecDeque::new(),
            slots: [None, None],
            events: Vec::new(),
            wake: None,
            rest_faults: Vec::new(),
            frame_faults: Vec::new(),
            lost_list: Vec::new(),
            failing_saves: 0,
            stall_saves: false,
            asked_list: Vec::new(),
            frame_list: Vec::new(),
            connects: 0,
            wiped: false,
            held: HashMap::new(),
            reads: VecDeque::new(),
            puts: VecDeque::new(),
            gets: VecDeque::new(),
            checkpoints: HashMap::new(),
            retained_downloads: HashSet::new(),
            short_reads: 0,
            call_outputs: Vec::new(),
            archive: BTreeMap::new(),
            archive_problems: BTreeMap::new(),
            archive_calls: BTreeMap::new(),
            archive_chat_events: BTreeMap::new(),
            rules_seen: Vec::new(),
            archive_work: VecDeque::new(),
            failing_rows: 0,
            inbox_records: BTreeMap::new(),
            outbox_records: BTreeMap::new(),
            download_records: BTreeMap::new(),
            file_disk: FileDisk::default(),
            stall_gets: false,
            last_order: 0,
            stall_event_store: false,
        });
        self.phones.len() - 1
    }

    fn input(&mut self, p: usize, input: Input) {
        let out = self.phones[p].client.step(input, self.now);
        let phone = &mut self.phones[p];
        let mut opened = None;
        for output in out {
            match output {
                Output::Send { text } => {
                    assert!(phone.up, "a frame while the socket is down");
                    phone.sent.push_back(serde_json::from_str(&text.0).unwrap());
                }
                Output::Request {
                    id,
                    method,
                    path,
                    body,
                    ..
                } => {
                    let body = body.map(|body| body.0.clone());
                    phone.requests.push_back((id, method, path, body));
                }
                Output::Connect { .. } => {
                    phone.connecting = true;
                    phone.connects += 1;
                }
                Output::Disconnect => {
                    phone.up = false;
                    phone.connecting = false;
                    phone.sent.clear();
                    phone.inbox.clear();
                }
                Output::Save { id, slot, bytes } => phone.saves.push_back((id, slot, bytes)),
                Output::Wipe => {
                    phone.slots = [None, None];
                    phone.wiped = true;
                }
                Output::WakeAt { at } => phone.wake = Some(at),
                Output::Event { event } => phone.events.push(*event),
                Output::ReadChunk {
                    handle,
                    n,
                    offset,
                    length,
                } => phone.reads.push_back((handle, n, offset, length)),
                Output::PutChunk {
                    id, path, bytes, ..
                } => phone.puts.push_back((id, path, bytes)),
                Output::GetChunk { id, path, .. } => phone.gets.push_back((id, path)),
                Output::JoinCall { .. }
                | Output::CallKey { .. }
                | Output::LeaveCall { .. }
                | Output::CallText { .. }
                | Output::RecordingKeys { .. } => phone.call_outputs.push(output),
                Output::SaveRows { .. }
                | Output::EventStore { .. }
                | Output::FileStore { .. }
                | Output::ReadRows { .. }
                | Output::ScanRows { .. }
                | Output::SaveTransfer { .. } => phone.archive_work.push_back(output),
                Output::WriteChunk {
                    handle,
                    n,
                    offset,
                    bytes,
                    ..
                } => {
                    let held = phone.held.entry(handle).or_default();
                    let start = usize::try_from(offset).unwrap();
                    if held.len() < start + bytes.len() {
                        held.resize(start + bytes.len(), 0);
                    }
                    held[start..start + bytes.len()].copy_from_slice(&bytes);
                    if phone.retained_downloads.contains(&handle) {
                        opened = Some(Input::ChunkWritten {
                            handle,
                            n,
                            saved: true,
                        });
                    }
                }
                // One account per phone here, so its kept slots are that account's.
                Output::Open { .. } => {
                    let [first, second] = phone.slots.clone();
                    opened = Some(Input::Opened { first, second });
                }
            }
        }
        if let Some(input) = opened {
            self.input(p, input);
        }
    }

    fn command(&mut self, p: usize, command: Command) {
        self.input(p, Input::Command { command });
    }

    fn submit(&mut self, p: usize, id: Ulid, command: Command, depends_on: Vec<Ulid>) {
        self.input(
            p,
            Input::Submit {
                id,
                command: Box::new(command),
                depends_on,
                new_ids: Vec::new(),
            },
        );
    }

    fn outbox_status(&self, p: usize, id: Ulid) -> Option<&OutboxStatus> {
        self.phones[p]
            .events
            .iter()
            .rev()
            .find_map(|event| match event {
                Event::Outbox {
                    id: item, status, ..
                } if *item == id => Some(status),
                _ => None,
            })
    }

    /// Runs every phone until nothing is left to do.
    fn settle(&mut self) {
        let mut rounds = 0;
        loop {
            let mut moved = false;
            for p in 0..self.phones.len() {
                if self.step_one(p) {
                    moved = true;
                }
            }
            if !moved {
                return;
            }
            rounds += 1;
            assert!(rounds < 20_000, "the phones never settle");
        }
    }

    /// One thing for this phone: a connection, a save, a request, a frame to the server or one
    /// from it.
    fn step_one(&mut self, p: usize) -> bool {
        if self.phones[p].gone {
            return false;
        }
        if self.phones[p].connecting {
            self.phones[p].connecting = false;
            if !self.phones[p].network {
                self.input(
                    p,
                    Input::Closed {
                        code: 1006,
                        reason: String::new(),
                    },
                );
                return true;
            }
            if let Some(reason) = self.refusal(p) {
                self.input(
                    p,
                    Input::Closed {
                        code: 4403,
                        reason: reason.to_string(),
                    },
                );
                return true;
            }
            self.phones[p].up = true;
            self.phones[p].inbox.push_back(ServerFrame::Features {
                ping_after: 5,
                ping_every: 3_000_000,
                ping_timeout: 5,
            });
            self.input(p, Input::Connected);
            self.hand_welcomes(p);
            return true;
        }
        if !self.phones[p].stall_saves
            && let Some((id, slot, bytes)) = self.phones[p].saves.pop_front()
        {
            let phone = &mut self.phones[p];
            if phone.failing_saves > 0 {
                phone.failing_saves -= 1;
                self.input(p, Input::SaveFailed { id });
            } else {
                phone.slots[usize::from(slot)] = Some(bytes);
                self.input(p, Input::Saved { id });
            }
            return true;
        }
        if (!self.phones[p].stall_event_store
            || !matches!(
                self.phones[p].archive_work.front(),
                Some(Output::EventStore { .. })
            ))
            && let Some(work) = self.phones[p].archive_work.pop_front()
        {
            let input = self.phones[p].archive_do(work);
            self.input(p, input);
            return true;
        }
        if let Some((id, method, path, body)) = self.phones[p].requests.pop_front() {
            let (status, body) = self.answer(p, &method, &path, body.as_deref());
            self.input(p, Input::Reply { id, status, body });
            return true;
        }
        if let Some((handle, n, offset, length)) = self.phones[p].reads.pop_front() {
            let phone = &mut self.phones[p];
            let start = usize::try_from(offset).unwrap();
            let mut end = start + usize::try_from(length).unwrap();
            if phone.short_reads > 0 {
                phone.short_reads -= 1;
                end -= 1;
            }
            let bytes = phone.held[&handle][start..end].to_vec();
            self.input(p, Input::ChunkRead { handle, n, bytes });
            return true;
        }
        if let Some((id, path, bytes)) = self.phones[p].puts.pop_front() {
            let (status, body) = self.put_chunk(p, &path, bytes);
            self.input(p, Input::Reply { id, status, body });
            return true;
        }
        if !self.phones[p].stall_gets && !self.phones[p].gets.is_empty() {
            self.fetch_at(p, 0);
            return true;
        }
        if let Some(frame) = self.phones[p].sent.pop_front() {
            self.receive(p, frame);
            return true;
        }
        if let Some(frame) = self.phones[p].inbox.pop_front() {
            let text = serde_json::to_string(&frame).unwrap();
            self.input(p, Input::Frame { text });
            return true;
        }
        false
    }

    /// Moves the clock on, firing each phone's timer as it falls due.
    fn advance(&mut self, by: i64) {
        let end = self.now + by;
        loop {
            let mut next: Option<(i64, usize)> = None;
            for (p, phone) in self.phones.iter().enumerate() {
                if phone.gone {
                    continue;
                }
                if let Some(at) = phone.wake
                    && at <= end
                    && !matches!(next, Some((earliest, _)) if earliest <= at)
                {
                    next = Some((at, p));
                }
            }
            let Some((at, p)) = next else {
                break;
            };
            self.now = self.now.max(at);
            self.phones[p].wake = None;
            self.input(p, Input::Timer);
            self.settle();
        }
        self.now = end;
    }

    fn fetch_at(&mut self, p: usize, index: usize) {
        let (id, path) = self.phones[p].gets.remove(index).unwrap();
        let (status, bytes) = self.get_chunk(p, &path);
        self.input(p, Input::Fetched { id, status, bytes });
    }

    /// The connection drops, and whatever was on its way is lost.
    fn cut(&mut self, p: usize) {
        let phone = &mut self.phones[p];
        phone.up = false;
        phone.connecting = false;
        phone.sent.clear();
        phone.inbox.clear();
        self.input(
            p,
            Input::Closed {
                code: 1006,
                reason: String::new(),
            },
        );
    }

    fn offline(&mut self, p: usize) {
        self.phones[p].network = false;
        self.cut(p);
        self.settle();
    }

    fn online(&mut self, p: usize) {
        self.phones[p].network = true;
        self.command(p, Command::NetworkBack);
        self.settle();
    }

    /// The app restarts from what it saved, with its cookie still valid.
    fn reload(&mut self, p: usize) -> usize {
        self.reload_with(p, false)
    }

    /// The same, from a state that kept no list, names or devices, as one from before it did.
    fn reload_cold(&mut self, p: usize) -> usize {
        self.reload_with(p, true)
    }

    fn reload_with(&mut self, p: usize, cold: bool) -> usize {
        let (account, device) = (self.phones[p].account, self.phones[p].device);
        let [mut first, mut second] = self.phones[p].slots.clone();
        if cold {
            let mut device = keryx_core::mls::Device::import(first.as_deref(), second.as_deref())
                .unwrap()
                .device;
            device.set_shelf(Vec::new());
            let snapshot = device.export().unwrap();
            let bytes = Some(snapshot.bytes.to_vec());
            (first, second) = if snapshot.slot == 0 {
                (bytes, None)
            } else {
                (None, bytes)
            };
        }
        let q = self.reopen_phone(p, account, device);
        self.phones[q].slots = [first.clone(), second.clone()];
        self.input(
            q,
            Input::Loaded {
                first,
                second,
                resume: true,
                token: None,
            },
        );
        q
    }

    fn reopen_phone(&mut self, p: usize, account: Option<Ulid>, device: Option<Ulid>) -> usize {
        let q = self.phone(Auth::Cookie);
        let (previous, next) = self.phones.split_at_mut(q);
        let old = &mut previous[p];
        let new = &mut next[0];
        old.gone = true;
        old.up = false;
        new.account = account;
        new.device = device;
        new.slots = old.slots.clone();
        new.archive = std::mem::take(&mut old.archive);
        new.archive_problems = std::mem::take(&mut old.archive_problems);
        new.archive_calls = std::mem::take(&mut old.archive_calls);
        new.archive_chat_events = std::mem::take(&mut old.archive_chat_events);
        new.inbox_records = std::mem::take(&mut old.inbox_records);
        new.outbox_records = std::mem::take(&mut old.outbox_records);
        new.download_records = std::mem::take(&mut old.download_records);
        new.rules_seen = std::mem::take(&mut old.rules_seen);
        new.file_disk = std::mem::take(&mut old.file_disk);
        new.last_order = old.last_order;
        q
    }

    fn reopen_with_event_store(&mut self, p: usize, resume: bool) -> usize {
        let q = self.reopen_phone(p, self.phones[p].account, self.phones[p].device);
        self.phones[q].client = Client::with_storage(
            Auth::Cookie,
            platform(),
            StorageScope {
                hostname: "chat.example".to_string(),
                account: self.phones[q].account.unwrap(),
            },
        );
        self.input(
            q,
            Input::StartStorage {
                resume,
                token: None,
            },
        );
        q
    }

    fn take_event_commit(&mut self, p: usize) -> (u64, EventTransaction) {
        let Some(Output::EventStore { id, request }) = self.phones[p].archive_work.pop_front()
        else {
            panic!("expected an event store request")
        };
        let EventStoreRequest::Commit { transaction } = *request else {
            panic!("expected an event store commit: {request:?}")
        };
        (id, *transaction)
    }

    fn fail_rest(&mut self, p: usize, request: &str, fault: RestFault) {
        self.phones[p]
            .rest_faults
            .push((request.to_string(), fault));
    }

    // ---------------------------------------------------------------------------------------------
    // People
    // ---------------------------------------------------------------------------------------------

    /// Someone signs up and logs in, with no words yet.
    fn sign_up(&mut self, username: &str) -> usize {
        let p = self.phone(Auth::Token);
        self.command(
            p,
            Command::SignUp {
                username: username.to_string(),
                password: Secret("a long enough password".to_string()),
                display_name: None,
                captcha: None,
            },
        );
        self.settle();
        assert!(
            self.phones[p]
                .events
                .contains(&Event::NeedWords { restore: false })
        );
        p
    }

    /// Someone with new words and a device, whose self chat has started.
    fn person(&mut self, username: &str, words: &str) -> usize {
        let p = self.sign_up(username);
        self.command(
            p,
            Command::SetWords {
                words: Secret(words.to_string()),
            },
        );
        self.settle();
        let own = self.self_chat(self.account(p));
        assert!(self.ready(p, own), "{:?}", self.phones[p].events);
        p
    }

    /// A new device of an existing account, logged in, before its words.
    fn log_in(&mut self, username: &str) -> usize {
        let p = self.phone(Auth::Token);
        self.command(
            p,
            Command::LogIn {
                username: username.to_string(),
                password: Secret("a long enough password".to_string()),
                captcha: None,
            },
        );
        self.settle();
        assert!(
            self.phones[p]
                .events
                .contains(&Event::NeedWords { restore: true })
        );
        p
    }

    fn restore(&mut self, p: usize, words: &str) {
        self.command(
            p,
            Command::Restore {
                words: Secret(words.to_string()),
            },
        );
        self.settle();
    }

    fn account(&self, p: usize) -> Ulid {
        self.phones[p].client.account().unwrap()
    }

    fn device_of(&self, p: usize) -> Ulid {
        self.phones[p].client.device().unwrap().record().device
    }

    fn ready(&self, p: usize, chat: Ulid) -> bool {
        self.phones[p].events.contains(&Event::ChatReady { chat })
    }

    /// `p` starts a direct chat with `q`'s account.
    fn start(&mut self, p: usize, q: usize) -> Ulid {
        let account = self.account(q);
        self.command(p, Command::StartChat { account });
        self.settle();
        let chat = self.direct_chat(self.account(p), account).unwrap();
        assert!(
            self.phones[p]
                .events
                .contains(&Event::Started { chat, account })
        );
        assert!(self.ready(p, chat), "{:?}", self.phones[p].events);
        assert!(self.ready(q, chat), "{:?}", self.phones[q].events);
        chat
    }

    /// Sends a text, and returns its local id.
    fn say(&mut self, p: usize, chat: Ulid, text: &str) -> u64 {
        self.command(
            p,
            Command::SendText {
                mentions: Vec::new(),
                thread: None,
                topic: None,
                chat,
                text: Secret(text.to_string()),
                reply: None,
            },
        );
        let mut local = None;
        for event in &self.phones[p].events {
            if let Event::Pending { local: pending, .. } = event {
                local = Some(*pending);
            }
        }
        local.unwrap()
    }

    /// The texts `p` was shown in a chat, by sequence id, the latest event for each winning.
    fn texts(&self, p: usize, chat: Ulid) -> Vec<String> {
        let mut by_seq = BTreeMap::new();
        for event in &self.phones[p].events {
            if let Event::Message { message } = event
                && message.chat == chat
                && let Some(text) = &message.text
            {
                by_seq.insert(message.seq, text.0.clone());
            }
        }
        let mut list = Vec::new();
        for text in by_seq.into_values() {
            list.push(text);
        }
        list
    }

    fn errors(&self, p: usize) -> Vec<String> {
        let mut list = Vec::new();
        for event in &self.phones[p].events {
            if let Event::Error { code, .. } = event {
                list.push(code.clone());
            }
        }
        list
    }

    fn sent_seq(&self, p: usize, local: u64) -> Option<u64> {
        let mut found = None;
        for event in &self.phones[p].events {
            if let Event::Sent {
                local: sent, seq, ..
            } = event
                && *sent == local
            {
                found = Some(*seq);
            }
        }
        found
    }

    fn failed(&self, p: usize, local: u64) -> Option<String> {
        let mut found = None;
        for event in &self.phones[p].events {
            if let Event::Failed {
                local: failed,
                code,
                ..
            } = event
                && *failed == local
            {
                found = Some(code.clone());
            }
        }
        found
    }

    fn asked(&self, p: usize, request: &str) -> usize {
        let mut count = 0;
        for asked in &self.phones[p].asked_list {
            if asked == request {
                count += 1;
            }
        }
        count
    }

    /// Marks everything stored in this chat as seen by this account's other device, so this one
    /// never handled it.
    fn seen_elsewhere(&mut self, p: usize, chat: Ulid) {
        let me = self.account(p);
        let up_to = self.hub_chat(chat).message_list.len() as u64;
        self.position(me, Ulid::new().unwrap(), chat, up_to, false);
        self.settle();
    }

    /// Marks everything stored in this chat as seen, as a person reading it would.
    fn see_all(&mut self, p: usize, chat: Ulid) {
        let up_to_seq = self.hub_chat(chat).message_list.len() as u64;
        self.command(
            p,
            Command::Seen {
                thread: None,
                topic: None,
                chat,
                up_to_seq,
            },
        );
        self.settle();
    }

    fn sent_frames(&self, p: usize, kind: &str) -> usize {
        let mut count = 0;
        for sent in &self.phones[p].frame_list {
            if *sent == kind {
                count += 1;
            }
        }
        count
    }

    // ---------------------------------------------------------------------------------------------
    // The server's side
    // ---------------------------------------------------------------------------------------------

    fn account_index(&self, account: Ulid) -> usize {
        let mut found = None;
        for (index, item) in self.accounts.iter().enumerate() {
            if item.id == account {
                found = Some(index);
            }
        }
        found.unwrap()
    }

    fn chat_index(&self, chat: Ulid) -> Option<usize> {
        let mut found = None;
        for (index, item) in self.chats.iter().enumerate() {
            if item.id == chat {
                found = Some(index);
            }
        }
        found
    }

    fn device_index(&self, device: Ulid) -> Option<usize> {
        let mut found = None;
        for (index, item) in self.devices.iter().enumerate() {
            if item.id == device {
                found = Some(index);
            }
        }
        found
    }

    fn self_chat(&self, account: Ulid) -> Ulid {
        let mut found = None;
        for chat in &self.chats {
            if chat.chat_type == ChatType::SelfChat && chat.member_list == [account] {
                found = Some(chat.id);
            }
        }
        found.unwrap()
    }

    fn direct_chat(&self, one: Ulid, other: Ulid) -> Option<Ulid> {
        let mut found = None;
        for chat in &self.chats {
            if chat.chat_type == ChatType::Direct
                && chat.member_list.contains(&one)
                && chat.member_list.contains(&other)
            {
                found = Some(chat.id);
            }
        }
        found
    }

    fn hub_chat(&self, chat: Ulid) -> &HubChat {
        &self.chats[self.chat_index(chat).unwrap()]
    }

    fn live_devices(&self, account: Ulid) -> usize {
        let mut count = 0;
        for device in &self.devices {
            if device.account == account && device.statement.is_none() {
                count += 1;
            }
        }
        count
    }

    fn refusal(&self, p: usize) -> Option<&'static str> {
        let phone = &self.phones[p];
        let (Some(account), Some(device)) = (phone.account, phone.device) else {
            return Some("not_logged_in");
        };
        if let Some(index) = self.device_index(device)
            && self.devices[index].statement.is_some()
        {
            return Some("device_ended");
        }
        if let Some(max) = self.max_devices
            && self.live_devices(account) > max
        {
            return Some("device_limit");
        }
        None
    }

    fn new_chat(&mut self, chat_type: ChatType, member_list: Vec<Ulid>) -> Ulid {
        let chat = id();
        self.chats.push(HubChat {
            id: chat,
            chat_type,
            member_list,
            message_list: Vec::new(),
            epoch: None,
            group_info: None,
            wrap_list: Vec::new(),
            position_list: Vec::new(),
            draft_list: Vec::new(),
            profile: None,
            topics: Vec::new(),
        });
        chat
    }

    /// Hands a frame to every online device of these accounts but one.
    /// Saves something inside a call under its next number, as the server's chat task does.
    fn call_event(
        &mut self,
        chat: Ulid,
        call_seq: u64,
        kind: CallEventKind,
        device: Ulid,
        text: Option<keryx_core::protocol::CallText>,
    ) -> CallEvent {
        let now = self.now;
        let list = self.call_events.entry((chat, call_seq)).or_default();
        let event = CallEvent {
            chat,
            call_seq,
            n: list.len() as u64 + 1,
            kind,
            device,
            server_at: now,
            client_at: text.as_ref().map(|text| text.client_at),
            epoch: text.as_ref().map(|text| text.epoch),
            signature: text.as_ref().map(|text| text.signature.clone()),
            body: text.map(|text| text.body),
            outcome: None,
        };
        list.push(event.clone());
        event
    }

    fn deliver(&mut self, account_list: &[Ulid], except: Option<Ulid>, frame: &ServerFrame) {
        for p in 0..self.phones.len() {
            let phone = &self.phones[p];
            let (Some(account), Some(device)) = (phone.account, phone.device) else {
                continue;
            };
            if phone.gone || !phone.up || !account_list.contains(&account) || except == Some(device)
            {
                continue;
            }
            let ended = match self.device_index(device) {
                Some(index) => self.devices[index].statement.is_some(),
                None => false,
            };
            if ended && !matches!(frame, ServerFrame::Revoked { .. }) {
                continue;
            }
            self.push(p, frame.clone());
        }
    }

    fn push(&mut self, p: usize, frame: ServerFrame) {
        let kind = serde_json::to_value(&frame).unwrap()["type"]
            .as_str()
            .unwrap()
            .to_string();
        let phone = &mut self.phones[p];
        let mut index = 0;
        while index < phone.lost_list.len() {
            if phone.lost_list[index] == kind {
                phone.lost_list.remove(index);
                return;
            }
            index += 1;
        }
        phone.inbox.push_back(frame);
    }

    /// Stores a message under the next sequence id and pushes it to the chat's other devices.
    fn append(&mut self, mut message: MessageFrame) -> u64 {
        let index = self.chat_index(message.chat).unwrap();
        let chat = &mut self.chats[index];
        let seq = chat.message_list.len() as u64 + 1;
        message.seq = seq;
        chat.message_list.push(message.clone());
        let member_list = chat.member_list.clone();
        self.deliver(
            &member_list,
            message.device,
            &ServerFrame::Message(Box::new(message)),
        );
        seq
    }

    fn hand_welcomes(&mut self, p: usize) {
        let Some(device) = self.phones[p].device else {
            return;
        };
        if !self.phones[p].up {
            return;
        }
        let waiting: Vec<_> = self
            .welcomes
            .iter()
            .filter(|(owner, ..)| *owner == device)
            .map(|(_, id, chat, body)| ServerFrame::Welcome {
                id: *id,
                chat: *chat,
                body: Bytes(body.clone()),
            })
            .collect();
        for frame in waiting {
            self.push(p, frame);
        }
    }

    /// Ends a device with its statement, and tells everyone sharing a chat with it.
    fn end_device(&mut self, device: Ulid, statement: Vec<u8>) {
        let index = self.device_index(device).unwrap();
        self.devices[index].statement = Some(statement.clone());
        let account = self.devices[index].account;
        let mut account_list = vec![account];
        for chat in &self.chats {
            if chat.member_list.contains(&account) {
                for member in &chat.member_list {
                    if !account_list.contains(member) {
                        account_list.push(*member);
                    }
                }
            }
        }
        self.packages.retain(|(owner, _)| *owner != device);
        self.deliver(
            &account_list,
            None,
            &ServerFrame::Revoked {
                account,
                device,
                statement: Bytes(statement),
            },
        );
    }

    /// Records a request, and takes the fault waiting for it. A fault's request ending in `*`
    /// matches every request it begins. With the network down, nothing answers.
    fn take_fault(&mut self, p: usize, method: &str, path: &str) -> Option<RestFault> {
        let request = format!("{method} {path}");
        self.phones[p].asked_list.push(request.clone());
        if !self.phones[p].network {
            return Some(RestFault::Answer(0, ""));
        }
        let phone = &mut self.phones[p];
        for index in 0..phone.rest_faults.len() {
            let key = &phone.rest_faults[index].0;
            let matches = match key.strip_suffix('*') {
                Some(prefix) => request.starts_with(prefix),
                None => *key == request,
            };
            if matches {
                return Some(phone.rest_faults.remove(index).1);
            }
        }
        None
    }

    fn answer(&mut self, p: usize, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
        match self.take_fault(p, method, path) {
            Some(RestFault::Answer(0, _)) => (0, String::new()),
            Some(RestFault::Answer(status, code)) => reply_no(status, code),
            Some(RestFault::Lose) => {
                self.route(p, method, path, body);
                (0, String::new())
            }
            Some(RestFault::Unreadable) => (200, "{}".to_string()),
            None => self.route(p, method, path, body),
        }
    }

    fn file_at(&self, path: &str) -> (usize, usize) {
        let route = path.strip_prefix("/api/v1/files/").unwrap();
        let (file, n) = route.split_once("/chunks/").unwrap();
        let file = parse(file);
        let index = self.files.iter().position(|item| item.id == file).unwrap();
        (index, n.parse().unwrap())
    }

    /// A chunk goes up in order: the next one, or the last one again.
    fn store_chunk(&mut self, p: usize, path: &str, bytes: Vec<u8>) -> (u16, String) {
        let (index, n) = self.file_at(path);
        let me = self.phones[p].account;
        let item = &mut self.files[index];
        if Some(item.account) != me {
            return reply_no(403, "not_yours");
        }
        if n == item.held.len() && (n as u64) < item.chunks {
            item.held.push(bytes);
        } else if n + 1 == item.held.len() {
            item.held[n] = bytes;
        } else {
            return reply_no(409, "chunk_out_of_order");
        }
        reply_ok(json!({ "received": item.held.len(), "chunks": item.chunks, "size": item.size }))
    }

    fn put_chunk(&mut self, p: usize, path: &str, bytes: Vec<u8>) -> (u16, String) {
        match self.take_fault(p, "PUT", path) {
            Some(RestFault::Answer(0, _)) => (0, String::new()),
            Some(RestFault::Answer(status, code)) => reply_no(status, code),
            Some(RestFault::Lose) => {
                self.store_chunk(p, path, bytes);
                (0, String::new())
            }
            Some(RestFault::Unreadable) => (200, "{}".to_string()),
            None => self.store_chunk(p, path, bytes),
        }
    }

    /// A chunk comes down only once a sent message kept its file, except to its uploader.
    fn get_chunk(&mut self, p: usize, path: &str) -> (u16, Vec<u8>) {
        match self.take_fault(p, "GET", path) {
            Some(RestFault::Answer(0, _) | RestFault::Lose) => return (0, Vec::new()),
            Some(RestFault::Answer(status, code)) => {
                return (status, reply_no(status, code).1.into_bytes());
            }
            Some(RestFault::Unreadable) => return (200, b"{}".to_vec()),
            None => {}
        }
        let (index, n) = self.file_at(path);
        let item = &self.files[index];
        if item.removed || !(item.used || Some(item.account) == self.phones[p].account) {
            return (404, reply_no(404, "no_such_file").1.into_bytes());
        }
        let mut bytes = item.held[n].clone();
        if self.garble_chunks {
            bytes[0] ^= 1;
        }
        (200, bytes)
    }

    fn route(&mut self, p: usize, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
        let body: Value = match body {
            Some(text) => serde_json::from_str(text).unwrap(),
            None => Value::Null,
        };
        let me = self.phones[p].account;
        let route = path.strip_prefix("/api/v1/").unwrap();
        if let Some(search) = route.strip_prefix("accounts?search=") {
            let mut account_list = Vec::new();
            for account in &self.accounts {
                if account.username.contains(search) {
                    account_list.push(json!({"id": account.id, "username": account.username}));
                }
            }
            return reply_ok(json!({ "account_list": account_list }));
        }
        let parts: Vec<&str> = route.split('/').collect();
        match (method, parts.as_slice()) {
            ("POST", ["chats", chat, "files"]) => {
                let file = parse(body["file"].as_str().unwrap());
                if self.files.iter().any(|item| item.id == file) {
                    return reply_ok(json!({ "file": file }));
                }
                self.files.push(HubFile {
                    id: file,
                    chat: parse(chat),
                    account: me.unwrap(),
                    chunks: body["chunks"].as_u64().unwrap(),
                    size: body["size"].as_u64().unwrap(),
                    held: Vec::new(),
                    used: false,
                    removed: false,
                });
                reply_ok(json!({ "file": file }))
            }
            ("GET", ["files", file]) => {
                let file = parse(file);
                match self
                    .files
                    .iter()
                    .find(|item| item.id == file && !item.removed)
                {
                    Some(item) => reply_ok(
                        json!({ "received": item.held.len(), "chunks": item.chunks, "size": item.size }),
                    ),
                    None => reply_no(404, "no_such_file"),
                }
            }
            ("POST", ["register"]) => {
                let account = id();
                self.accounts.push(HubAccount {
                    id: account,
                    username: body["username"].as_str().unwrap().to_string(),
                    keys: None,
                });
                reply_ok(json!({ "account": account }))
            }
            ("POST", ["login"] | ["login", "token"]) => {
                let username = body["username"].as_str().unwrap();
                let mut account = None;
                for item in &self.accounts {
                    if item.username == username {
                        account = Some(item.id);
                    }
                }
                let Some(account) = account else {
                    return reply_no(401, "bad_login");
                };
                let mut device = None;
                if let Some(proof) = body["device"]["id"].as_str() {
                    let proof = parse(proof);
                    match self.device_index(proof) {
                        Some(index) if self.devices[index].statement.is_none() => {
                            device = Some(proof)
                        }
                        _ => return reply_no(403, "device_ended"),
                    }
                }
                self.phones[p].account = Some(account);
                self.phones[p].device = device;
                reply_ok(json!({"account": account, "device": device, "token": "t"}))
            }
            ("POST", ["challenge"]) => {
                let username = body["username"].as_str().unwrap();
                let Some(account) = self.accounts.iter().find(|item| item.username == username)
                else {
                    return reply_no(404, "no_such_account");
                };
                reply_ok(json!({ "challenge": Bytes(vec![7; 32]), "account": account.id }))
            }
            ("GET", ["accounts", account]) => {
                let index = self.account_index(parse(account));
                let account = &self.accounts[index];
                let mut info = json!({"id": account.id, "username": account.username});
                if let Some(keys) = &account.keys {
                    info["master_public"] = json!(keys.master_public);
                    info["account_public"] = json!(keys.account_public);
                    info["account_stamp"] = json!(keys.account_stamp);
                }
                reply_ok(info)
            }
            // No profile is ever saved here: profiles are driven against the real server.
            ("GET", ["accounts", account, "profile"]) => {
                let index = self.account_index(parse(account));
                let account = &self.accounts[index];
                reply_ok(json!({"account": account.id, "username": account.username, "version": 0}))
            }
            ("PUT", ["account", "keys"]) => {
                let me = me.unwrap();
                let index = self.account_index(me);
                if self.accounts[index].keys.is_some() {
                    return reply_no(409, "keys_set");
                }
                self.accounts[index].keys = Some(serde_json::from_value(body).unwrap());
                let chat = self.new_chat(ChatType::SelfChat, vec![me]);
                reply_ok(json!({ "self_chat": chat }))
            }
            ("POST", ["devices", "id"]) => {
                let device = id();
                self.issued.push((me.unwrap(), device));
                reply_ok(json!({ "device": device }))
            }
            ("POST", ["devices"]) => self.register(p, &body),
            ("GET", ["devices"]) => {
                let mut device_list = Vec::new();
                for device in &self.devices {
                    if Some(device.account) == me {
                        device_list.push(json!({
                            "id": device.id, "platform": 1, "os": "android", "os_version": "15",
                            "first_ip": "127.0.0.1", "last_ip": "127.0.0.1", "created_at": NOW,
                            "last_active_at": NOW, "log_list": [],
                        }));
                    }
                }
                reply_ok(json!({ "device_list": device_list }))
            }
            ("POST", ["devices", device, "terminate" | "logout"]) => {
                let signature: Bytes = serde_json::from_value(body["signature"].clone()).unwrap();
                self.end_device(parse(device), signature.0);
                reply_ok(json!({}))
            }
            ("POST", ["key_packages"]) => {
                let Some(device) = self.phones[p].device else {
                    return reply_no(403, "no_device");
                };
                let body_list: Vec<Bytes> =
                    serde_json::from_value(body["body_list"].clone()).unwrap();
                for package in body_list {
                    self.packages.push((device, package.0));
                }
                let mut count = 0;
                for (owner, _) in &self.packages {
                    if *owner == device {
                        count += 1;
                    }
                }
                reply_ok(json!({ "count": count }))
            }
            ("POST", ["accounts", account, "key_packages", "claim"]) => {
                let account = parse(account);
                let mut device_list = Vec::new();
                for device in &self.devices {
                    if device.account == account && device.statement.is_none() {
                        device_list.push(device.id);
                    }
                }
                let mut key_package_list = Vec::new();
                for device in device_list {
                    let mut found = None;
                    for (index, (owner, _)) in self.packages.iter().enumerate() {
                        if *owner == device && found.is_none() {
                            found = Some(index);
                        }
                    }
                    if let Some(index) = found {
                        let (_, package) = self.packages.remove(index);
                        key_package_list.push(json!({"device": device, "body": Bytes(package)}));
                    }
                }
                if key_package_list.is_empty() {
                    return reply_no(404, "no_key_packages");
                }
                reply_ok(json!({ "key_package_list": key_package_list }))
            }
            ("POST", ["chats"]) => {
                let me = me.unwrap();
                let other = parse(body["account"].as_str().unwrap());
                if other == me {
                    return reply_ok(json!({"chat": self.self_chat(me), "created": false}));
                }
                match self.direct_chat(me, other) {
                    Some(chat) => reply_ok(json!({"chat": chat, "created": false})),
                    None if self.atomic_direct_attempts.is_some() => {
                        reply_no(404, "direct_missing")
                    }
                    None => {
                        let chat = self.new_chat(ChatType::Direct, vec![me, other]);
                        reply_ok(json!({"chat": chat, "created": true}))
                    }
                }
            }
            ("GET", ["chats", chat, what]) => {
                let Some(index) = self.chat_index(parse(chat)) else {
                    return reply_no(404, "no_such_chat");
                };
                let chat = &self.chats[index];
                if !chat.member_list.contains(&me.unwrap()) {
                    return reply_no(404, "not_member");
                }
                match *what {
                    "group_info" => match &chat.group_info {
                        Some((epoch, group_info)) => reply_ok(
                            json!({"epoch": epoch, "group_info": Bytes(group_info.clone())}),
                        ),
                        None => reply_no(404, "no_group_info"),
                    },
                    "devices" => {
                        let mut device_list = Vec::new();
                        for device in &self.devices {
                            if !chat.member_list.contains(&device.account) {
                                continue;
                            }
                            let keys = self.accounts[self.account_index(device.account)]
                                .keys
                                .as_ref()
                                .unwrap();
                            let mut item = json!({
                                "account": device.account, "device": device.id,
                                "public_key": Bytes(device.public.clone()),
                                "stamp": Bytes(device.stamp.clone()),
                                "master_public": keys.master_public,
                            });
                            if let Some(statement) = &device.statement {
                                item["statement"] = json!(Bytes(statement.clone()));
                            }
                            device_list.push(item);
                        }
                        reply_ok(json!({ "device_list": device_list }))
                    }
                    "wraps" => reply_ok(json!({ "wrap_list": chat.wrap_list })),
                    _ => panic!("No such route: {method} {path}"),
                }
            }
            ("GET", ["chats", chat, "calls", call_seq, "events"]) => {
                let key = (parse(chat), call_seq.parse::<u64>().unwrap());
                let event_list = self.call_events.get(&key).cloned().unwrap_or_default();
                reply_ok(json!({ "event_list": event_list }))
            }
            ("GET", ["public", "features"]) => {
                reply_ok(json!({"registration": true, "captcha": false}))
            }
            _ => panic!("No such route: {method} {path}"),
        }
    }

    fn register(&mut self, p: usize, body: &Value) -> (u16, String) {
        let me = self.phones[p].account.unwrap();
        if self.phones[p].device.is_some() {
            return reply_no(409, "has_device");
        }
        let device = parse(body["device"].as_str().unwrap());
        let mut issued = None;
        for (index, (account, id)) in self.issued.iter().enumerate() {
            if *account == me && *id == device {
                issued = Some(index);
            }
        }
        let Some(index) = issued else {
            return reply_no(409, "unknown_device_id");
        };
        if let Some(max) = self.max_devices
            && self.live_devices(me) >= max
        {
            return reply_no(403, "device_limit");
        }
        self.issued.remove(index);
        let public: Bytes = serde_json::from_value(body["public_key"].clone()).unwrap();
        let stamp: Bytes = serde_json::from_value(body["stamp"].clone()).unwrap();
        self.devices.push(HubDevice {
            id: device,
            account: me,
            public: public.0,
            stamp: stamp.0.clone(),
            statement: None,
        });
        self.phones[p].device = Some(device);
        let chat = self.self_chat(me);
        self.append(MessageFrame {
            hidden: false,
            thread_seq: None,
            topic: None,
            chat,
            seq: 0,
            device: Some(device),
            kind: Some(Kind::DeviceNotice),
            content_kind: None,
            encrypted: Some(false),
            epoch: None,
            pointer_seq: None,
            client_sent_at: Some(self.now),
            server_saved_at: Some(self.now),
            body: Some(Bytes(Vec::new())),
            signature: Some(stamp),
        });
        reply_ok(json!({ "device": device }))
    }

    fn receive(&mut self, p: usize, frame: ClientFrame) {
        let kind = kind_of(&frame);
        let mut fault = None;
        let phone = &mut self.phones[p];
        for index in 0..phone.frame_faults.len() {
            if phone.frame_faults[index].0 == kind {
                fault = Some(phone.frame_faults.remove(index).1);
                break;
            }
        }
        let answer = match fault {
            Some(Fault::Drop) => return,
            Some(Fault::Refuse(code)) => Some(refused(reference_of(&frame), code)),
            Some(Fault::Lose) => {
                self.phones[p].frame_list.push(kind);
                self.handle(p, frame);
                None
            }
            None => {
                self.phones[p].frame_list.push(kind);
                self.handle(p, frame)
            }
        };
        if let Some(answer) = answer {
            self.push(p, answer);
        }
    }

    fn handle(&mut self, p: usize, frame: ClientFrame) -> Option<ServerFrame> {
        let me = self.phones[p].account.unwrap();
        let device = self.phones[p].device.unwrap();
        match frame {
            ClientFrame::CreateDirect { reference, direct }
                if self.atomic_direct_attempts.is_some() =>
            {
                let peer = direct.account.unwrap();
                let initial = direct.initial.as_ref().unwrap();
                let candidate = initial.chat;
                let existing = self.direct_chat(me, peer);
                if existing.is_none() {
                    let temporary = self.new_chat(ChatType::Direct, vec![me, peer]);
                    let index = self.chat_index(temporary).unwrap();
                    let group = &mut self.chats[index];
                    group.id = candidate;
                    group.epoch = Some(1);
                    group.group_info = Some((1, initial.group_info.0.clone()));
                }
                self.atomic_direct_attempts.as_mut().unwrap().push(*direct);
                Some(ServerFrame::DirectCreated {
                    reference,
                    chat: existing.unwrap_or(candidate),
                    created: existing.is_none(),
                })
            }
            ClientFrame::CreateGroup { reference, group } => {
                self.group_attempts.push(*group);
                Some(ServerFrame::Done { reference })
            }
            ClientFrame::CreateTopic { reference, topic } => {
                self.topic_attempts.push(*topic);
                Some(ServerFrame::Done { reference })
            }
            ClientFrame::Send(send) => Some(self.send(me, device, *send)),
            ClientFrame::Seen {
                reference,
                chat,
                up_to_seq,
                ..
            } => Some(self.position(me, reference, chat, up_to_seq, false)),
            ClientFrame::Received {
                reference,
                chat,
                up_to_seq,
                ..
            } => Some(self.position(me, reference, chat, up_to_seq, true)),
            ClientFrame::Times {
                reference,
                chat,
                seq,
                ..
            } => Some(ServerFrame::Times {
                reference,
                chat,
                seq,
                member_list: Vec::new(),
                more: false,
            }),
            ClientFrame::Draft {
                reference,
                chat,
                draft,
            } => {
                let index = self.chat_index(chat).unwrap();
                let hub = &mut self.chats[index];
                hub.draft_list.retain(|(account, _)| *account != me);
                let kept = draft.map(|draft| DraftItem {
                    epoch: draft.epoch,
                    body: draft.body,
                    saved_at: 1,
                });
                if let Some(kept) = &kept {
                    hub.draft_list.push((me, kept.clone()));
                }
                self.deliver(
                    &[me],
                    Some(device),
                    &ServerFrame::Draft { chat, draft: kept },
                );
                Some(ServerFrame::Done { reference })
            }
            // The server's tests drive the complete profile, folder, presence and settings APIs.
            ClientFrame::FolderId { reference } => Some(ServerFrame::FolderId {
                reference,
                folder: id(),
            }),
            ClientFrame::ProfileKeys { reference, .. }
            | ClientFrame::ChatFolders { reference, .. }
            | ClientFrame::PresenceOf { reference, .. } => Some(ServerFrame::Done { reference }),
            ClientFrame::Kv { reference, version } => {
                let (current, items) = self.settings.entry(me).or_default();
                Some(ServerFrame::Kv {
                    reference: Some(reference),
                    version: *current,
                    kv_list: (version != Some(*current)).then(|| items.clone()),
                    from: None,
                    set: None,
                    remove: None,
                })
            }
            ClientFrame::KvSet { reference, change } => {
                let (version, items) = self.settings.entry(me).or_default();
                assert_eq!(change.version, *version, "outdated settings write");
                items.retain(|item| {
                    !change.remove.contains(&item.key)
                        && !change.set.iter().any(|new| new.key == item.key)
                });
                items.extend(change.set);
                *version += 1;
                Some(ServerFrame::Kv {
                    reference: Some(reference),
                    version: *version,
                    kv_list: None,
                    from: None,
                    set: None,
                    remove: None,
                })
            }
            ClientFrame::Presence { .. } => None,
            ClientFrame::WelcomeReceived { welcome } => {
                self.welcomes
                    .retain(|(owner, id, ..)| *owner != device || *id != welcome);
                None
            }
            ClientFrame::Typing { chat, on, .. } => {
                let member_list = self.hub_chat(chat).member_list.clone();
                self.deliver(
                    &member_list,
                    Some(device),
                    &ServerFrame::Typing {
                        thread_seq: None,
                        topic: None,
                        chat,
                        account: me,
                        on,
                    },
                );
                None
            }
            ClientFrame::CallEvent {
                reference,
                chat,
                call_seq,
                kind,
                sealed: _,
            } => {
                let event = self.call_event(chat, call_seq, kind, device, None);
                let member_list = self.hub_chat(chat).member_list.clone();
                self.deliver(
                    &member_list,
                    Some(device),
                    &ServerFrame::CallEvent(Box::new(event)),
                );
                Some(ServerFrame::Done { reference })
            }
            ClientFrame::Sync {
                reference,
                since,
                after,
                chat,
            } => {
                let from = since.map_or(0, |since| since - 1000);
                let wanted = |position: SyncPosition| match after {
                    Some(after) => position > after,
                    None => position.at >= from,
                };
                let mut rows: Vec<(SyncPosition, Result<MessageFrame, CallEvent>)> = Vec::new();
                for hub_chat in &self.chats {
                    if !hub_chat.member_list.contains(&me)
                        || chat.is_some_and(|only| only != hub_chat.id)
                    {
                        continue;
                    }
                    for message in &hub_chat.message_list {
                        let position = message_position(message);
                        if wanted(position) {
                            rows.push((position, Ok(message.clone())));
                        }
                    }
                    for ((call_chat, _), event_list) in &self.call_events {
                        if *call_chat != hub_chat.id {
                            continue;
                        }
                        for event in event_list {
                            let position = call_position(event);
                            if wanted(position) {
                                rows.push((position, Err(event.clone())));
                            }
                        }
                    }
                }
                rows.sort_by_key(|(position, _)| *position);
                let more = rows.len() > SYNC_PAGE;
                rows.truncate(SYNC_PAGE);
                let mut message_list = Vec::new();
                let mut call_list = Vec::new();
                for (_, row) in rows {
                    match row {
                        Ok(message) => message_list.push(message),
                        Err(event) => call_list.push(event),
                    }
                }
                Some(ServerFrame::Chats {
                    asked_list: Vec::new(),
                    chat_event_list: Vec::new(),
                    invitation_list: Vec::new(),
                    reference,
                    chat_list: match after {
                        Some(_) => Vec::new(),
                        None => self.chat_list(me),
                    },
                    message_list,
                    call_list,
                    more,
                    chat_folders: None,
                })
            }
            ClientFrame::MessageRange {
                reference,
                chat,
                first_seq,
                last_seq,
            } => {
                let hub_chat = self.hub_chat(chat);
                assert!(hub_chat.member_list.contains(&me));
                let mut message_list: Vec<_> = hub_chat
                    .message_list
                    .iter()
                    .filter(|row| (first_seq..=last_seq).contains(&row.seq))
                    .take(SYNC_PAGE + 1)
                    .cloned()
                    .collect();
                let more = message_list.len() > SYNC_PAGE;
                message_list.truncate(SYNC_PAGE);
                Some(ServerFrame::MessageRange {
                    reference,
                    chat,
                    message_list,
                    more,
                })
            }
            ClientFrame::GroupInfo {
                reference,
                chat,
                epoch,
                body,
                ..
            } => {
                let index = self.chat_index(chat).unwrap();
                let chat = &mut self.chats[index];
                Some(match chat.epoch {
                    None if epoch == 0 => {
                        chat.epoch = Some(0);
                        chat.group_info = Some((0, body.0));
                        ServerFrame::Done { reference }
                    }
                    // The same upload again, after its answer was lost.
                    Some(0)
                        if epoch == 0
                            && matches!(&chat.group_info, Some((_, info)) if *info == body.0) =>
                    {
                        ServerFrame::Done { reference }
                    }
                    Some(_) if epoch == 0 => refused(reference, "chat_started"),
                    Some(current) if current == epoch => {
                        chat.group_info = Some((epoch, body.0));
                        ServerFrame::Done { reference }
                    }
                    _ => refused(reference, "stale_epoch"),
                })
            }
            ClientFrame::Ping { reference } => Some(ServerFrame::Done { reference }),
            ClientFrame::Wraps {
                reference,
                chat,
                epoch,
                wrap_list,
            } => {
                let index = self.chat_index(chat).unwrap();
                for wrap in wrap_list {
                    self.put_wrap(index, epoch, wrap.account, wrap.wrapped.0);
                }
                Some(ServerFrame::Done { reference })
            }
            ClientFrame::ChatProfile {
                reference,
                chat,
                profile,
            } => {
                let index = self.chat_index(chat).unwrap();
                let kept = self.chats[index].profile.as_mut().unwrap();
                kept.sealed = profile.sealed;
                kept.signature = profile.signature;
                kept.device = device;
                kept.version += 1;
                Some(ServerFrame::Done { reference })
            }
            ClientFrame::TopicProfile {
                reference,
                chat,
                topic,
                profile,
            } => {
                let index = self.chat_index(chat).unwrap();
                let item = self.chats[index]
                    .topics
                    .iter_mut()
                    .find(|item| item.topic == topic)
                    .unwrap();
                let version = item.profile.as_ref().map_or(1, |old| old.version + 1);
                item.profile = Some(TopicProfileItem {
                    sealed: profile.sealed,
                    signature: profile.signature,
                    device,
                    version,
                });
                Some(ServerFrame::Done { reference })
            }
            // These operations are driven by the server's tests.
            ClientFrame::CreateDirect { .. }
            | ClientFrame::ScriptClaim { .. }
            | ClientFrame::ScriptClaimStatus { .. }
            | ClientFrame::OwnershipOfferStatus { .. }
            | ClientFrame::OwnershipOfferAnswer { .. }
            | ClientFrame::ChatRemovePair { .. }
            | ClientFrame::ChatRemove { .. }
            | ClientFrame::Leave { .. }
            | ClientFrame::ChatRole { .. }
            | ClientFrame::JoinRequest { .. }
            | ClientFrame::JoinCancel { .. }
            | ClientFrame::JoinDecline { .. }
            | ClientFrame::Invite { .. }
            | ClientFrame::InviteAnswer { .. }
            | ClientFrame::Members { .. }
            | ClientFrame::Topics { .. }
            | ClientFrame::ChatOptions { .. }
            | ClientFrame::Findable { .. }
            | ClientFrame::TopicOptions { .. }
            | ClientFrame::TopicRole { .. } => Some(refused(reference_of(&frame), "unknown_frame")),
        }
    }

    fn put_wrap(&mut self, index: usize, epoch: u64, account: Ulid, wrapped: Vec<u8>) {
        let chat = &mut self.chats[index];
        chat.wrap_list
            .retain(|wrap| !(wrap.epoch == epoch && wrap.account == account));
        chat.wrap_list.push(WrapEntry {
            epoch,
            account,
            wrapped: Bytes(wrapped),
        });
    }

    fn send(&mut self, me: Ulid, device: Ulid, send: SendFrame) -> ServerFrame {
        let reference = send.reference;
        let Some(index) = self.chat_index(send.chat) else {
            return refused(reference, "not_member");
        };
        if !self.chats[index].member_list.contains(&me) {
            return refused(reference, "not_member");
        }
        if send.kind == Kind::Commit {
            match (self.chats[index].epoch, send.epoch) {
                (Some(current), Some(epoch)) if epoch == current + 1 => {}
                _ => return refused(reference, "commit_lost"),
            }
            for welcome in &send.welcome_list {
                let live = match self.device_index(welcome.device) {
                    Some(at) => self.devices[at].statement.is_none(),
                    None => false,
                };
                if !live {
                    return refused(reference, "no_such_device");
                }
            }
            let epoch = send.epoch.unwrap();
            self.chats[index].epoch = Some(epoch);
            self.chats[index].group_info = Some((epoch, send.group_info.clone().unwrap().0));
            for wrap in &send.wrap_list {
                let mut wrapped = wrap.wrapped.0.clone();
                if self.garble_wraps_for == Some(wrap.account) {
                    wrapped = vec![9; wrapped.len()];
                }
                self.put_wrap(index, epoch, wrap.account, wrapped);
            }
        }
        if send.kind == Kind::Delete
            && let Some(target) = send.pointer_seq
        {
            let now = self.now;
            let chat = &mut self.chats[index];
            for message in &mut chat.message_list {
                if message.seq == target
                    || (message.kind == Some(Kind::Edit) && message.pointer_seq == Some(target))
                {
                    *message = wiped(message.chat, message.seq, now);
                }
            }
        }
        for item in &mut self.files {
            if item.chat == send.chat && send.persist.contains(&item.id) {
                item.used = true;
            }
            if item.chat == send.chat && send.remove.contains(&item.id) {
                item.removed = true;
            }
        }
        let seq = self.append(MessageFrame {
            hidden: false,
            thread_seq: None,
            topic: None,
            chat: send.chat,
            seq: 0,
            device: Some(device),
            kind: Some(send.kind),
            content_kind: send.content_kind,
            encrypted: Some(send.encrypted),
            epoch: send.epoch,
            pointer_seq: send.pointer_seq,
            client_sent_at: Some(send.client_sent_at),
            server_saved_at: Some(self.now),
            body: Some(send.body),
            signature: Some(send.signature),
        });
        let mut handed = Vec::new();
        for welcome in send.welcome_list {
            let mut body = welcome.body.0;
            if self.garble_welcomes {
                body = vec![9; body.len()];
            }
            self.welcomes
                .push((welcome.device, Ulid::new().unwrap(), send.chat, body));
            handed.push(welcome.device);
        }
        for q in 0..self.phones.len() {
            if let Some(device) = self.phones[q].device
                && handed.contains(&device)
            {
                self.hand_welcomes(q);
            }
        }
        ServerFrame::Sent {
            reference,
            seq,
            server_saved_at: self.now,
        }
    }

    fn position(
        &mut self,
        me: Ulid,
        reference: Ulid,
        chat: Ulid,
        up_to: u64,
        received: bool,
    ) -> ServerFrame {
        let index = self.chat_index(chat).unwrap();
        let hub_chat = &mut self.chats[index];
        if up_to > hub_chat.message_list.len() as u64 {
            return refused(
                reference,
                if received { "bad_received" } else { "bad_seen" },
            );
        }
        let mut found = None;
        for (at, mark) in hub_chat.position_list.iter().enumerate() {
            if mark.account == me {
                found = Some(at);
            }
        }
        let at = match found {
            Some(at) => at,
            None => {
                hub_chat.position_list.push(MarkItem {
                    account: me,
                    received_seq: 0,
                    seen_seq: Some(0),
                });
                hub_chat.position_list.len() - 1
            }
        };
        let mark = &mut hub_chat.position_list[at];
        let rose = if received {
            let rose = up_to > mark.received_seq;
            mark.received_seq = mark.received_seq.max(up_to);
            rose
        } else {
            let rose = up_to > mark.seen_seq.unwrap_or(0);
            mark.seen_seq = Some(mark.seen_seq.unwrap_or(0).max(up_to));
            rose
        };
        let mark = mark.clone();
        if rose {
            let mut others = hub_chat.member_list.clone();
            others.retain(|account| *account != me);
            self.deliver(&others, None, &ServerFrame::Marks { chat, mark });
        }
        ServerFrame::Done { reference }
    }

    fn chat_list(&self, me: Ulid) -> Vec<ChatItem> {
        let mut chat_list = Vec::new();
        for chat in &self.chats {
            if !chat.member_list.contains(&me) {
                continue;
            }
            let mut last_content = None;
            for message in &chat.message_list {
                if matches!(message.kind, Some(Kind::Content | Kind::DeviceNotice)) {
                    last_content = Some(Box::new(message.clone()));
                }
            }
            let mut mark_list = Vec::new();
            for member in &chat.member_list {
                if *member == me {
                    continue;
                }
                let mut mark = MarkItem {
                    account: *member,
                    received_seq: 0,
                    seen_seq: Some(0),
                };
                for item in &chat.position_list {
                    if item.account == *member {
                        mark = item.clone();
                    }
                }
                mark_list.push(mark);
            }
            // As the real server does: this member's own seen position, 0 before any `seen`.
            let mut seen_seq = 0;
            for item in &chat.position_list {
                if item.account == me {
                    seen_seq = item.seen_seq.unwrap_or(0);
                }
            }
            chat_list.push(ChatItem {
                username: None,
                chat: chat.id,
                chat_type: chat.chat_type,
                role: None,
                topics_on: !chat.topics.is_empty(),
                topic_list: chat.topics.iter().map(|item| item.topic).collect(),
                topic_setting_list: chat.topics.clone(),
                place_seen_list: Vec::new(),
                profile: chat.profile.clone(),
                options: None,
                findable: None,
                member_count: None,
                request_count: None,
                last_seq: Some(chat.message_list.len() as u64),
                last_kind: None,
                last_at: None,
                last_content_seq: None,
                epoch: if self.hide_epoch { None } else { chat.epoch },
                last_content,
                mark_list,
                seen_seq: Some(seen_seq),
                draft: chat
                    .draft_list
                    .iter()
                    .find(|(account, _)| *account == me)
                    .map(|(_, draft)| draft.clone()),
                profile_key_list: Vec::new(),
            });
        }
        chat_list
    }
}

fn pair() -> (World, usize, usize, Ulid) {
    let mut world = World::new();
    let omid = world.person("omid", OMID_WORDS);
    let mina = world.person("mina", MINA_WORDS);
    let chat = world.start(omid, mina);
    // A reload pages the self chat's new-device notice until it is seen. Seeing it here keeps
    // the tests about the chat they are on.
    for phone in [omid, mina] {
        world.see_all(phone, world.self_chat(world.account(phone)));
    }
    (world, omid, mina, chat)
}

fn tell(world: &mut World, phone: usize, chat: Ulid, text: &str) -> u64 {
    let local = world.say(phone, chat, text);
    world.settle();
    local
}

fn error_count(world: &World, phone: usize, code: &str) -> usize {
    let mut count = 0;
    for error in world.errors(phone) {
        if error == code {
            count += 1;
        }
    }
    count
}

fn shown_times(world: &World, phone: usize, chat: Ulid, seq: u64) -> usize {
    let mut count = 0;
    for event in &world.phones[phone].events {
        if let Event::Message { message } = event
            && message.chat == chat
            && message.seq == seq
        {
            count += 1;
        }
    }
    count
}

fn has_notice(world: &World, phone: usize, problem: Option<Problem>) -> bool {
    for event in &world.phones[phone].events {
        if let Event::Notice { problem: found, .. } = event
            && *found == problem
        {
            return true;
        }
    }
    false
}

fn has_limit(world: &World, phone: usize) -> bool {
    for event in &world.phones[phone].events {
        if matches!(event, Event::DeviceLimit { .. }) {
            return true;
        }
    }
    false
}

fn has_login(world: &World, phone: usize) -> bool {
    world.phones[phone]
        .events
        .iter()
        .any(|event| matches!(event, Event::NeedLogin { .. }))
}

#[test]
fn messages_missed_while_away_are_fetched_on_reconnect_and_a_reload_syncs_from_its_last_kept_row() {
    let (mut world, omid, mina, chat) = pair();
    world.offline(mina);
    tell(&mut world, omid, chat, "one");
    tell(&mut world, omid, chat, "two");
    assert!(world.texts(mina, chat).is_empty());
    world.online(mina);
    assert_eq!(
        world.texts(mina, chat),
        vec!["one".to_string(), "two".to_string()]
    );
    let mut received = None;
    for mark in &world.hub_chat(chat).position_list {
        if mark.account == world.account(mina) {
            received = Some(mark.received_seq);
        }
    }
    // After the commit that added Mina, the two texts are 2 and 3.
    assert_eq!(received, Some(3));

    world.offline(mina);
    world.advance(2 * SECOND);
    tell(&mut world, omid, chat, "three");
    // A reload shows the saved preview and opens only newly processed rows from sync.
    let restarted = world.reload(mina);
    world.settle();
    assert_eq!(world.texts(restarted, chat), vec!["two", "three"]);

    world.offline(restarted);
    world.advance(2 * SECOND);
    tell(&mut world, omid, chat, "four");
    let again = world.reload(restarted);
    world.settle();
    // Only the second before "three" comes again. Nothing older is shown until the chat is opened,
    // from the archive.
    assert_eq!(world.texts(again, chat), vec!["three", "four"]);
    world.command(again, Command::OpenChat { chat });
    world.settle();
    assert_eq!(
        world.texts(again, chat),
        vec!["one", "two", "three", "four"]
    );
}

#[test]
fn an_unanswered_send_is_matched_by_its_signature_and_resent_only_when_it_is_absent() {
    let (mut world, omid, mina, chat) = pair();
    world.phones[omid].frame_faults.push(("send", Fault::Lose));
    let kept = world.say(omid, chat, "kept");
    world.settle();
    assert!(world.sent_seq(omid, kept).is_none());
    world.cut(omid);
    world.advance(2 * SECOND);
    assert!(world.sent_seq(omid, kept).is_some());
    assert_eq!(world.texts(mina, chat), vec!["kept".to_string()]);

    world.phones[omid].frame_faults.push(("send", Fault::Drop));
    let dropped = world.say(omid, chat, "dropped");
    world.settle();
    assert!(world.sent_seq(omid, dropped).is_none());
    world.cut(omid);
    world.advance(2 * SECOND);
    assert!(world.sent_seq(omid, dropped).is_some());
    assert_eq!(
        world.texts(mina, chat),
        vec!["kept".to_string(), "dropped".to_string()]
    );
}

#[test]
fn background_requests_retry_and_one_the_person_starts_fails_at_once() {
    let (mut world, omid, _, _) = pair();
    world.fail_rest(
        omid,
        "POST /api/v1/key_packages",
        RestFault::Answer(503, "unavailable"),
    );
    world.cut(omid);
    world.advance(2 * SECOND);
    let tried = world.asked(omid, "POST /api/v1/key_packages");
    assert!(tried >= 1);
    assert_eq!(error_count(&world, omid, "offline"), 0);
    world.advance(2 * SECOND);
    assert!(world.asked(omid, "POST /api/v1/key_packages") > tried);

    world.offline(omid);
    world.command(
        omid,
        Command::Search {
            text: "mina".to_string(),
        },
    );
    world.settle();
    assert!(error_count(&world, omid, "offline") >= 1);
}

#[test]
fn the_words_keys_stay_until_the_chat_has_been_restored() {
    let (mut world, omid, _mina, chat) = pair();
    tell(&mut world, omid, chat, "history");
    let second = world.log_in("omid");
    world.fail_rest(
        second,
        &format!("GET /api/v1/chats/{chat}/wraps"),
        RestFault::Answer(503, "unavailable"),
    );
    world.restore(second, OMID_WORDS);
    assert!(world.texts(second, chat).is_empty());
    world.advance(2 * SECOND);
    assert_eq!(world.texts(second, chat), vec!["history".to_string()]);
}

#[test]
fn what_needs_the_socket_is_kept_and_typing_is_not() {
    let (mut world, omid, mina, chat) = pair();
    tell(&mut world, omid, chat, "there");
    world.offline(mina);
    let (seen, syncs) = (
        world.sent_frames(mina, "seen"),
        world.sent_frames(mina, "sync"),
    );
    world.command(
        mina,
        Command::Seen {
            thread: None,
            topic: None,
            chat,
            up_to_seq: 1,
        },
    );
    world.command(
        mina,
        Command::Typing {
            thread: None,
            topic: None,
            chat,
            on: true,
        },
    );
    world.settle();
    assert_eq!(world.sent_frames(mina, "seen"), seen);
    assert_eq!(world.sent_frames(mina, "typing"), 0);
    // Opening a chat reads the archive, so it needs no socket.
    world.phones[mina].events.clear();
    world.command(mina, Command::OpenChat { chat });
    world.settle();
    assert_eq!(world.texts(mina, chat), vec!["there"]);
    assert_eq!(world.sent_frames(mina, "sync"), syncs);
    world.online(mina);
    assert_eq!(world.sent_frames(mina, "seen"), seen + 1);
    // One `sync` for every chat.
    assert_eq!(world.sent_frames(mina, "sync"), syncs + 1);
    assert_eq!(world.sent_frames(mina, "typing"), 0);

    // A key change carries its group info, so nothing else goes up for it.
    world.advance(8 * DAY);
    let uploads = world.sent_frames(omid, "group_info");
    tell(&mut world, omid, chat, "rotated");
    assert_eq!(world.sent_frames(omid, "group_info"), uploads);
    let hub = world.hub_chat(chat);
    assert_eq!(hub.group_info.as_ref().map(|(epoch, _)| *epoch), hub.epoch);
}

#[test]
fn a_draft_is_sealed_sent_and_comes_back_in_the_list_but_is_not_kept_offline() {
    let (mut world, omid, mina, chat) = pair();
    tell(&mut world, omid, chat, "there");
    let draft = |text: &str| Command::Draft {
        chat,
        draft: Some(Draft {
            text: Secret(text.to_string()),
            reply: Some(1),
            edit: None,
        }),
    };
    world.command(mina, draft("half"));
    world.settle();
    assert_eq!(world.sent_frames(mina, "draft"), 1);
    let held = &world.hub_chat(chat).draft_list;
    assert_eq!(held.len(), 1);
    assert!(!held[0].1.body.0.windows(4).any(|part| part == b"half"));
    // The list brings it back, opened.
    world.phones[mina].events.clear();
    world.command(mina, Command::ChatList);
    world.settle();
    let shown = world.phones[mina]
        .events
        .iter()
        .find_map(|event| match event {
            Event::Draft { draft, .. } => draft
                .as_ref()
                .map(|draft| (draft.text.0.clone(), draft.reply)),
            _ => None,
        });
    assert_eq!(shown, Some(("half".to_string(), Some(1))));
    // Clearing sends none.
    world.command(mina, Command::Draft { chat, draft: None });
    world.settle();
    assert!(world.hub_chat(chat).draft_list.is_empty());
    // Offline, nothing waits to be sent.
    world.offline(mina);
    world.command(mina, draft("later"));
    world.settle();
    world.online(mina);
    assert_eq!(world.sent_frames(mina, "draft"), 2);
}

#[test]
fn a_start_whose_group_info_answer_was_lost_sends_it_again_and_carries_on() {
    let mut world = World::new();
    let omid = world.person("omid", OMID_WORDS);
    let mina = world.person("mina", MINA_WORDS);
    world.phones[omid]
        .frame_faults
        .push(("group_info", Fault::Lose));
    let account = world.account(mina);
    world.command(omid, Command::StartChat { account });
    world.settle();
    let chat = world.direct_chat(world.account(omid), account).unwrap();
    assert!(!world.ready(mina, chat));
    let uploads = world.sent_frames(omid, "group_info");
    world.cut(omid);
    world.advance(2 * SECOND);
    assert_eq!(world.sent_frames(omid, "group_info"), uploads + 1);
    assert!(world.ready(omid, chat), "{:?}", world.errors(omid));
    assert!(world.ready(mina, chat), "{:?}", world.errors(mina));
    assert!(world.errors(omid).is_empty(), "{:?}", world.errors(omid));
    tell(&mut world, omid, chat, "started");
    assert_eq!(world.texts(mina, chat), vec!["started"]);
}

#[test]
fn a_message_that_cannot_be_shown_still_appears_with_its_problem() {
    let (mut world, omid, mina, chat) = pair();
    world.offline(mina);
    let signed = tell(&mut world, omid, chat, "signed");
    let broken = tell(&mut world, omid, chat, "broken");
    let signed_seq = world.sent_seq(omid, signed).unwrap();
    let broken_seq = world.sent_seq(omid, broken).unwrap();
    let index = world.chat_index(chat).unwrap();
    for message in &mut world.chats[index].message_list {
        if message.seq == signed_seq
            && let Some(signature) = &mut message.signature
        {
            signature.0[0] ^= 1;
        }
        if message.seq == broken_seq {
            message.signature = None;
        }
    }
    world.append(MessageFrame {
        hidden: false,
        thread_seq: None,
        topic: None,
        chat,
        seq: 0,
        device: Some(Ulid::from_bytes([9; 16])),
        kind: Some(Kind::Content),
        content_kind: Some(ContentKind::Text),
        encrypted: Some(true),
        epoch: Some(0),
        pointer_seq: None,
        client_sent_at: Some(world.now),
        server_saved_at: Some(world.now),
        body: Some(Bytes(vec![1, 2, 3])),
        signature: Some(Bytes(vec![4; 64])),
    });
    world.online(mina);
    let mut found = Vec::new();
    for event in &world.phones[mina].events {
        if let Event::Message { message } = event
            && message.chat == chat
            && let Some(problem) = message.problem
        {
            found.push(problem);
        }
    }
    assert!(found.contains(&Problem::BadSignature));
    assert!(found.contains(&Problem::Malformed));
    assert!(found.contains(&Problem::UnknownDevice));
}

#[test]
fn a_failed_commit_or_welcome_rejoins_and_one_refused_for_what_it_is_does_not() {
    let mut world = World::new();
    let omid = world.person("omid", OMID_WORDS);
    let mina = world.person("mina", MINA_WORDS);
    world.garble_welcomes = true;
    world.command(
        omid,
        Command::StartChat {
            account: world.account(mina),
        },
    );
    world.settle();
    let chat = world
        .direct_chat(world.account(omid), world.account(mina))
        .unwrap();
    assert!(world.ready(mina, chat), "{:?}", world.errors(mina));
    assert_eq!(error_count(&world, mina, "bad_welcome"), 0);
    assert!(world.sent_frames(mina, "commit") >= 1);
    world.garble_welcomes = false;

    world.offline(mina);
    world.advance(8 * DAY);
    tell(&mut world, omid, chat, "rotated");
    let index = world.chat_index(chat).unwrap();
    let mut newest = 0;
    for message in &world.chats[index].message_list {
        if message.kind == Some(Kind::Commit) && message.seq > newest {
            newest = message.seq;
        }
    }
    for message in &mut world.chats[index].message_list {
        if message.seq == newest {
            message.body = Some(Bytes(vec![1, 2, 3]));
        }
    }
    let before = world.sent_frames(mina, "commit");
    world.online(mina);
    assert!(
        world.sent_frames(mina, "commit") > before,
        "{:?}",
        world.errors(mina)
    );
    let after = tell(&mut world, omid, chat, "after");
    assert!(world.sent_seq(omid, after).is_some());
    assert_eq!(
        world.texts(mina, chat).last().map(String::as_str),
        Some("after")
    );

    let (_, group_info) = world.hub_chat(chat).group_info.clone().unwrap();
    let stranger_id = Ulid::new().unwrap();
    let stranger_keys = derive(WORDS).unwrap();
    let stranger_account = Ulid::new().unwrap();
    let mut stranger = Device::create(&stranger_keys, stranger_account, stranger_id).unwrap();
    let mut account_list = Vec::new();
    for (phone, words) in [(omid, OMID_WORDS), (mina, MINA_WORDS)] {
        let keys = derive(words).unwrap();
        account_list.push(AccountKey {
            account: world.account(phone),
            account_public: *keys.account_public(),
            master_public: *keys.master_public(),
            stamp: stamp_account_key(&keys, &world.account(phone)),
        });
    }
    account_list.push(AccountKey {
        account: stranger_account,
        account_public: *stranger_keys.account_public(),
        master_public: *stranger_keys.master_public(),
        stamp: stamp_account_key(&stranger_keys, &stranger_account),
    });
    let join = stranger
        .join_external(chat, &group_info, world.now, &account_list, None)
        .unwrap();
    let commits_before = world.sent_frames(omid, "commit");
    world.append(MessageFrame {
        hidden: false,
        thread_seq: None,
        topic: None,
        chat,
        seq: 0,
        device: Some(stranger_id),
        kind: Some(Kind::Commit),
        content_kind: None,
        encrypted: Some(true),
        epoch: Some(join.epoch),
        pointer_seq: None,
        client_sent_at: Some(world.now),
        server_saved_at: Some(world.now),
        body: Some(Bytes(join.commit)),
        signature: None,
    });
    world.settle();
    assert!(error_count(&world, omid, "bad_commit") >= 1);
    assert_eq!(world.sent_frames(omid, "commit"), commits_before);
    let kept = tell(&mut world, mina, chat, "still here");
    assert!(world.sent_seq(mina, kept).is_some());
}

#[test]
fn a_send_waits_for_a_key_change_and_then_goes_out() {
    let (mut world, omid, mina, chat) = pair();
    world.advance(8 * DAY);
    let local = world.say(omid, chat, "after");
    assert!(world.sent_seq(omid, local).is_none());
    world.settle();
    assert!(world.sent_seq(omid, local).is_some());
    assert!(world.failed(omid, local).is_none());
    assert_eq!(
        world.texts(mina, chat).last().map(String::as_str),
        Some("after")
    );
}

#[test]
fn a_new_device_notice_is_checked() {
    let mut world = World::new();
    let first = world.person("omid", OMID_WORDS);
    let second = world.log_in("omid");
    world.restore(second, OMID_WORDS);
    let chat = world.self_chat(world.account(first));
    assert!(
        has_notice(&world, first, None),
        "{:?}",
        world.phones[first].events
    );
    world.append(MessageFrame {
        hidden: false,
        thread_seq: None,
        topic: None,
        chat,
        seq: 0,
        device: Some(world.device_of(second)),
        kind: Some(Kind::DeviceNotice),
        content_kind: None,
        encrypted: Some(false),
        epoch: None,
        pointer_seq: None,
        client_sent_at: Some(world.now),
        server_saved_at: Some(world.now),
        body: Some(Bytes(Vec::new())),
        signature: Some(Bytes(vec![1; 64])),
    });
    world.settle();
    assert!(has_notice(&world, first, Some(Problem::BadSignature)));
}

#[test]
fn the_same_message_can_be_shown_more_than_once() {
    let (mut world, omid, mina, chat) = pair();
    let local = tell(&mut world, omid, chat, "again");
    let seq = world.sent_seq(omid, local).unwrap();
    assert_eq!(shown_times(&world, mina, chat, seq), 1);
    world.command(mina, Command::OpenChat { chat });
    world.settle();
    assert!(shown_times(&world, mina, chat, seq) >= 2);
}

#[test]
fn a_failed_state_save_is_retried_and_reported_once() {
    let mut world = World::new();
    let omid = world.person("omid", OMID_WORDS);
    let mina = world.person("mina", MINA_WORDS);
    world.phones[mina].failing_saves = 1;
    world.command(
        omid,
        Command::StartChat {
            account: world.account(mina),
        },
    );
    world.settle();
    assert_eq!(error_count(&world, mina, "save_failed"), 1);
    world.advance(2 * SECOND);
    assert_eq!(error_count(&world, mina, "save_failed"), 1);
    let chat = world
        .direct_chat(world.account(omid), world.account(mina))
        .unwrap();
    assert!(world.ready(mina, chat));
}

#[test]
fn a_gone_session_an_ended_device_and_the_device_limit_are_acted_on() {
    let (mut world, omid, _, _) = pair();
    world.fail_rest(
        omid,
        "POST /api/v1/key_packages",
        RestFault::Answer(401, "unauthorized"),
    );
    world.cut(omid);
    world.advance(2 * SECOND);
    assert!(has_login(&world, omid));
    let connects = world.phones[omid].connects;
    world.advance(8 * SECOND);
    assert_eq!(world.phones[omid].connects, connects);

    let mut world = World::new();
    let omid = world.person("omid", OMID_WORDS);
    world.end_device(world.device_of(omid), vec![9; 64]);
    world.settle();
    assert!(!world.phones[omid].wiped);
    world.cut(omid);
    world.advance(2 * SECOND);
    assert!(world.phones[omid].wiped);

    let mut world = World::new();
    world.max_devices = Some(1);
    let first = world.person("omid", OMID_WORDS);
    let first_device = world.device_of(first);
    let second = world.log_in("omid");
    world.restore(second, OMID_WORDS);
    assert!(has_limit(&world, second), "{:?}", world.errors(second));
    world.command(
        second,
        Command::Terminate {
            device: first_device,
            words: Secret(OMID_WORDS.to_string()),
        },
    );
    world.settle();
    assert!(world.phones[second].device.is_some());
    assert!(world.phones[second].up);
    let own = world.self_chat(world.account(second));
    assert!(world.ready(second, own), "{:?}", world.errors(second));
}

#[test]
fn set_words_continues_when_the_server_already_holds_these_keys() {
    let mut world = World::new();
    let omid = world.sign_up("omid");
    world.fail_rest(omid, "PUT /api/v1/account/keys", RestFault::Lose);
    world.command(
        omid,
        Command::SetWords {
            words: Secret(OMID_WORDS.to_string()),
        },
    );
    world.settle();
    assert!(world.phones[omid].device.is_none());
    world.advance(2 * SECOND);
    let own = world.self_chat(world.account(omid));
    assert!(world.ready(omid, own), "{:?}", world.errors(omid));
}

fn commit_count(world: &World, chat: Ulid) -> usize {
    let mut count = 0;
    for message in &world.hub_chat(chat).message_list {
        if message.kind == Some(Kind::Commit) {
            count += 1;
        }
    }
    count
}

#[test]
fn two_devices_changing_the_key_at_once_end_on_one_commit_and_both_messages_go() {
    let (mut world, omid, mina, chat) = pair();
    let commits = commit_count(&world, chat);
    let sent = world.sent_frames(omid, "commit") + world.sent_frames(mina, "commit");
    world.advance(8 * DAY);
    let from_omid = world.say(omid, chat, "from omid");
    let from_mina = world.say(mina, chat, "from mina");
    world.settle();
    // Both committed, the server kept the first, and the loser caught up instead of rotating again.
    assert_eq!(
        world.sent_frames(omid, "commit") + world.sent_frames(mina, "commit"),
        sent + 2
    );
    assert_eq!(commit_count(&world, chat), commits + 1);
    assert!(world.sent_seq(omid, from_omid).is_some());
    assert!(world.sent_seq(mina, from_mina).is_some());
    assert!(world.errors(omid).is_empty(), "{:?}", world.errors(omid));
    assert!(world.errors(mina).is_empty(), "{:?}", world.errors(mina));
    assert_eq!(world.texts(omid, chat), vec!["from mina"]);
    assert_eq!(world.texts(mina, chat), vec!["from omid"]);
}

#[test]
fn two_members_removing_an_ended_device_at_once_commit_it_once() {
    let (mut world, omid, mina, chat) = pair();
    let second = world.log_in("omid");
    world.restore(second, OMID_WORDS);
    assert!(world.ready(second, chat), "{:?}", world.errors(second));
    let commits = commit_count(&world, chat);
    let ended = world.device_of(second);
    world.command(
        omid,
        Command::Terminate {
            device: ended,
            words: Secret(OMID_WORDS.to_string()),
        },
    );
    world.settle();
    assert!(
        world.phones[omid]
            .events
            .contains(&Event::Terminated { device: ended })
    );
    assert!(world.phones[second].wiped);
    assert!(world.sent_frames(mina, "commit") >= 1);
    assert_eq!(commit_count(&world, chat), commits + 1);
    assert!(world.errors(omid).is_empty(), "{:?}", world.errors(omid));
    assert!(world.errors(mina).is_empty(), "{:?}", world.errors(mina));
    tell(&mut world, omid, chat, "after");
    tell(&mut world, mina, chat, "back");
    assert_eq!(world.texts(mina, chat), vec!["after"]);
    assert_eq!(world.texts(omid, chat), vec!["back"]);
}

#[test]
fn a_join_that_lost_its_race_is_tried_again_after_a_wait() {
    let (mut world, omid, _, chat) = pair();
    tell(&mut world, omid, chat, "before");
    let second = world.log_in("omid");
    world.phones[second]
        .frame_faults
        .push(("commit", Fault::Refuse("commit_lost")));
    world.restore(second, OMID_WORDS);
    let own = world.self_chat(world.account(omid));
    assert!(!(world.ready(second, own) && world.ready(second, chat)));
    let commits = world.sent_frames(second, "commit");
    world.advance(2 * SECOND);
    assert_eq!(world.sent_frames(second, "commit"), commits + 1);
    assert!(world.ready(second, own), "{:?}", world.errors(second));
    assert!(world.ready(second, chat), "{:?}", world.errors(second));
    assert!(
        world.errors(second).is_empty(),
        "{:?}",
        world.errors(second)
    );
    world.command(second, Command::OpenChat { chat });
    world.settle();
    assert_eq!(world.texts(second, chat), vec!["before"]);
}

#[test]
fn two_people_starting_the_same_chat_at_once_end_in_one_group() {
    let mut world = World::new();
    let omid = world.person("omid", OMID_WORDS);
    let mina = world.person("mina", MINA_WORDS);
    let (omid_account, mina_account) = (world.account(omid), world.account(mina));
    world.command(
        omid,
        Command::StartChat {
            account: mina_account,
        },
    );
    world.command(
        mina,
        Command::StartChat {
            account: omid_account,
        },
    );
    world.settle();
    let chat = world.direct_chat(omid_account, mina_account).unwrap();
    assert!(world.ready(omid, chat), "{:?}", world.errors(omid));
    // Mina's own join was on its way when Omid's Welcome came, so she joins again after a wait.
    world.advance(2 * SECOND);
    assert!(world.ready(mina, chat), "{:?}", world.errors(mina));
    // Both self chats put up their wraps, and of the two starts only the one whose group info
    // was kept went on to its wraps.
    assert_eq!(
        world.sent_frames(omid, "wraps") + world.sent_frames(mina, "wraps"),
        3
    );
    assert!(world.errors(omid).is_empty(), "{:?}", world.errors(omid));
    assert!(world.errors(mina).is_empty(), "{:?}", world.errors(mina));
    tell(&mut world, omid, chat, "hello");
    tell(&mut world, mina, chat, "hi");
    assert_eq!(world.texts(omid, chat), vec!["hi"]);
    assert_eq!(world.texts(mina, chat), vec!["hello"]);
}

#[test]
fn many_missed_messages_are_fetched_page_by_page_in_order() {
    let (mut world, omid, mina, chat) = pair();
    // A first reconnect pages the self chat's notice, so the pages below are this chat's alone.
    world.cut(mina);
    world.advance(2 * SECOND);
    world.offline(mina);
    let mut expected = Vec::new();
    for n in 0..120 {
        let text = format!("m{n}");
        tell(&mut world, omid, chat, &text);
        expected.push(text);
    }
    let pages = world.sent_frames(mina, "sync");
    world.online(mina);
    assert_eq!(world.texts(mina, chat), expected);
    // 120 rows, and the chat's first rows from the second before the last one kept, at the fake
    // server's 20 a page, each page asked for once the one before was kept.
    assert_eq!(world.sent_frames(mina, "sync"), pages + 7);
    assert!(world.errors(mina).is_empty(), "{:?}", world.errors(mina));
}

#[test]
fn a_live_message_that_skips_ahead_fetches_the_gap_and_keeps_what_comes_meanwhile() {
    let (mut world, omid, mina, chat) = pair();
    world.phones[mina].lost_list.push("message");
    tell(&mut world, omid, chat, "one");
    assert!(world.texts(mina, chat).is_empty());
    let pages = world.sent_frames(mina, "message_range");
    world.say(omid, chat, "two");
    world.say(omid, chat, "three");
    world.settle();
    assert_eq!(world.texts(mina, chat), vec!["one", "two", "three"]);
    assert_eq!(world.sent_frames(mina, "message_range"), pages + 1);
    assert!(world.errors(mina).is_empty(), "{:?}", world.errors(mina));
}

#[test]
fn range_pages_and_received_marks_wait_for_storage() {
    let (mut world, omid, mina, chat) = pair();
    let first = world.hub_chat(chat).message_list.len() as u64 + 1;
    let last = first + SYNC_PAGE as u64 + 1;
    world.phones[mina].lost_list = vec!["message"; SYNC_PAGE + 1];
    for seq in first..last {
        tell(&mut world, omid, chat, &format!("message {seq}"));
    }
    let received = world.sent_frames(mina, "received");
    let ranges = world.sent_frames(mina, "message_range");
    world.say(omid, chat, "latest");
    while world.phones[mina].archive_work.is_empty() {
        assert!(world.step_one(omid) | world.step_one(mina));
    }
    let ahead = world.phones[mina].archive_work.pop_front().unwrap();
    assert!(world.texts(mina, chat).is_empty());
    assert_eq!(world.sent_frames(mina, "received"), received);
    let kept = world.phones[mina].archive_do(ahead);
    world.input(mina, kept);
    assert!(matches!(
        world.phones[mina].sent.front(),
        Some(ClientFrame::MessageRange { first_seq, last_seq, .. })
            if *first_seq == first && *last_seq == last - 1
    ));
    assert!(world.step_one(mina));
    while world.phones[mina].archive_work.is_empty() {
        assert!(world.step_one(mina));
    }
    let page = world.phones[mina].archive_work.pop_front().unwrap();
    assert!(
        matches!(&page, Output::SaveRows { message_list, .. } if message_list.len() == SYNC_PAGE)
    );
    assert!(world.texts(mina, chat).is_empty());
    assert_eq!(world.sent_frames(mina, "message_range"), ranges + 1);
    assert_eq!(world.sent_frames(mina, "received"), received);

    world.phones[mina].stall_saves = true;
    let kept = world.phones[mina].archive_do(page);
    world.input(mina, kept);
    world.settle();
    assert_eq!(world.sent_frames(mina, "message_range"), ranges + 2);
    assert_eq!(world.sent_frames(mina, "received"), received);
    assert_eq!(world.texts(mina, chat).len(), SYNC_PAGE + 2);
    assert_eq!(world.texts(mina, chat).last().unwrap(), "latest");

    world.phones[mina].stall_saves = false;
    world.settle();
    assert!(
        world
            .hub_chat(chat)
            .position_list
            .iter()
            .any(|mark| mark.account == world.account(mina) && mark.received_seq == last)
    );
}

#[test]
fn reconnect_repairs_a_chat_gap_older_than_the_timestamp_overlap() {
    let (mut world, omid, mina, chat) = pair();
    world.phones[mina].lost_list.push("message");
    tell(&mut world, omid, chat, "missing");
    world.advance(2 * SECOND);
    let own = world.self_chat(world.account(mina));
    tell(&mut world, mina, own, "advance the saved timestamp");
    world.offline(mina);

    let mina = world.reload(mina);
    world.settle();
    assert_eq!(world.sent_frames(mina, "sync"), 1);
    assert_eq!(world.sent_frames(mina, "message_range"), 1);
    assert_eq!(world.texts(mina, chat), vec!["missing"]);
    assert!(world.errors(mina).is_empty(), "{:?}", world.errors(mina));
}

#[test]
fn a_hidden_row_in_a_repaired_gap_counts_toward_the_received_mark() {
    let (mut world, omid, mina, chat) = pair();
    let seq = world.hub_chat(chat).message_list.len() as u64 + 1;
    let hidden = MessageFrame::hidden(chat, seq, Some(world.now));
    world.phones[mina].lost_list.push("message");
    assert_eq!(world.append(hidden.clone()), seq);
    world.settle();
    tell(&mut world, omid, chat, "visible");
    assert_eq!(world.sent_frames(mina, "message_range"), 1);
    assert_eq!(world.phones[mina].archive.get(&(chat, seq)), Some(&hidden));
    assert_eq!(world.texts(mina, chat), vec!["visible"]);
    assert!(
        world
            .hub_chat(chat)
            .position_list
            .iter()
            .any(|mark| mark.account == world.account(mina) && mark.received_seq == seq + 1)
    );
}

#[test]
fn the_event_store_resumes_a_raw_row_after_restart_before_reconnecting() {
    let (mut world, omid, mina, chat) = pair();
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    assert!(world.phones[mina].events.contains(&Event::ArchiveSynced));
    let seq = world.hub_chat(chat).message_list.len() as u64 + 1;
    let received = world.sent_frames(mina, "received");
    world.phones[mina].stall_event_store = true;
    tell(&mut world, omid, chat, "kept across restart");

    let (_, insert) = world.take_event_commit(mina);
    let row = insert.inbox_insert.as_ref().unwrap();
    assert_eq!(row.chat, Some(chat));
    let id = row.id;
    let order = row.order;
    assert!(insert.archive.is_none());
    assert!(insert.snapshot.is_none());
    assert!(matches!(
        world.phones[mina].commit_events(insert),
        EventStoreResult::Committed
    ));
    assert!(world.texts(mina, chat).is_empty());
    assert!(!world.phones[mina].archive.contains_key(&(chat, seq)));
    assert_eq!(world.sent_frames(mina, "received"), received);

    // Stop after the platform's write, before core hears the result, with no network on reopen.
    let mina = world.reopen_with_event_store(mina, false);
    assert!(world.step_one(mina));
    assert!(world.texts(mina, chat).is_empty());
    assert!(world.step_one(mina));
    assert_eq!(world.phones[mina].connects, 0);
    assert_eq!(world.texts(mina, chat), vec!["kept across restart"]);
    let (reply, complete) = world.take_event_commit(mina);
    assert!(complete.snapshot.is_some());
    assert_eq!(complete.inbox_complete, vec![id]);
    assert_eq!(complete.archive.as_ref().unwrap().message_list[0].seq, seq);
    let result = world.phones[mina].commit_events(complete);
    world.input(mina, storage_reply(reply, result));
    assert!(world.phones[mina].inbox_records.is_empty());
    assert_eq!(world.phones[mina].last_order, order);
    assert_eq!(world.phones[mina].archive[&(chat, seq)].seq, seq);

    world.phones[mina].events.clear();
    world.command(mina, Command::OpenChat { chat });
    world.settle();
    assert_eq!(world.texts(mina, chat), vec!["kept across restart"]);
    world.online(mina);
    assert!(world.phones[mina].last_order > order);
    assert!(
        world
            .hub_chat(chat)
            .position_list
            .iter()
            .any(|mark| mark.account == world.account(mina) && mark.received_seq == seq)
    );
}

#[test]
fn an_event_store_write_retries_the_same_effects_and_receives_only_after_commit() {
    let (mut world, omid, mina, chat) = pair();
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    let seq = world.hub_chat(chat).message_list.len() as u64 + 1;
    let received = world.sent_frames(mina, "received");
    world.phones[mina].stall_event_store = true;
    world.phones[mina].lost_list.push("marks");
    tell(&mut world, omid, chat, "wait for the transaction");

    let (reply, insert) = world.take_event_commit(mina);
    let keep = insert.inbox_insert.as_ref().unwrap().id;
    let result = world.phones[mina].commit_events(insert);
    world.input(mina, storage_reply(reply, result));
    assert_eq!(world.texts(mina, chat), vec!["wait for the transaction"]);
    assert_eq!(world.sent_frames(mina, "received"), received);
    let (reply, complete) = world.take_event_commit(mina);
    let original = serde_json::to_value(&complete).unwrap();
    assert_eq!(complete.inbox_complete, vec![keep], "{complete:?}");
    assert!(!world.phones[mina].archive.contains_key(&(chat, seq)));
    assert!(complete.snapshot.is_some());

    let error = StorageError::Full;
    world.input(
        mina,
        storage_reply(reply, EventStoreResult::Failed { error }),
    );
    assert!(
        world.phones[mina]
            .events
            .contains(&Event::StorageFailed { error })
    );
    world.advance(5 * SECOND);
    assert!(world.phones[mina].archive_work.is_empty());
    assert_eq!(world.sent_frames(mina, "received"), received);
    assert!(world.phones[mina].inbox_records.contains_key(&keep));

    world.input(mina, Input::RetryStorage);
    let (retry, complete) = world.take_event_commit(mina);
    assert_ne!(reply, retry);
    assert_eq!(serde_json::to_value(&complete).unwrap(), original);
    world.input(mina, storage_reply(reply, EventStoreResult::Committed));
    assert!(world.phones[mina].archive_work.is_empty());
    assert_eq!(world.sent_frames(mina, "received"), received);
    let error = StorageError::Busy;
    world.input(
        mina,
        storage_reply(retry, EventStoreResult::Failed { error }),
    );
    assert!(
        world.phones[mina]
            .events
            .contains(&Event::StorageFailed { error })
    );
    assert!(world.phones[mina].archive_work.is_empty());
    world.advance(5 * SECOND);
    let (reply, complete) = world.take_event_commit(mina);
    assert_ne!(reply, retry);
    assert_eq!(serde_json::to_value(&complete).unwrap(), original);
    assert_eq!(world.sent_frames(mina, "received"), received);
    let result = world.phones[mina].commit_events(complete);
    world.input(mina, storage_reply(reply, result));
    world.settle();
    assert!(world.phones[mina].inbox_records.is_empty());
    assert_eq!(world.phones[mina].archive[&(chat, seq)].seq, seq);
    assert!(
        world
            .hub_chat(chat)
            .position_list
            .iter()
            .any(|mark| mark.account == world.account(mina) && mark.received_seq == seq)
    );
}

#[test]
fn an_inbox_insert_accepts_a_matching_duplicate_and_reports_a_conflicting_id() {
    let (mut world, omid, mina, chat) = pair();
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    world.phones[mina].stall_event_store = true;
    tell(&mut world, omid, chat, "committed once");
    let (reply, insert) = world.take_event_commit(mina);
    assert!(matches!(
        world.phones[mina].commit_events(insert.clone()),
        EventStoreResult::Committed
    ));
    let result = world.phones[mina].commit_events(insert);
    assert!(matches!(&result, EventStoreResult::Duplicate { .. }));
    world.input(mina, storage_reply(reply, result));
    world.phones[mina].stall_event_store = false;
    world.settle();
    assert_eq!(world.texts(mina, chat), vec!["committed once"]);
    assert!(world.phones[mina].inbox_records.is_empty());

    let received = world.sent_frames(mina, "received");
    world.phones[mina].stall_event_store = true;
    tell(&mut world, omid, chat, "conflicting insert");
    let (reply, insert) = world.take_event_commit(mina);
    let mut existing = insert.inbox_insert.unwrap();
    existing.sealed.0[0] ^= 1;
    world.input(
        mina,
        storage_reply(reply, EventStoreResult::Duplicate { existing }),
    );
    world.settle();
    assert!(world.phones[mina].events.contains(&Event::StorageFailed {
        error: StorageError::ConflictingId,
    }));
    assert_eq!(world.texts(mina, chat), vec!["committed once"]);
    assert_eq!(world.sent_frames(mina, "received"), received);
}

#[test]
fn a_corrupt_inbox_pauses_its_account_without_connecting_or_clearing_it() {
    let (mut world, omid, mina, chat) = pair();
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    world.phones[mina].stall_event_store = true;
    tell(&mut world, omid, chat, "keep this raw row");
    let (_, mut insert) = world.take_event_commit(mina);
    insert.inbox_insert.as_mut().unwrap().sealed.0[0] ^= 1;
    assert!(matches!(
        world.phones[mina].commit_events(insert),
        EventStoreResult::Committed
    ));

    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    world.command(mina, Command::NetworkBack);
    world.input(mina, Input::RetryStorage);
    world.settle();
    let phone = &world.phones[mina];
    assert!(phone.events.contains(&Event::StorageFailed {
        error: StorageError::Corrupt,
    }));
    assert_eq!(phone.connects, 0);
    assert!(
        phone
            .events
            .iter()
            .all(|event| !matches!(event, Event::ArchiveSynced))
    );
    assert_eq!(phone.inbox_records.len(), 1);
    assert!(!phone.wiped);
}

#[test]
fn a_sync_batch_commits_a_ready_chat_and_replays_only_its_blocked_rows_after_restart() {
    let (mut world, omid, mina, chat) = pair();
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    let own = world.self_chat(world.account(mina));
    world.phones[mina].lost_list.push("message");
    tell(&mut world, omid, chat, "missing before the overlap");
    let gap = world.hub_chat(chat).message_list.len() as u64;
    world.advance(2 * SECOND);
    tell(&mut world, mina, own, "advance the saved timestamp");
    world.offline(mina);
    tell(&mut world, omid, chat, "wait for the gap");
    let hidden = MessageFrame::hidden(
        own,
        world.hub_chat(own).message_list.len() as u64 + 1,
        Some(world.now),
    );
    world.append(hidden.clone());
    world.phones[mina].events.clear();
    world.phones[mina]
        .frame_faults
        .push(("message_range", Fault::Drop));
    world.online(mina);
    assert_eq!(world.phones[mina].archive[&(own, hidden.seq)], hidden);
    assert!(!world.phones[mina].archive.contains_key(&(chat, gap + 1)));
    assert!(world.texts(mina, chat).is_empty());
    assert_eq!(world.phones[mina].inbox_records.len(), 1);
    assert!(!world.phones[mina].events.contains(&Event::ArchiveSynced));

    let mina = world.reopen_with_event_store(mina, false);
    world.settle();
    assert_eq!(world.phones[mina].inbox_records.len(), 1);
    assert!(world.texts(mina, chat).is_empty());
    world.online(mina);
    assert_eq!(world.sent_frames(mina, "message_range"), 1);
    assert_eq!(
        world.texts(mina, chat),
        vec!["missing before the overlap", "wait for the gap"]
    );
    assert!(world.phones[mina].inbox_records.is_empty());
    assert!(world.phones[mina].events.contains(&Event::ArchiveSynced));
}

#[test]
fn a_saved_sync_page_finishes_its_rows_and_refreshes_its_list_after_restart() {
    let (mut world, omid, mina, chat) = pair();
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    world.offline(mina);
    let local = tell(&mut world, omid, chat, "from the saved page");
    let seq = world.sent_seq(omid, local).unwrap();
    world.phones[mina].events.clear();
    world.phones[mina].stall_event_store = true;
    world.phones[mina].lost_list.push("kv");
    world.phones[mina].network = true;
    world.command(mina, Command::NetworkBack);
    let (chat_list, more) = loop {
        if let Some(ServerFrame::Chats {
            chat_list, more, ..
        }) = world.phones[mina].inbox.front_mut()
        {
            break (chat_list, more);
        }
        assert!(world.step_one(mina), "expected a sync page");
    };
    chat_list
        .iter_mut()
        .find(|item| item.chat == chat)
        .unwrap()
        .options = Some(ChatOptions {
        slow_mode: Some(60),
        ..ChatOptions::default()
    });
    *more = true;
    world.settle();
    let (_, insert) = world.take_event_commit(mina);
    assert!(insert.archive.is_none());
    assert_eq!(
        insert.inbox_insert.as_ref().unwrap().priority,
        InboxPriority::Keys
    );
    assert!(matches!(
        world.phones[mina].commit_events(insert),
        EventStoreResult::Committed
    ));
    assert!(
        world.phones[mina]
            .events
            .iter()
            .all(|event| !matches!(event, Event::Chats { .. }))
    );
    assert!(!world.phones[mina].archive.contains_key(&(chat, seq)));

    let mina = world.reopen_with_event_store(mina, false);
    world.settle();
    assert_eq!(world.phones[mina].connects, 0);
    assert_eq!(
        world.texts(mina, chat),
        ["from the saved page"],
        "{:?}",
        world.phones[mina].events
    );
    assert!(world.phones[mina].archive.contains_key(&(chat, seq)));
    assert!(!world.phones[mina].events.contains(&Event::ArchiveSynced));
    world.online(mina);
    assert_eq!(world.sent_frames(mina, "sync"), 1);
    assert!(world.phones[mina].events.contains(&Event::ArchiveSynced));
    assert!(
        world.phones[mina]
            .events
            .iter()
            .filter_map(|event| match event {
                Event::Chats { chat_list } => chat_list.iter().find(|item| item.chat == chat),
                _ => None,
            })
            .all(|item| item.options.is_none())
    );
}

#[test]
fn a_welcome_is_saved_before_joining_and_restores_the_join_without_a_socket() {
    let mut world = World::new();
    let omid = world.person("omid", OMID_WORDS);
    let mina = world.person("mina", MINA_WORDS);
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    world.phones[mina].stall_event_store = true;
    world.phones[mina].lost_list.push("message");
    let account = world.account(mina);
    world.command(omid, Command::StartChat { account });
    world.settle();
    let chat = world.direct_chat(world.account(omid), account).unwrap();
    let device = world.device_of(mina);
    let (_, insert) = world.take_event_commit(mina);
    let record = insert.inbox_insert.as_ref().unwrap();
    assert_eq!(
        (record.priority, record.chat),
        (InboxPriority::Keys, Some(chat))
    );
    assert!(!world.ready(mina, chat));
    assert_eq!(world.sent_frames(mina, "welcome_received"), 0);
    assert!(
        world
            .welcomes
            .iter()
            .any(|(owner, _, kept, _)| *owner == device && *kept == chat)
    );
    assert!(
        world.phones[mina]
            .client
            .device()
            .unwrap()
            .epoch(chat)
            .is_err()
    );
    assert!(matches!(
        world.phones[mina].commit_events(insert),
        EventStoreResult::Committed
    ));

    let mina = world.reopen_with_event_store(mina, false);
    world.settle();
    assert_eq!(world.phones[mina].connects, 0);
    assert!(world.ready(mina, chat), "{:?}", world.phones[mina].events);
    assert!(world.phones[mina].inbox_records.is_empty());
    let mina = world.reopen_with_event_store(mina, false);
    world.settle();
    assert!(
        world.phones[mina]
            .client
            .device()
            .unwrap()
            .epoch(chat)
            .is_ok()
    );
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    assert!(world.sent_frames(mina, "welcome_received") > 0);
    assert!(
        !world
            .welcomes
            .iter()
            .any(|(owner, _, kept, _)| *owner == device && *kept == chat)
    );
}

#[test]
fn a_revocation_stays_in_the_inbox_until_its_removal_commit_is_saved() {
    let (mut world, omid, mina, chat) = pair();
    let second = world.log_in("omid");
    world.restore(second, OMID_WORDS);
    let ended = world.device_of(second);
    let account = world.account(omid);
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    world.offline(omid);
    world.phones[mina]
        .frame_faults
        .push(("commit", Fault::Lose));
    let commits = commit_count(&world, chat);
    world.end_device(
        ended,
        sign_revocation(&derive(OMID_WORDS).unwrap(), &account, &ended).to_vec(),
    );
    world.settle();
    assert_eq!(commit_count(&world, chat), commits + 1);
    let saved: Vec<_> = world.phones[mina].inbox_records.values().cloned().collect();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].priority, InboxPriority::Keys);

    let mina = world.reopen_with_event_store(mina, false);
    world.settle();
    assert!(world.phones[mina].inbox_records.contains_key(&saved[0].id));
    world.online(mina);
    assert_eq!(commit_count(&world, chat), commits + 1);
    assert!(world.phones[mina].inbox_records.is_empty());
    let mina = world.reopen_with_event_store(mina, false);
    world.settle();
    let members = world.phones[mina]
        .client
        .device()
        .unwrap()
        .member_list(chat)
        .unwrap();
    assert!(members.iter().all(|member| member.device != ended));
}

fn queued_text(chat: Ulid, text: &str, reply: Option<Pointer>) -> Command {
    Command::SendText {
        chat,
        text: Secret(text.to_string()),
        reply,
        mentions: Vec::new(),
        topic: None,
        thread: None,
    }
}

#[test]
fn the_outbox_waits_for_intent_and_attempt_storage_and_recovers_a_lost_send() {
    let (mut world, omid, mina, chat) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let job = id();
    let text = "save before sending";
    let seq = world.hub_chat(chat).message_list.len() as u64 + 1;
    world.phones[omid].stall_event_store = true;
    world.submit(omid, job, queued_text(chat, text, None), Vec::new());
    let (request, insert) = world.take_event_commit(omid);
    let record = insert.outbox_insert.as_ref().unwrap();
    assert_eq!(record.id, job);
    assert!(
        !record
            .sealed
            .0
            .windows(text.len())
            .any(|part| part == text.as_bytes())
    );
    assert!(world.phones[omid].sent.is_empty());
    assert_eq!(world.outbox_status(omid, job), None);
    let result = world.phones[omid].commit_events(insert);
    world.input(omid, storage_reply(request, result));
    let (request, attempt) = world.take_event_commit(omid);
    assert_eq!(attempt.outbox_update[0].id, job);
    assert!(attempt.snapshot.is_some());
    assert!(world.phones[omid].sent.is_empty());
    world.phones[omid].frame_faults.push(("send", Fault::Lose));
    let result = world.phones[omid].commit_events(attempt);
    world.input(omid, storage_reply(request, result));
    world.phones[omid].stall_event_store = false;
    world.settle();
    assert_eq!(world.texts(mina, chat), [text]);
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::Attempting)
    );

    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let succeeded = OutboxStatus::Succeeded { seq: Some(seq) };
    assert_eq!(world.outbox_status(omid, job), Some(&succeeded));
    assert_eq!(world.sent_frames(omid, "send"), 0);
    assert!(world.phones[omid].outbox_records[&job].completed);
    assert_eq!(
        world.phones[omid].archive[&(chat, seq)],
        world.hub_chat(chat).message_list[seq as usize - 1]
    );

    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    assert_eq!(world.outbox_status(omid, job), None);
    world.submit(omid, job, queued_text(chat, text, None), Vec::new());
    world.settle();
    assert_eq!(world.outbox_status(omid, job), Some(&succeeded));
    world.submit(omid, job, queued_text(chat, "different", None), Vec::new());
    world.settle();
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::Unsaved {
            error: StorageError::ConflictingId
        })
    );
    assert_eq!(world.sent_frames(omid, "send"), 0);
    assert_eq!(world.texts(mina, chat), [text]);
}

#[test]
fn a_direct_create_replays_the_same_initial_state_after_a_lost_publication_reply() {
    let mut world = World::new();
    let owner = world.person("omid", OMID_WORDS);
    let peer = world.person("mina", MINA_WORDS);
    let account = world.account(peer);
    let owner = world.reopen_with_event_store(owner, true);
    world.settle();
    world.atomic_direct_attempts = Some(Vec::new());
    world.phones[owner]
        .frame_faults
        .push(("create_direct", Fault::Lose));
    let job = id();
    world.submit(owner, job, Command::StartChat { account }, Vec::new());
    world.settle();
    assert_eq!(
        world.outbox_status(owner, job),
        Some(&OutboxStatus::Attempting)
    );
    let sent = world.atomic_direct_attempts.as_ref().unwrap()[0].clone();
    let initial = sent.initial.as_ref().unwrap();
    assert_eq!(initial.chat, job);
    assert!(!initial.welcome_list.is_empty());
    assert_eq!(initial.wrap_list.len(), 2);

    let another = id();
    world.submit(owner, another, Command::StartChat { account }, Vec::new());
    world.settle();
    assert_eq!(
        world.outbox_status(owner, another),
        Some(&OutboxStatus::Queued)
    );

    let owner = world.reopen_with_event_store(owner, true);
    world.settle();
    assert_eq!(
        world.atomic_direct_attempts.as_deref().unwrap(),
        [sent.clone(), sent]
    );
    assert_eq!(
        world.outbox_status(owner, job),
        Some(&OutboxStatus::Succeeded { seq: None })
    );
    assert!(world.phones[owner].events.iter().any(|event| matches!(
        event,
        Event::Outbox { id, status: OutboxStatus::Succeeded { seq: None }, allocated, .. }
            if *id == job && allocated.get(&job) == Some(&job)
    )));
    assert!(world.phones[owner].events.iter().any(|event| matches!(
        event,
        Event::Outbox { id, status: OutboxStatus::Succeeded { seq: None }, allocated, .. }
            if *id == another && allocated.get(&another) == Some(&job)
    )));
    assert!(world.ready(owner, job));
}

#[test]
fn a_direct_create_resumes_its_saved_key_claim_after_signing_in_again() {
    let mut world = World::new();
    let owner = world.person("omid", OMID_WORDS);
    let peer = world.person("mina", MINA_WORDS);
    let account = world.account(peer);
    let owner = world.reopen_with_event_store(owner, true);
    world.settle();
    world.atomic_direct_attempts = Some(Vec::new());
    world.fail_rest(
        owner,
        &format!("POST /api/v1/accounts/{account}/key_packages/claim"),
        RestFault::Answer(401, "bad_token"),
    );
    let job = id();
    world.submit(owner, job, Command::StartChat { account }, Vec::new());
    world.settle();
    assert!(has_login(&world, owner));
    assert!(world.atomic_direct_attempts.as_ref().unwrap().is_empty());

    world.command(
        owner,
        Command::LogIn {
            username: "omid".to_string(),
            password: Secret("a long enough password".to_string()),
            captcha: None,
        },
    );
    world.settle();
    world.advance(5_000);
    assert_eq!(world.atomic_direct_attempts.as_ref().unwrap().len(), 1);
    assert_eq!(
        world.outbox_status(owner, job),
        Some(&OutboxStatus::Succeeded { seq: None })
    );
    assert!(world.ready(owner, job));
}

#[test]
fn group_creation_saves_the_initial_state_before_sending_and_retries_the_same_frame_after_restart()
{
    let (mut world, omid, _, _) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let job = id();
    let command = Command::CreateChat {
        chat_type: ChatType::Group,
        username: "release_group".to_string(),
        name: None,
        bio: None,
        link_list: Vec::new(),
        rules: Some("Discuss the release here.".to_string()),
        topics: Some(true),
        findable: true,
        options: ChatOptions::default(),
    };
    world.phones[omid].stall_event_store = true;
    world.submit(omid, job, command.clone(), Vec::new());
    let (request, insert) = world.take_event_commit(omid);
    assert_eq!(insert.outbox_insert.as_ref().unwrap().id, job);
    assert_eq!(world.sent_frames(omid, "create_group"), 0);
    let result = world.phones[omid].commit_events(insert);
    world.input(omid, storage_reply(request, result));
    let (request, attempt) = world.take_event_commit(omid);
    assert_eq!(attempt.outbox_update[0].id, job);
    assert!(attempt.snapshot.is_some());
    assert_eq!(world.sent_frames(omid, "create_group"), 0);
    world.phones[omid]
        .frame_faults
        .push(("create_group", Fault::Lose));
    let result = world.phones[omid].commit_events(attempt);
    world.input(omid, storage_reply(request, result));
    world.phones[omid].stall_event_store = false;
    world.settle();
    assert_eq!(world.group_attempts.len(), 1);
    let first = world.group_attempts[0].clone();
    assert_eq!(first.chat, job);
    assert_eq!(first.findable.as_ref().unwrap().name, "release");
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::Attempting)
    );

    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    assert_eq!(world.group_attempts, [first.clone(), first]);
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::Succeeded { seq: None })
    );
    assert!(
        world.phones[omid]
            .events
            .iter()
            .any(|event| matches!(event, Event::Started { chat, .. } if *chat == job))
    );
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    world.submit(omid, job, command, Vec::new());
    world.settle();
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::Succeeded { seq: None })
    );
    assert_eq!(world.group_attempts.len(), 2);
}

#[test]
fn an_unsaved_outbox_action_requires_explicit_resubmission_after_storage_recovers() {
    let (mut world, omid, mina, chat) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let job = id();
    world.phones[omid].stall_event_store = true;
    world.submit(omid, job, queued_text(chat, "old draft", None), Vec::new());
    let (request, insert) = world.take_event_commit(omid);
    assert_eq!(insert.outbox_insert.as_ref().unwrap().id, job);
    let error = StorageError::Full;
    world.input(
        omid,
        storage_reply(request, EventStoreResult::Failed { error }),
    );
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::Unsaved { error })
    );
    assert!(!world.phones[omid].outbox_records.contains_key(&job));

    world.phones[omid].stall_event_store = false;
    world.input(omid, Input::RetryStorage);
    world.advance(5 * SECOND);
    world.settle();
    assert_eq!(world.sent_frames(omid, "send"), 0);
    assert!(world.texts(mina, chat).is_empty());
    assert!(!world.phones[omid].outbox_records.contains_key(&job));

    let seq = world.hub_chat(chat).message_list.len() as u64 + 1;
    world.submit(
        omid,
        job,
        queued_text(chat, "revised draft", None),
        Vec::new(),
    );
    world.settle();
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::Succeeded { seq: Some(seq) })
    );
    assert_eq!(world.texts(mina, chat), ["revised draft"]);
}

#[test]
fn the_outbox_resolves_dependent_pointers_and_allows_unrelated_ready_work_through() {
    let (mut world, omid, mina, chat) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let (parent, edit, other) = (id(), id(), id());
    let seq = world.hub_chat(chat).message_list.len() as u64 + 1;
    world.phones[omid].frame_faults.push(("send", Fault::Lose));
    world.submit(omid, parent, queued_text(chat, "parent", None), Vec::new());
    world.settle();
    world.submit(
        omid,
        edit,
        Command::Edit {
            chat,
            target: Pointer::Queued(parent),
            text: Secret("edited".to_string()),
            files: Vec::new(),
            remove: Vec::new(),
        },
        vec![parent],
    );
    world.settle();
    assert_eq!(world.outbox_status(omid, edit), Some(&OutboxStatus::Queued));
    world.phones[omid]
        .frame_faults
        .push(("message_range", Fault::Drop));
    world.submit(omid, other, queued_text(chat, "ready", None), Vec::new());
    world.settle();
    assert_eq!(world.texts(mina, chat), ["parent", "ready"]);
    assert_eq!(world.outbox_status(omid, edit), Some(&OutboxStatus::Queued));
    assert_eq!(
        world.outbox_status(omid, other),
        Some(&OutboxStatus::Attempting)
    );

    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    assert_eq!(
        world.outbox_status(omid, parent),
        Some(&OutboxStatus::Succeeded { seq: Some(seq) })
    );
    assert_eq!(
        world.outbox_status(omid, edit),
        Some(&OutboxStatus::Succeeded { seq: Some(seq + 2) })
    );
    assert_eq!(
        world.outbox_status(omid, other),
        Some(&OutboxStatus::Succeeded { seq: Some(seq + 1) })
    );
    assert_eq!(world.sent_frames(omid, "send"), 1);
    assert!(world.phones[mina].events.iter().any(|event| matches!(
        event, Event::Edited { target_seq, message }
            if *target_seq == seq && message.text.as_ref().is_some_and(|text| text.0 == "edited")
    )));
}

#[test]
fn the_outbox_reconciles_a_delete_by_its_signed_row_after_restart() {
    let (mut world, omid, _, chat) = pair();
    let local = tell(&mut world, omid, chat, "remove this");
    let target = world.sent_seq(omid, local).unwrap();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let job = id();
    world.phones[omid].frame_faults.push(("send", Fault::Lose));
    world.submit(
        omid,
        job,
        Command::Delete {
            chat,
            target: Pointer::Seq(target),
            remove: Vec::new(),
        },
        Vec::new(),
    );
    world.settle();
    let seq = world.hub_chat(chat).message_list.last().unwrap().seq;
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::Attempting)
    );
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::Succeeded { seq: Some(seq) })
    );
    assert_eq!(world.sent_frames(omid, "send"), 0);
    assert_eq!(
        world.phones[omid].archive[&(chat, seq)].kind,
        Some(Kind::Delete)
    );
    assert_eq!(world.phones[omid].archive[&(chat, target)].kind, None);
}

#[test]
fn the_outbox_keeps_an_unproven_send_without_repeating_it() {
    let (mut world, omid, mina, chat) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let job = id();
    world.phones[omid].frame_faults.push(("send", Fault::Drop));
    world.submit(
        omid,
        job,
        queued_text(chat, "lost attempt", None),
        Vec::new(),
    );
    world.settle();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::OutcomeUnknown)
    );
    assert!(!world.phones[omid].outbox_records[&job].completed);
    assert_eq!(world.sent_frames(omid, "send"), 0);
    assert!(world.texts(mina, chat).is_empty());
}

#[test]
fn the_outbox_keeps_a_chat_waiting_for_key_evidence_and_recovers_after_a_competing_commit() {
    let (mut world, omid, mina, chat) = pair();
    let self_chat = world.self_chat(world.account(omid));
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    world.advance(8 * DAY);
    let commits = commit_count(&world, chat);
    let waiting = id();
    world.phones[omid]
        .frame_faults
        .push(("commit", Fault::Drop));
    world.submit(
        omid,
        waiting,
        queued_text(chat, "after keys", None),
        Vec::new(),
    );
    world.settle();
    assert_eq!(commit_count(&world, chat), commits);

    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    assert_eq!(
        world.outbox_status(omid, waiting),
        Some(&OutboxStatus::Queued)
    );
    assert!(world.phones[omid].events.iter().any(|event| matches!(
        event, Event::Outbox { id, status: OutboxStatus::OutcomeUnknown, .. } if *id != waiting
    )));
    let unrelated = id();
    world.submit(
        omid,
        unrelated,
        queued_text(self_chat, "unrelated", None),
        Vec::new(),
    );
    world.settle();
    assert!(matches!(
        world.outbox_status(omid, unrelated),
        Some(OutboxStatus::Succeeded { .. })
    ));
    assert_eq!(
        world.outbox_status(omid, waiting),
        Some(&OutboxStatus::Queued)
    );
    assert!(world.texts(mina, chat).is_empty());

    let competing = tell(&mut world, mina, chat, "different valid commit");
    assert!(world.sent_seq(mina, competing).is_some());
    assert_eq!(commit_count(&world, chat), commits + 1);
    assert!(matches!(
        world.outbox_status(omid, waiting),
        Some(OutboxStatus::Succeeded { .. })
    ));
    assert!(
        world
            .texts(omid, chat)
            .contains(&"different valid commit".to_string())
    );
    assert_eq!(world.texts(mina, chat), ["after keys"]);
}

#[test]
fn the_outbox_recovers_a_saved_draft_and_preserves_a_concurrent_edit() {
    let (mut world, omid, _, chat) = pair();
    let other = world.log_in("omid");
    world.restore(other, OMID_WORDS);
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let draft = |text: &str| Command::Draft {
        chat,
        draft: Some(Draft {
            text: Secret(text.to_string()),
            reply: None,
            edit: None,
        }),
    };
    let first = id();
    world.phones[omid].frame_faults.push(("draft", Fault::Lose));
    world.submit(omid, first, draft("saved"), Vec::new());
    world.settle();
    assert_eq!(
        world.outbox_status(omid, first),
        Some(&OutboxStatus::Attempting)
    );
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    assert_eq!(
        world.outbox_status(omid, first),
        Some(&OutboxStatus::Succeeded { seq: None })
    );
    assert_eq!(world.sent_frames(omid, "draft"), 0);

    let second = id();
    world.phones[omid].frame_faults.push(("draft", Fault::Drop));
    world.submit(omid, second, draft("unanswered"), Vec::new());
    world.settle();
    world.command(other, draft("changed elsewhere"));
    world.settle();
    let current = world.hub_chat(chat).draft_list.clone();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    assert!(matches!(
        world.outbox_status(omid, second),
        Some(OutboxStatus::Failed { .. } | OutboxStatus::OutcomeUnknown)
    ));
    assert_eq!(world.hub_chat(chat).draft_list, current);
    assert_eq!(world.sent_frames(omid, "draft"), 0);
}

#[test]
fn the_outbox_recovers_saved_settings_and_does_not_repeat_a_stale_change() {
    let (mut world, omid, _, _) = pair();
    let other = world.log_in("omid");
    world.restore(other, OMID_WORDS);
    let account = world.account(omid);
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let setting = |value: &str| Command::Kv {
        set: vec![Setting {
            key: "theme".to_string(),
            value: json!(value),
        }],
        remove: Vec::new(),
    };
    let first = id();
    world.phones[omid]
        .frame_faults
        .push(("kv_set", Fault::Lose));
    world.submit(omid, first, setting("dark"), Vec::new());
    world.settle();
    assert_eq!(world.settings[&account].0, 1);
    assert_eq!(
        world.outbox_status(omid, first),
        Some(&OutboxStatus::Attempting)
    );
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    assert_eq!(
        world.outbox_status(omid, first),
        Some(&OutboxStatus::Succeeded { seq: None })
    );
    assert_eq!(world.sent_frames(omid, "kv_set"), 0);

    let second = id();
    world.phones[omid]
        .frame_faults
        .push(("kv_set", Fault::Drop));
    world.submit(omid, second, setting("light"), Vec::new());
    world.settle();
    world.offline(other);
    world.online(other);
    world.command(
        other,
        Command::Kv {
            set: Vec::new(),
            remove: vec!["theme".to_string()],
        },
    );
    world.settle();
    let current = world.settings[&account].clone();
    assert_eq!(current, (2, Vec::new()));
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    assert_eq!(
        world.outbox_status(omid, second),
        Some(&OutboxStatus::Failed {
            code: "kv_stale".to_string()
        })
    );
    assert_eq!(world.settings[&account], current);
    assert_eq!(world.sent_frames(omid, "kv_set"), 0);
}

#[test]
fn the_outbox_safely_retries_a_read_position_after_another_device_advances_it() {
    let (mut world, omid, mina, chat) = pair();
    let other = world.log_in("omid");
    world.restore(other, OMID_WORDS);
    let local = tell(&mut world, mina, chat, "first");
    let first = world.sent_seq(mina, local).unwrap();
    let local = tell(&mut world, mina, chat, "second");
    let second = world.sent_seq(mina, local).unwrap();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let position = |seq| Command::Seen {
        chat,
        up_to_seq: seq,
        topic: None,
        thread: None,
    };
    let job = id();
    world.phones[omid].frame_faults.push(("seen", Fault::Lose));
    world.submit(omid, job, position(first), Vec::new());
    world.settle();
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::Attempting)
    );
    world.command(other, position(second));
    world.settle();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::Succeeded { seq: None })
    );
    let account = world.account(omid);
    let mark = world
        .hub_chat(chat)
        .position_list
        .iter()
        .find(|mark| mark.account == account)
        .unwrap();
    assert_eq!(mark.seen_seq, Some(second));
}

#[test]
fn the_outbox_resumes_a_rest_result_saved_before_reopening() {
    let (mut world, omid, _, _) = pair();
    let other = world.person("another", MINA_WORDS);
    let account = world.account(other);
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let job = id();
    world.phones[omid].stall_event_store = true;
    world.submit(omid, job, Command::StartChat { account }, Vec::new());
    let (request, insert) = world.take_event_commit(omid);
    let result = world.phones[omid].commit_events(insert);
    world.input(omid, storage_reply(request, result));
    let (request, attempt) = world.take_event_commit(omid);
    assert_eq!(attempt.outbox_update[0].id, job);
    let result = world.phones[omid].commit_events(attempt);
    world.input(omid, storage_reply(request, result));
    let reply = loop {
        world.settle();
        let (request, transaction) = world.take_event_commit(omid);
        if transaction.inbox_insert.is_some() {
            break transaction;
        }
        assert!(transaction.snapshot.is_some());
        let result = world.phones[omid].commit_events(transaction);
        world.input(omid, storage_reply(request, result));
    };
    assert_eq!(
        reply.inbox_insert.as_ref().unwrap().priority,
        InboxPriority::Result
    );
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::Attempting)
    );
    assert!(matches!(
        world.phones[omid].commit_events(reply),
        EventStoreResult::Committed
    ));

    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let chat = world.phones[omid]
        .events
        .iter()
        .find_map(|event| match event {
            Event::Started {
                chat,
                account: peer,
            } if *peer == account => Some(*chat),
            _ => None,
        })
        .expect("replayed direct-chat result completes its initialization");
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::Succeeded { seq: None })
    );
    assert!(world.ready(omid, chat));
    assert!(world.phones[omid].inbox_records.is_empty());
}

#[test]
fn the_outbox_checks_server_state_after_an_unreadable_rest_success() {
    let (mut world, omid, _, _) = pair();
    let other = world.person("another", MINA_WORDS);
    let account = world.account(other);
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let job = id();
    let path = "POST /api/v1/chats";
    world.fail_rest(omid, path, RestFault::Unreadable);
    world.submit(omid, job, Command::StartChat { account }, Vec::new());
    world.settle();
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::OutcomeUnknown)
    );
    assert!(world.phones[omid].outbox_records.contains_key(&job));
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    world.advance(2 * SECOND);
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::Succeeded { seq: None })
    );
    assert_eq!(
        world.phones[omid]
            .asked_list
            .iter()
            .filter(|request| request.as_str() == path)
            .count(),
        1
    );
}

#[test]
fn the_outbox_requests_a_folder_id_online_and_keeps_it_through_reopen() {
    let (mut world, omid, _, chat) = pair();
    let omid = world.reopen_with_event_store(omid, false);
    world.settle();
    let job = id();
    let draft = id();
    world.input(
        omid,
        Input::Submit {
            id: job,
            command: Box::new(Command::Folders {
                folder_list: vec![
                    Folder {
                        id: Ulid::ZERO,
                        name: None,
                        chat_list: None,
                        pin_list: Vec::new(),
                    },
                    Folder {
                        id: draft,
                        name: Some(Secret("Later".to_string())),
                        chat_list: Some(vec![chat]),
                        pin_list: Vec::new(),
                    },
                ],
                default: draft,
            }),
            depends_on: Vec::new(),
            new_ids: vec![draft],
        },
    );
    world.settle();
    assert_eq!(world.outbox_status(omid, job), Some(&OutboxStatus::Queued));
    assert_eq!(world.sent_frames(omid, "folder_id"), 0);
    let omid = world.reopen_with_event_store(omid, true);
    world.phones[omid]
        .frame_faults
        .push(("chat_folders", Fault::Drop));
    world.settle();
    assert_eq!(world.sent_frames(omid, "folder_id"), 1);
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::Attempting)
    );

    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    assert_eq!(world.sent_frames(omid, "folder_id"), 0);
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::Succeeded { seq: None })
    );
    assert!(world.phones[omid].events.iter().any(|event| matches!(
        event, Event::Folders { folder_list, default }
            if *default != draft && folder_list.iter().any(|folder| folder.id == *default
                && folder.name.as_ref().is_some_and(|name| name.0 == "Later"))
    )));
}

#[test]
fn the_outbox_prompts_for_a_username_password_after_restart_and_after_refusal() {
    let (mut world, omid, _, _) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let job = id();
    let path = format!("PUT /api/v1/accounts/{}/names", world.account(omid));
    world.submit(
        omid,
        job,
        Command::SetNames {
            username: Some("changed".to_string()),
            display_name: None,
            password: Some(Secret("ignored".to_string())),
        },
        Vec::new(),
    );
    world.settle();
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::NeedsPassword)
    );
    assert!(!world.phones[omid].asked_list.contains(&path));

    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::NeedsPassword)
    );
    assert!(!world.phones[omid].asked_list.contains(&path));
    world.fail_rest(omid, &path, RestFault::Answer(401, "bad_password"));
    world.input(
        omid,
        Input::OutboxPassword {
            id: job,
            password: Secret("wrong".to_string()),
        },
    );
    world.settle();
    assert!(world.phones[omid].asked_list.contains(&path));
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::NeedsPassword)
    );

    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    assert_eq!(
        world.outbox_status(omid, job),
        Some(&OutboxStatus::NeedsPassword)
    );
    assert!(!world.phones[omid].asked_list.contains(&path));
}

#[test]
fn a_live_state_update_is_saved_before_display_and_survives_offline_reopen() {
    let (mut world, _, mina, chat) = pair();
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    world.phones[mina].stall_event_store = true;
    let options = ChatOptions {
        slow_mode: Some(30),
        ..ChatOptions::default()
    };
    let shown = Event::ChatOptions {
        chat,
        options: options.clone(),
    };
    world.push(
        mina,
        ServerFrame::ChatOptions {
            chat,
            options: options.clone(),
        },
    );
    world.settle();
    let (reply, insert) = world.take_event_commit(mina);
    assert_eq!(
        insert.inbox_insert.as_ref().unwrap().priority,
        InboxPriority::Update
    );
    assert!(!world.phones[mina].events.contains(&shown));
    let result = world.phones[mina].commit_events(insert);
    world.input(mina, storage_reply(reply, result));
    assert!(world.phones[mina].events.contains(&shown));
    world.phones[mina].stall_event_store = false;
    let topic = id();
    world.push(
        mina,
        ServerFrame::Topics {
            chat,
            topics: TopicsBody {
                on: true,
                topic_list: vec![topic],
            },
        },
    );
    world.settle();
    assert!(world.phones[mina].inbox_records.is_empty());

    let mina = world.reopen_with_event_store(mina, false);
    world.settle();
    assert_eq!(world.phones[mina].connects, 0);
    assert!(world.phones[mina].events.iter().any(|event| matches!(event,
        Event::ChatPreviews { chat_list, .. } if chat_list.iter().any(|item|
            item.chat == chat && item.options.as_ref() == Some(&options)
                && item.topics_on && item.topic_list == [topic]
                && item.topic_setting_list.iter().any(|entry|
                    entry.topic == topic && entry.options == TopicOptionsBody::default()))
    )));
}

fn stored_preview(world: &World, phone: usize, chat: Ulid) -> (&ChatItem, &PreviewContent) {
    world.phones[phone]
        .events
        .iter()
        .find_map(|event| {
            let Event::ChatPreviews {
                chat_list,
                preview_list,
            } = event
            else {
                return None;
            };
            let item = chat_list.iter().find(|item| item.chat == chat)?;
            let preview = preview_list.iter().find(|item| item.chat == chat)?;
            assert_eq!(item.last_content_seq, Some(preview.seq));
            Some((item, &preview.content))
        })
        .expect("saved chat preview")
}

#[test]
fn offline_previews_use_saved_edits_and_fall_back_after_deletion_or_hiding() {
    let (mut world, omid, mina, chat) = pair();
    let first = tell(&mut world, omid, chat, "first");
    let first = world.sent_seq(omid, first).unwrap();
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    world.advance(2 * SECOND);
    let latest = tell(&mut world, omid, chat, "latest");
    let seq = world.sent_seq(omid, latest).unwrap();
    let at = world.now;
    world.advance(SECOND);
    world.command(
        omid,
        Command::Edit {
            chat,
            target: Pointer::Seq(seq),
            text: Secret("edited".to_string()),
            files: Vec::new(),
            remove: Vec::new(),
        },
    );
    world.settle();

    let mut mina = world.reopen_with_event_store(mina, false);
    world.settle();
    let (item, content) = stored_preview(&world, mina, chat);
    assert_eq!(item.last_at, Some(at));
    assert!(matches!(content, PreviewContent::Message { message }
        if message.seq == seq && message.text.as_ref().is_some_and(|text| text.0 == "edited")));
    assert!(world.texts(mina, chat).is_empty());
    assert_eq!(world.phones[mina].connects, 0);

    let earlier = world.phones[mina].archive[&(chat, first)].server_saved_at;
    for hidden in [true, false] {
        let mut row = MessageFrame::hidden(chat, seq, Some(at));
        row.hidden = hidden;
        world.phones[mina].archive.insert((chat, seq), row);
        mina = world.reopen_with_event_store(mina, false);
        world.settle();
        let (item, content) = stored_preview(&world, mina, chat);
        assert_eq!(item.last_at, earlier);
        assert!(matches!(content, PreviewContent::Message { message }
            if message.seq == first && message.text.as_ref().is_some_and(|text| text.0 == "first")));
    }
}

#[test]
fn offline_previews_skip_script_results_and_capability_messages() {
    use keryx_core::client::{ScriptRequest, ScriptResult};

    let (mut world, omid, mina, chat) = pair();
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    world.advance(SECOND);
    let at = world.now;
    world.command(
        omid,
        Command::SendScriptRequest {
            chat,
            request: Box::new(ScriptRequest {
                api_version: 1,
                title: Secret("Find the invoice".to_string()),
                preview: Secret("Search the archive".to_string()),
                source: Secret("print(1)".to_string()),
                previous_request: None,
            }),
            reply: None,
        },
    );
    world.settle();
    let request = world.phones[mina]
        .events
        .iter()
        .find_map(|event| match event {
            Event::Message { message } if message.script_request.is_some() => Some(message.seq),
            _ => None,
        })
        .expect("opened script request");
    world.advance(SECOND);
    world.command(
        mina,
        Command::SendScriptResult {
            chat,
            result: Box::new(ScriptResult {
                request,
                status: "declined".to_string(),
                output: None,
                action_list: vec![],
            }),
        },
    );
    world.command(omid, Command::RequestScriptCapabilities { chat });
    world.settle();
    assert!(
        world.phones[mina]
            .archive
            .values()
            .any(|row| row.content_kind == Some(ContentKind::ScriptResult))
    );
    assert!(
        world.phones[mina]
            .archive
            .values()
            .any(|row| row.content_kind == Some(ContentKind::ScriptCapability))
    );

    let mina = world.reopen_with_event_store(mina, false);
    world.settle();
    let (item, content) = stored_preview(&world, mina, chat);
    assert_eq!(item.last_at, Some(at));
    assert!(matches!(content, PreviewContent::Message { message }
        if message.seq == request && message.script_request.as_ref().is_some_and(|script| script.title.0 == "Find the invoice")));
}

#[cfg(feature = "script")]
#[test]
fn script_request_search_matches_only_the_title_in_the_offline_archive() {
    use keryx_core::client::ScriptRequest;

    let (mut world, omid, mina, chat) = pair();
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    world.command(
        omid,
        Command::SendScriptRequest {
            chat,
            request: Box::new(ScriptRequest {
                api_version: 1,
                title: Secret("Invoice ۱۰".to_string()),
                preview: Secret("only_in_preview".to_string()),
                source: Secret("print('only_in_source')".to_string()),
                previous_request: None,
            }),
            reply: None,
        },
    );
    world.settle();
    let request = world.phones[mina]
        .events
        .iter()
        .find_map(|event| match event {
            Event::Message { message } if message.script_request.is_some() => Some(message.seq),
            _ => None,
        })
        .expect("script request saved");

    let mina = world.reopen_with_event_store(mina, false);
    world.settle();
    for (query, expected) in [
        ("invoice 10", true),
        ("only_in_preview", false),
        ("only_in_source", false),
    ] {
        world.phones[mina].events.clear();
        world.command(
            mina,
            Command::SearchMessages {
                text: Secret(query.to_string()),
            },
        );
        world.settle();
        let hits: Vec<_> = world.phones[mina]
            .events
            .iter()
            .filter_map(|event| match event {
                Event::MessageHits { hit_list, .. } => Some(hit_list.as_slice()),
                _ => None,
            })
            .flatten()
            .collect();
        if expected {
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].seq, request);
            assert_eq!(hits[0].matched.0, "Invoice ۱۰");
        } else {
            assert!(hits.is_empty(), "{query} matched a private script field");
        }
    }

    world.command(mina, Command::OpenChat { chat });
    world.settle();
    assert!(world.phones[mina].events.iter().any(|event| matches!(
        event, Event::Message { message } if message.seq == request && message.script_request.is_some()
    )));
    assert!(
        !world.phones[mina]
            .events
            .iter()
            .any(|event| matches!(event, Event::ScriptOffered { .. }))
    );
}

#[cfg(feature = "script")]
#[test]
fn an_offline_script_search_and_an_app_search_keep_separate_archive_reads() {
    let (mut world, omid, mina, chat) = pair();
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    tell(&mut world, omid, chat, "Invoice 10");
    let pickup = tell(&mut world, omid, chat, "Pickup confirmed");
    world.settle();
    let pickup = world.sent_seq(omid, pickup).unwrap();
    let mina = world.reopen_with_event_store(mina, false);
    world.settle();

    world.phones[mina].stall_event_store = true;
    world.command(
        mina,
        Command::SearchMessages {
            text: Secret("invoice".to_string()),
        },
    );
    let action = Ulid::from_bytes([32; 16]);
    world.input(
        mina,
        Input::ScriptSearch {
            id: action,
            text: Secret("pickup".to_string()),
        },
    );
    let read = |world: &mut World| {
        let Some(Output::EventStore { id, request }) = world.phones[mina].archive_work.pop_front()
        else {
            panic!("expected an archive read");
        };
        assert!(matches!(
            *request,
            EventStoreRequest::ScanRows { before: None, .. }
        ));
        let scanned = world.phones[mina].event_store_do(id, *request);
        (id, scanned)
    };
    let (app_id, app_page) = read(&mut world);
    let (script_id, script_page) = read(&mut world);
    assert_ne!(app_id, script_id);

    // Platform completion may arrive out of order. Neither read cancels or changes the other.
    world.input(mina, script_page);
    world.input(mina, app_page);
    assert!(world.phones[mina].events.iter().any(|event| matches!(
        event, Event::ScriptSearchHits { id, result: Some(page), code: None }
            if *id == action && !page.more && page.hit_list.len() == 1
                && page.hit_list[0].chat == chat && page.hit_list[0].seq == pickup
                && page.hit_list[0].snippet.0 == "Pickup confirmed"
    )));
    assert!(world.phones[mina].events.iter().any(|event| matches!(
        event, Event::MessageHits { text, hit_list, done: true, .. }
            if text.0 == "invoice" && hit_list.len() == 1 && hit_list[0].matched.0 == "Invoice"
    )));
}

#[test]
fn offline_previews_keep_unreadable_content_and_calls_leave_the_sort_time() {
    let (mut world, omid, mina, chat) = pair();
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    world.advance(SECOND);
    let note = tell(&mut world, omid, chat, "before the call");
    let seq = world.sent_seq(omid, note).unwrap();
    let at = world.now;
    let own = world.self_chat(world.account(mina));
    world.advance(SECOND);
    tell(&mut world, mina, own, "newer chat");
    world.advance(SECOND);
    let call = start_call(&mut world, omid, mina, chat);
    let mut end = world.call_event(chat, call, CallEventKind::End, world.device_of(omid), None);
    end.outcome = Some(keryx_core::protocol::CallOutcome::Missed);
    world.push(mina, ServerFrame::CallEvent(Box::new(end.clone())));
    world.settle();

    let mina = world.reopen_with_event_store(mina, false);
    world.settle();
    let (item, content) = stored_preview(&world, mina, chat);
    assert_eq!(item.last_at, Some(at));
    assert!(matches!(content, PreviewContent::Message { message }
        if message.seq == call && message.call_outcome == end.outcome));
    assert!(world.phones[mina].events.iter().any(|event| matches!(
        event, Event::ChatPreviews { chat_list, .. } if chat_list.first().is_some_and(|item| item.chat == own)
    )));
    assert!(!world.phones[mina].events.iter().any(|event| matches!(
        event, Event::Message { message } if message.chat == chat
    )));

    let archive = &mut world.phones[mina];
    archive.archive.remove(&(chat, call));
    archive
        .archive_problems
        .insert((chat, seq), Problem::BadSignature);
    let mina = world.reopen_with_event_store(mina, false);
    world.settle();
    let (item, content) = stored_preview(&world, mina, chat);
    assert_eq!(item.last_at, Some(at));
    assert_eq!(content, &PreviewContent::Unreadable);
}

fn group_for_rules(world: &mut World, owner: usize, chat: Ulid) -> Device {
    let [first, second] = &world.phones[owner].slots;
    let mut device = Device::import(first.as_deref(), second.as_deref())
        .unwrap()
        .device;
    device.new_chat_key(chat).unwrap();
    let profile = ChatProfilePlain {
        name: "rules group".to_string(),
        ..ChatProfilePlain::default()
    };
    let (sealed, signature) = device
        .seal_chat_profile(chat, None, &serde_json::to_vec(&profile).unwrap())
        .unwrap();
    let (key_epoch, key) = device.share_chat_key(chat).unwrap();
    let index = world.chat_index(chat).unwrap();
    let group = &mut world.chats[index];
    group.chat_type = ChatType::Group;
    group.profile = Some(ChatProfileItem {
        sealed: Bytes(sealed),
        signature: Bytes(signature.to_vec()),
        device: device.record().device,
        version: 1,
        key_epoch,
        key: Bytes(key),
    });
    device
}

#[test]
fn a_topic_reuses_the_saved_profile_after_a_lost_reply_and_marks_its_rules_once() {
    let (mut world, owner, _, chat) = pair();
    let reader = group_for_rules(&mut world, owner, chat);
    let owner = world.reopen_with_event_store(owner, true);
    world.settle();
    let job = id();
    let topic = id();
    let command = Command::CreateTopic {
        chat,
        topic,
        name: "Planning".to_string(),
        bio: None,
        link_list: Vec::new(),
        rules: Some("Keep drafts here".to_string()),
        options: TopicOptionsBody {
            hidden: true,
            ..Default::default()
        },
    };
    world.phones[owner]
        .frame_faults
        .push(("create_topic", Fault::Lose));
    world.submit(owner, job, command, Vec::new());
    world.settle();
    assert_eq!(
        world.outbox_status(owner, job),
        Some(&OutboxStatus::Attempting)
    );
    assert!(world.phones[owner].rules_seen.is_empty());
    let saved = world.topic_attempts[0].clone();
    assert_eq!((saved.chat, saved.topic), (chat, topic));
    assert!(saved.options.hidden);
    let plain = reader
        .open_chat_profile(chat, Some(topic), &saved.profile.sealed.0)
        .unwrap();
    let profile: TopicProfilePlain = serde_json::from_slice(&plain).unwrap();
    assert_eq!(profile.name.as_deref(), Some("Planning"));
    assert_eq!(profile.rules.as_deref(), Some("Keep drafts here"));

    let owner = world.reopen_with_event_store(owner, true);
    world.settle();
    assert_eq!(world.topic_attempts, [saved.clone(), saved]);
    assert_eq!(
        world.outbox_status(owner, job),
        Some(&OutboxStatus::Succeeded { seq: None })
    );
    assert_eq!(
        world.phones[owner].rules_seen,
        [RulesSeen {
            chat,
            topic: Some(topic)
        }]
    );
}

#[test]
fn confirmed_rules_are_saved_with_completion_and_refused_rules_leave_no_marker() {
    let (mut world, omid, _, chat) = pair();
    group_for_rules(&mut world, omid, chat);
    let topic = id();
    let index = world.chat_index(chat).unwrap();
    world.chats[index].topics.push(TopicItem {
        topic,
        options: TopicOptionsBody::default(),
        mod_list: Vec::new(),
        profile: None,
    });
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let job = id();
    let command = Command::TopicProfile {
        chat,
        topic,
        bio: None,
        link_list: Vec::new(),
        rules: Some("Be kind".to_string()),
    };
    world.phones[omid]
        .frame_faults
        .push(("topic_profile", Fault::Refuse("no_permission")));
    world.submit(omid, job, command.clone(), Vec::new());
    world.settle();
    assert!(world.phones[omid].rules_seen.is_empty());
    assert!(matches!(
        world.outbox_status(omid, job),
        Some(OutboxStatus::Failed { .. })
    ));
    let accepted = id();
    world.submit(omid, accepted, command, Vec::new());
    world.settle();
    assert_eq!(
        world.outbox_status(omid, accepted),
        Some(&OutboxStatus::Succeeded { seq: None })
    );
    let omid = world.reopen_with_event_store(omid, false);
    world.settle();
    assert_eq!(
        world.phones[omid].rules_seen,
        [RulesSeen {
            chat,
            topic: Some(topic)
        }]
    );
    assert!(world.phones[omid].outbox_records[&accepted].completed);
}

#[test]
fn recovered_rules_require_the_exact_saved_attempt() {
    for signed_by_this_device in [true, false] {
        let (mut world, omid, mina, chat) = pair();
        let signing = group_for_rules(&mut world, omid, chat);
        let omid = world.reopen_with_event_store(omid, true);
        world.settle();
        let job = id();
        let rules = Some("Be kind".to_string());
        world.phones[omid]
            .frame_faults
            .push(("chat_profile", Fault::Lose));
        world.submit(
            omid,
            job,
            Command::ChatProfile {
                chat,
                name: "rules group".to_string(),
                bio: None,
                link_list: Vec::new(),
                rules: rules.clone(),
            },
            Vec::new(),
        );
        world.settle();
        assert!(world.phones[omid].rules_seen.is_empty());
        if !signed_by_this_device {
            let [first, second] = &world.phones[mina].slots;
            let mut other = Device::import(first.as_deref(), second.as_deref())
                .unwrap()
                .device;
            other.set_chat_key(chat, *signing.chat_key(chat).unwrap());
            let profile = ChatProfilePlain {
                name: "rules group".to_string(),
                rules,
                ..ChatProfilePlain::default()
            };
            let (sealed, signature) = other
                .seal_chat_profile(chat, None, &serde_json::to_vec(&profile).unwrap())
                .unwrap();
            let index = world.chat_index(chat).unwrap();
            let item = world.chats[index].profile.as_mut().unwrap();
            item.sealed = Bytes(sealed);
            item.signature = Bytes(signature.to_vec());
            item.device = other.record().device;
            item.version += 1;
        }
        let omid = world.reopen_with_event_store(omid, true);
        world.settle();
        assert_eq!(
            world.outbox_status(omid, job),
            Some(&OutboxStatus::Succeeded { seq: None })
        );
        let seen = &world.phones[omid].rules_seen;
        assert_eq!(
            seen.contains(&RulesSeen { chat, topic: None }),
            signed_by_this_device
        );
        assert_eq!(world.sent_frames(omid, "chat_profile"), 0);
    }
}

#[test]
fn a_topic_visibility_change_resumes_full_archive_sync_after_restart() {
    let (mut world, omid, mina, chat) = pair();
    let local = tell(&mut world, omid, chat, "previously visible");
    let seq = world.sent_seq(omid, local).unwrap();
    let topic = id();
    world.advance(2 * SECOND);
    let own = world.self_chat(world.account(mina));
    tell(&mut world, mina, own, "advance beyond the overlap");
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    assert!(
        world.now
            > world.phones[mina].archive[&(chat, seq)]
                .server_saved_at
                .unwrap()
                + SECOND
    );

    let index = world.chat_index(chat).unwrap();
    let hidden = MessageFrame::hidden(
        chat,
        seq,
        world.chats[index].message_list[seq as usize - 1].server_saved_at,
    );
    world.chats[index].message_list[seq as usize - 1] = hidden.clone();
    world.phones[mina].frame_faults.push(("sync", Fault::Drop));
    world.push(
        mina,
        ServerFrame::Topic {
            chat,
            item: Box::new(TopicItem {
                topic,
                options: TopicOptionsBody {
                    hidden: true,
                    ..TopicOptionsBody::default()
                },
                mod_list: Vec::new(),
                profile: None,
            }),
        },
    );
    world.settle();
    assert!(world.phones[mina].inbox_records.is_empty());
    assert!(!world.phones[mina].archive[&(chat, seq)].hidden);

    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    assert_eq!(world.sent_frames(mina, "sync"), 2);
    assert_eq!(world.phones[mina].archive[&(chat, seq)], hidden);
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    assert_eq!(world.sent_frames(mina, "sync"), 1);
}

#[test]
fn a_live_added_topic_is_refreshed_when_visibility_is_lost_during_disconnection() {
    let (mut world, omid, mina, chat) = pair();
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    let topic = id();
    world.push(
        mina,
        ServerFrame::Topics {
            chat,
            topics: TopicsBody {
                on: true,
                topic_list: vec![topic],
            },
        },
    );
    world.settle();

    let local = tell(&mut world, omid, chat, "previously visible");
    let seq = world.sent_seq(omid, local).unwrap();
    world.advance(2 * SECOND);
    let own = world.self_chat(world.account(mina));
    tell(&mut world, mina, own, "advance beyond the overlap");
    assert!(!world.phones[mina].archive[&(chat, seq)].hidden);
    world.offline(mina);

    let index = world.chat_index(chat).unwrap();
    let row = &mut world.chats[index].message_list[seq as usize - 1];
    let hidden = MessageFrame::hidden(chat, seq, row.server_saved_at);
    *row = hidden.clone();
    let syncs = world.sent_frames(mina, "sync");
    world.phones[mina].network = true;
    world.command(mina, Command::NetworkBack);
    let chat_list = loop {
        if let Some(ServerFrame::Chats { chat_list, .. }) = world.phones[mina].inbox.front_mut() {
            break chat_list;
        }
        assert!(world.step_one(mina), "expected a sync page");
    };
    let item = chat_list.iter_mut().find(|item| item.chat == chat).unwrap();
    item.chat_type = ChatType::Group;
    item.topics_on = true;
    item.topic_list = vec![topic];
    item.topic_setting_list.clear();
    world.settle();

    assert_eq!(world.sent_frames(mina, "sync"), syncs + 2);
    assert_eq!(world.phones[mina].archive[&(chat, seq)], hidden);
}

#[test]
fn a_live_send_reply_waits_for_the_inbox_write_before_resolving_its_attempt() {
    let (mut world, omid, _, chat) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    world.phones[omid].stall_event_store = true;
    let local = tell(&mut world, omid, chat, "written once");
    let seq = world.hub_chat(chat).message_list.len() as u64;
    assert_eq!(world.sent_seq(omid, local), None);
    let (reply, insert) = world.take_event_commit(omid);
    assert_eq!(
        insert.inbox_insert.as_ref().unwrap().priority,
        InboxPriority::Result
    );
    let result = world.phones[omid].commit_events(insert);
    world.input(omid, storage_reply(reply, result));
    world.phones[omid].stall_event_store = false;
    world.settle();
    assert_eq!(world.sent_seq(omid, local), Some(seq));
    assert_eq!(
        world.phones[omid].archive[&(chat, seq)],
        world.hub_chat(chat).message_list[seq as usize - 1]
    );
    assert!(world.phones[omid].inbox_records.is_empty());
}

#[test]
fn a_permanent_unreadable_row_advances_receipt_only_with_its_archived_problem() {
    let (mut world, omid, mina, chat) = pair();
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    world.offline(omid);
    let received = world.sent_frames(mina, "received");
    world.phones[mina].stall_event_store = true;
    let seq = world.append(MessageFrame {
        kind: Some(Kind::Content),
        content_kind: Some(ContentKind::Text),
        ..wiped(chat, 0, world.now)
    });
    world.settle();
    let (reply, insert) = world.take_event_commit(mina);
    let result = world.phones[mina].commit_events(insert);
    world.input(mina, storage_reply(reply, result));
    let (reply, complete) = world.take_event_commit(mina);
    let archive = complete
        .archive
        .as_ref()
        .unwrap_or_else(|| panic!("{complete:?}"));
    assert_eq!(archive.message_list[0].seq, seq);
    assert_eq!(
        archive.message_problem_list,
        [ArchiveProblem {
            chat,
            seq,
            problem: Some(Problem::Malformed)
        }]
    );
    assert_eq!(world.sent_frames(mina, "received"), received);
    let result = world.phones[mina].commit_events(complete);
    world.input(mina, storage_reply(reply, result));
    world.phones[mina].stall_event_store = false;
    world.settle();
    assert_eq!(world.sent_frames(mina, "received"), received + 1);

    let mina = world.reopen_with_event_store(mina, false);
    world.settle();
    world.command(mina, Command::OpenChat { chat });
    world.settle();
    assert!(world.phones[mina].events.iter().any(|event| matches!(event,
        Event::Message { message } if message.chat == chat && message.seq == seq && message.problem == Some(Problem::Malformed)
    )));

    world.online(mina);
    world.push(
        mina,
        ServerFrame::Message(Box::new(MessageFrame::hidden(chat, seq, Some(world.now)))),
    );
    world.settle();
    assert!(world.phones[mina].archive[&(chat, seq)].hidden);
    assert!(
        !world.phones[mina]
            .archive_problems
            .contains_key(&(chat, seq))
    );
}

#[test]
fn history_waits_for_key_recovery_and_a_later_sync_clears_a_missing_key() {
    let (mut world, omid, mina, chat) = pair();
    let local = tell(&mut world, mina, chat, "history from before the join");
    let seq = world.sent_seq(mina, local).unwrap();
    let account = world.account(omid);
    let second = world.phone(Auth::Token);
    world.phones[second].client = Client::with_storage(
        Auth::Token,
        platform(),
        StorageScope {
            hostname: "chat.example".to_string(),
            account,
        },
    );
    world.input(
        second,
        Input::StartStorage {
            resume: false,
            token: None,
        },
    );
    world.settle();
    world.command(
        second,
        Command::LogIn {
            username: "omid".to_string(),
            password: Secret("a long enough password".to_string()),
            captcha: None,
        },
    );
    world.settle();
    assert!(
        world.phones[second]
            .events
            .contains(&Event::NeedWords { restore: true })
    );
    let wraps = format!("GET /api/v1/chats/{chat}/wraps");
    world.fail_rest(second, &wraps, RestFault::Answer(503, "unavailable"));
    world.restore(second, OMID_WORDS);
    assert!(!world.phones[second].inbox_records.is_empty());
    assert!(!world.phones[second].archive.contains_key(&(chat, seq)));
    assert!(problems(&world, second, chat).is_empty());

    world.fail_rest(second, &wraps, RestFault::Unreadable);
    world.advance(2 * SECOND);
    assert_eq!(
        world.phones[second].archive_problems[&(chat, seq)],
        Problem::MissingKey
    );
    let message = &world.phones[second].archive[&(chat, seq)];
    let epoch = message.epoch.unwrap();
    let wrapped = world
        .hub_chat(chat)
        .wrap_list
        .iter()
        .find(|wrap| wrap.account == account && wrap.epoch == epoch)
        .unwrap();
    let [first, second_slot] = &world.phones[second].slots;
    let mut device = Device::import(first.as_deref(), second_slot.as_deref())
        .unwrap()
        .device;
    // Restore this epoch's key while keeping the snapshot's receive position and problem index.
    device
        .unwrap_history(
            &derive(OMID_WORDS).unwrap(),
            chat,
            epoch,
            &wrapped.wrapped.0,
        )
        .unwrap();
    let snapshot = device.export().unwrap();
    world.phones[second].slots[usize::from(snapshot.slot)] = Some(snapshot.bytes.to_vec());
    let second = world.reopen_with_event_store(second, true);
    world.settle();
    assert_eq!(world.texts(second, chat), ["history from before the join"]);
    assert!(
        !world.phones[second]
            .archive_problems
            .contains_key(&(chat, seq))
    );
}

#[test]
fn a_refused_sync_is_reported_and_runs_again_on_the_next_connection() {
    let (mut world, omid, mina, chat) = pair();
    // A first reconnect pages the self chat's notice, so the pages below are this chat's alone.
    world.cut(mina);
    world.advance(2 * SECOND);
    world.offline(mina);
    tell(&mut world, omid, chat, "one");
    tell(&mut world, omid, chat, "two");
    world.phones[mina]
        .frame_faults
        .push(("sync", Fault::Refuse("internal")));
    world.online(mina);
    assert_eq!(error_count(&world, mina, "internal"), 1);
    // Nothing came, not even the chat list.
    assert!(world.texts(mina, chat).is_empty());
    world.cut(mina);
    world.advance(2 * SECOND);
    assert_eq!(world.texts(mina, chat), vec!["one", "two"]);
    assert_eq!(error_count(&world, mina, "internal"), 1);
}

#[test]
fn a_reloaded_device_behind_on_keys_catches_up_through_its_sync() {
    let (mut world, omid, mina, chat) = pair();
    world.offline(mina);
    world.advance(8 * DAY);
    let mut expected = Vec::new();
    for n in 0..60 {
        let text = format!("k{n}");
        tell(&mut world, omid, chat, &text);
        expected.push(text);
    }
    // Read on her other device, so this one starts at the newest and has to look back.
    world.seen_elsewhere(mina, chat);
    let mina = world.reload(mina);
    world.settle();
    // The commit and the messages after it span more than one page.
    assert!(world.sent_frames(mina, "sync") >= 2);
    assert!(world.errors(mina).is_empty(), "{:?}", world.errors(mina));
    // The `sync` opened all of them on its way.
    assert_eq!(world.texts(mina, chat), expected);
    tell(&mut world, mina, chat, "caught up");
    assert_eq!(world.texts(omid, chat), vec!["caught up"]);
}

#[test]
fn a_refused_sync_after_a_reload_is_reported_and_runs_again_on_the_next_connection() {
    let (mut world, omid, mina, chat) = pair();
    world.offline(mina);
    world.advance(8 * DAY);
    tell(&mut world, omid, chat, "rotated");
    world.seen_elsewhere(mina, chat);
    let mina = world.reload(mina);
    world.phones[mina]
        .frame_faults
        .push(("sync", Fault::Refuse("internal")));
    world.settle();
    assert_eq!(error_count(&world, mina, "internal"), 1);
    // Nothing came, so the key change and the text wait.
    assert!(world.texts(mina, chat).is_empty());
    world.cut(mina);
    world.advance(2 * SECOND);
    world.command(mina, Command::OpenChat { chat });
    world.settle();
    assert_eq!(world.texts(mina, chat), vec!["rotated"]);
    assert_eq!(error_count(&world, mina, "internal"), 1);
}

fn unknown_message(world: &World, chat: Ulid) -> MessageFrame {
    MessageFrame {
        hidden: false,
        thread_seq: None,
        topic: None,
        chat,
        seq: 0,
        device: Some(Ulid::from_bytes([9; 16])),
        kind: Some(Kind::Content),
        content_kind: Some(ContentKind::Text),
        encrypted: Some(true),
        epoch: Some(0),
        pointer_seq: None,
        client_sent_at: Some(world.now),
        server_saved_at: Some(world.now),
        body: Some(Bytes(vec![1, 2, 3])),
        signature: Some(Bytes(vec![4; 64])),
    }
}

fn problems(world: &World, phone: usize, chat: Ulid) -> Vec<Problem> {
    let mut list = Vec::new();
    for event in &world.phones[phone].events {
        if let Event::Message { message } = event
            && message.chat == chat
            && let Some(problem) = message.problem
        {
            list.push(problem);
        }
    }
    list
}

#[test]
fn a_registration_whose_answer_was_lost_is_picked_up_when_it_goes_again() {
    let mut world = World::new();
    let omid = world.sign_up("omid");
    world.fail_rest(omid, "POST /api/v1/devices", RestFault::Lose);
    world.command(
        omid,
        Command::SetWords {
            words: Secret(OMID_WORDS.to_string()),
        },
    );
    world.settle();
    assert!(world.phones[omid].client.device().is_none());
    world.advance(2 * SECOND);
    let own = world.self_chat(world.account(omid));
    assert!(world.ready(omid, own), "{:?}", world.errors(omid));
    assert_eq!(world.asked(omid, "POST /api/v1/devices"), 2);
    assert_eq!(world.live_devices(world.account(omid)), 1);
    assert!(world.errors(omid).is_empty(), "{:?}", world.errors(omid));
}

#[test]
fn a_device_id_that_expired_while_nothing_answered_is_replaced() {
    let mut world = World::new();
    let omid = world.sign_up("omid");
    world.fail_rest(omid, "POST /api/v1/devices", RestFault::Answer(0, ""));
    world.command(
        omid,
        Command::SetWords {
            words: Secret(OMID_WORDS.to_string()),
        },
    );
    world.settle();
    world.issued.clear();
    world.advance(2 * SECOND);
    let own = world.self_chat(world.account(omid));
    assert!(world.ready(omid, own), "{:?}", world.errors(omid));
    assert_eq!(world.asked(omid, "POST /api/v1/devices/id"), 2);
    assert!(world.errors(omid).is_empty(), "{:?}", world.errors(omid));
}

#[test]
fn other_words_for_an_account_that_has_its_keys_are_refused() {
    let mut world = World::new();
    world.person("omid", OMID_WORDS);
    let second = world.log_in("omid");
    world.command(
        second,
        Command::SetWords {
            words: Secret(MINA_WORDS.to_string()),
        },
    );
    world.settle();
    assert_eq!(world.errors(second), vec!["keys_set"]);
    assert!(world.phones[second].client.device().is_none());
    assert_eq!(world.asked(second, "POST /api/v1/devices/id"), 0);
}

#[test]
fn a_group_chat_with_no_group_info_is_not_joined_and_what_waited_fails() {
    let (mut world, omid, mina, _) = pair();
    let account_list = vec![world.account(omid), world.account(mina)];
    let empty = world.new_chat(ChatType::Group, account_list);
    world.cut(mina);
    let local = world.say(mina, empty, "lost");
    world.advance(2 * SECOND);
    assert_eq!(world.failed(mina, local).as_deref(), Some("not_joined"));
    assert!(!world.ready(mina, empty));
    assert_eq!(
        world.asked(mina, &format!("GET /api/v1/chats/{empty}/group_info")),
        1
    );
}

#[test]
fn a_self_chat_with_no_group_info_is_started_again_by_a_new_device() {
    let mut world = World::new();
    let omid = world.person("omid", OMID_WORDS);
    let own = world.self_chat(world.account(omid));
    let index = world.chat_index(own).unwrap();
    world.chats[index].group_info = None;
    world.chats[index].epoch = None;
    let second = world.log_in("omid");
    world.restore(second, OMID_WORDS);
    assert!(world.ready(second, own), "{:?}", world.errors(second));
    assert!(world.hub_chat(own).group_info.is_some());
}

#[test]
fn a_start_with_no_key_package_for_the_other_person_fails_and_can_be_tried_again() {
    let mut world = World::new();
    let omid = world.person("omid", OMID_WORDS);
    let mina = world.person("mina", MINA_WORDS);
    let mina_device = world.device_of(mina);
    world.packages.retain(|(owner, _)| *owner != mina_device);
    let account = world.account(mina);
    world.command(omid, Command::StartChat { account });
    world.settle();
    assert_eq!(world.errors(omid), vec!["no_key_packages"]);
    let chat = world.direct_chat(world.account(omid), account).unwrap();
    assert!(!world.ready(omid, chat));
    // Mina's next connection tops her packages up. Opening the existing chat initializes it.
    world.cut(mina);
    world.advance(2 * SECOND);
    world.command(omid, Command::OpenChat { chat });
    world.settle();
    assert!(world.ready(omid, chat), "{:?}", world.errors(omid));
    assert!(world.ready(mina, chat), "{:?}", world.errors(mina));
}

#[test]
fn a_start_goes_ahead_when_this_accounts_other_devices_have_no_key_package_left() {
    let mut world = World::new();
    let omid = world.person("omid", OMID_WORDS);
    let second = world.log_in("omid");
    world.restore(second, OMID_WORDS);
    let mina = world.person("mina", MINA_WORDS);
    let (first_device, second_device) = (world.device_of(omid), world.device_of(second));
    world
        .packages
        .retain(|(owner, _)| *owner != first_device && *owner != second_device);
    let chat = world.start(omid, mina);
    assert!(!world.ready(second, chat));
    // The other device joins by itself on its next connection.
    world.cut(second);
    world.advance(2 * SECOND);
    assert!(world.ready(second, chat), "{:?}", world.errors(second));
    tell(&mut world, mina, chat, "to both");
    assert_eq!(world.texts(omid, chat), vec!["to both"]);
    assert_eq!(world.texts(second, chat), vec!["to both"]);
}

#[test]
fn a_refused_device_list_shows_what_waited_for_it_as_from_an_unknown_device() {
    let (mut world, _, mina, chat) = pair();
    world.fail_rest(
        mina,
        &format!("GET /api/v1/chats/{chat}/devices"),
        RestFault::Answer(403, "not_member"),
    );
    let message = unknown_message(&world, chat);
    world.append(message);
    world.settle();
    assert_eq!(problems(&world, mina, chat), vec![Problem::UnknownDevice]);
    assert_eq!(world.errors(mina), vec!["not_member"]);
}

#[test]
fn logging_in_again_on_a_device_ended_meanwhile_wipes_it_and_asks_for_the_words() {
    let mut world = World::new();
    let omid = world.person("omid", OMID_WORDS);
    world.fail_rest(
        omid,
        "POST /api/v1/key_packages",
        RestFault::Answer(401, "unauthorized"),
    );
    world.cut(omid);
    world.advance(2 * SECOND);
    assert!(has_login(&world, omid));
    world.end_device(world.device_of(omid), vec![9; 64]);
    world.command(
        omid,
        Command::LogIn {
            username: "omid".to_string(),
            password: Secret("a long enough password".to_string()),
            captcha: None,
        },
    );
    world.settle();
    assert!(world.phones[omid].wiped);
    assert!(
        world.phones[omid]
            .events
            .contains(&Event::NeedWords { restore: true })
    );
    assert!(world.phones[omid].client.device().is_none());
}

#[test]
fn a_key_change_refused_for_good_fails_what_waited_and_the_next_send_tries_again() {
    let (mut world, omid, mina, chat) = pair();
    world.advance(8 * DAY);
    world.phones[omid]
        .frame_faults
        .push(("commit", Fault::Refuse("forbidden")));
    let first = tell(&mut world, omid, chat, "refused");
    assert_eq!(world.failed(omid, first).as_deref(), Some("forbidden"));
    assert_eq!(world.errors(omid), vec!["forbidden"]);
    let second = tell(&mut world, omid, chat, "goes");
    assert!(world.sent_seq(omid, second).is_some());
    assert_eq!(world.texts(mina, chat), vec!["goes"]);
}

#[test]
fn a_key_change_whose_state_cannot_be_saved_is_never_sent() {
    let (mut world, omid, mina, chat) = pair();
    world.advance(8 * DAY);
    let commits = world.sent_frames(omid, "commit");
    world.phones[omid].failing_saves = 1;
    let first = tell(&mut world, omid, chat, "unsaved");
    assert_eq!(world.failed(omid, first).as_deref(), Some("save_failed"));
    assert_eq!(world.sent_frames(omid, "commit"), commits);
    assert_eq!(world.errors(omid), vec!["save_failed"]);
    let second = tell(&mut world, omid, chat, "saved");
    assert!(world.sent_seq(omid, second).is_some());
    assert_eq!(world.texts(mina, chat), vec!["saved"]);
}

#[test]
fn a_start_whose_group_info_is_refused_fails_and_starting_again_works() {
    let mut world = World::new();
    let omid = world.person("omid", OMID_WORDS);
    let mina = world.person("mina", MINA_WORDS);
    world.phones[omid]
        .frame_faults
        .push(("group_info", Fault::Refuse("internal")));
    let account = world.account(mina);
    world.command(omid, Command::StartChat { account });
    world.settle();
    assert_eq!(world.errors(omid), vec!["internal"]);
    let chat = world.direct_chat(world.account(omid), account).unwrap();
    assert!(!world.ready(omid, chat));
    assert!(!world.ready(mina, chat));
    world.command(omid, Command::StartChat { account });
    world.settle();
    assert!(world.ready(omid, chat), "{:?}", world.errors(omid));
    assert!(world.ready(mina, chat), "{:?}", world.errors(mina));
    tell(&mut world, omid, chat, "started");
    assert_eq!(world.texts(mina, chat), vec!["started"]);
}

#[test]
fn a_start_whose_first_wraps_are_refused_goes_on_to_add_the_other_person() {
    let mut world = World::new();
    let omid = world.person("omid", OMID_WORDS);
    let mina = world.person("mina", MINA_WORDS);
    world.phones[omid]
        .frame_faults
        .push(("wraps", Fault::Refuse("internal")));
    let account = world.account(mina);
    world.command(omid, Command::StartChat { account });
    world.settle();
    assert_eq!(world.errors(omid), vec!["internal"]);
    let chat = world.direct_chat(world.account(omid), account).unwrap();
    assert!(world.ready(omid, chat), "{:?}", world.errors(omid));
    assert!(world.ready(mina, chat), "{:?}", world.errors(mina));
    tell(&mut world, omid, chat, "started");
    assert_eq!(world.texts(mina, chat), vec!["started"]);
    // A device of Mina's restoring later still opens it, from the wraps the adding commit carried.
    let second = world.log_in("mina");
    world.restore(second, MINA_WORDS);
    world.command(second, Command::OpenChat { chat });
    world.settle();
    assert_eq!(world.texts(second, chat), vec!["started"]);
}

#[test]
fn a_refused_seen_is_reported_once_and_not_sent_again() {
    let (mut world, _, mina, chat) = pair();
    world.command(
        mina,
        Command::Seen {
            thread: None,
            topic: None,
            chat,
            up_to_seq: 99,
        },
    );
    world.settle();
    assert_eq!(world.errors(mina), vec!["bad_seen"]);
    let seen = world.sent_frames(mina, "seen");
    world.cut(mina);
    world.advance(2 * SECOND);
    assert_eq!(world.sent_frames(mina, "seen"), seen);
    assert_eq!(world.errors(mina), vec!["bad_seen"]);
}

#[test]
fn older_pages_load_from_the_archive_until_the_first_message_even_offline() {
    let (mut world, omid, mina, chat) = pair();
    let mut expected = Vec::new();
    for n in 0..70 {
        let text = format!("o{n}");
        tell(&mut world, omid, chat, &text);
        expected.push(text);
    }
    world.advance(2 * SECOND);
    tell(&mut world, omid, chat, "later");
    expected.push("later".to_string());
    world.see_all(mina, chat);
    let mina = world.reload(mina);
    world.settle();
    // The reload's `sync` brought only the second before its last kept row.
    assert_eq!(world.texts(mina, chat), vec!["later"]);
    world.command(mina, Command::OpenChat { chat });
    world.settle();
    assert_eq!(world.texts(mina, chat), expected[21..].to_vec());
    world.offline(mina);
    world.command(mina, Command::LoadOlder { chat });
    world.settle();
    assert_eq!(world.texts(mina, chat), expected);
    world.online(mina);
    world.command(mina, Command::LoadOlder { chat });
    world.settle();
    let mut loaded = Vec::new();
    for event in &world.phones[mina].events {
        if let Event::PageLoaded { has_older, .. } = event {
            loaded.push(*has_older);
        }
    }
    assert_eq!(loaded.last(), Some(&false));
    assert!(world.errors(mina).is_empty(), "{:?}", world.errors(mina));
}

#[test]
fn edits_and_deletes_reach_the_other_side_and_a_deleted_message_stays_removed() {
    let (mut world, omid, mina, chat) = pair();
    // The edit points at a message still waiting for its sequence id.
    world.phones[omid].frame_faults.push(("send", Fault::Lose));
    let first = world.say(omid, chat, "one");
    world.command(
        omid,
        Command::Edit {
            chat,
            target: Pointer::Local(first),
            text: Secret("uno".to_string()),
            files: Vec::new(),
            remove: Vec::new(),
        },
    );
    world.settle();
    world.cut(omid);
    world.advance(2 * SECOND);
    let seq = world.sent_seq(omid, first).unwrap();
    let mut edited = Vec::new();
    for event in &world.phones[mina].events {
        if let Event::Edited {
            message,
            target_seq,
        } = event
        {
            edited.push((*target_seq, message.text.as_ref().unwrap().0.clone()));
        }
    }
    assert_eq!(edited, vec![(seq, "uno".to_string())]);
    world.command(
        omid,
        Command::Delete {
            chat,
            target: Pointer::Seq(seq),
            remove: Vec::new(),
        },
    );
    world.settle();
    let mut deleted = Vec::new();
    for event in &world.phones[mina].events {
        if let Event::Deleted { target_seq, .. } = event {
            deleted.push(*target_seq);
        }
    }
    assert_eq!(deleted, vec![seq]);
    world.see_all(mina, chat);
    let mina = world.reload(mina);
    world.settle();
    world.command(mina, Command::OpenChat { chat });
    world.settle();
    let mut removed = Vec::new();
    for event in &world.phones[mina].events {
        if let Event::Removed { seq, .. } = event {
            removed.push(*seq);
        }
    }
    // Shown by the reload's `sync`, then again when the chat opened from the archive.
    removed.sort_unstable();
    removed.dedup();
    assert_eq!(removed, vec![seq, seq + 1]);
    assert!(world.texts(mina, chat).is_empty());
}

#[test]
fn a_reaction_is_one_known_emoji_on_a_message_inside_its_encryption_and_waits_for_its_target() {
    let (mut world, omid, mina, chat) = pair();
    // The reaction points at a message still waiting for its sequence id, and its emoji is typed
    // without the variation selector, so it goes as the crate writes it.
    world.phones[omid].frame_faults.push(("send", Fault::Lose));
    let first = world.say(omid, chat, "one");
    world.command(
        omid,
        Command::SendReaction {
            chat,
            emoji: "\u{2764}".to_string(),
            on: Pointer::Local(first),
            topic: None,
            thread: None,
        },
    );
    world.settle();
    world.cut(omid);
    world.advance(2 * SECOND);
    let seq = world.sent_seq(omid, first).unwrap();
    let mut pending = Vec::new();
    for event in &world.phones[omid].events {
        if let Event::Pending {
            content_kind: Some(ContentKind::Reaction),
            target,
            emoji,
            ..
        } = event
        {
            pending.push((*target, emoji.clone()));
        }
    }
    assert_eq!(
        pending,
        vec![(
            Some(Pointer::Local(first)),
            Some("\u{2764}\u{fe0f}".to_string())
        )]
    );
    let mut reactions = Vec::new();
    for event in &world.phones[mina].events {
        if let Event::Message { message } = event
            && message.content_kind == Some(ContentKind::Reaction)
        {
            reactions.push((message.on, message.emoji.clone(), message.reply));
        }
    }
    assert_eq!(
        reactions,
        vec![(Some(seq), Some("\u{2764}\u{fe0f}".to_string()), None)]
    );

    // Anything else is refused before it is queued.
    let before = world.phones[omid].events.len();
    world.command(
        omid,
        Command::SendReaction {
            chat,
            emoji: "x".to_string(),
            on: Pointer::Seq(seq),
            topic: None,
            thread: None,
        },
    );
    world.settle();
    assert_eq!(error_count(&world, omid, "bad_emoji"), 1);
    assert!(
        !world.phones[omid].events[before..]
            .iter()
            .any(|event| matches!(event, Event::Pending { .. }))
    );

    // The picker's list: every group in Unicode's order, with names, shortcodes and tones.
    world.command(mina, Command::Emoji);
    let group_list = world.phones[mina]
        .events
        .iter()
        .find_map(|event| match event {
            Event::Emoji { group_list } => Some(group_list.clone()),
            _ => None,
        })
        .unwrap();
    let groups: Vec<&str> = group_list
        .iter()
        .map(|group| group.group.as_str())
        .collect();
    assert_eq!(
        groups,
        [
            "smileys_and_emotion",
            "people_and_body",
            "animals_and_nature",
            "food_and_drink",
            "travel_and_places",
            "activities",
            "objects",
            "symbols",
            "flags"
        ]
    );
    let grinning = &group_list[0].emoji_list[0];
    assert_eq!(grinning.emoji, "😀");
    assert_eq!(grinning.name, "grinning face");
    assert!(grinning.shortcode_list.contains(&"grinning".to_string()));
    assert!(grinning.tone_list.is_empty());
    let thumbs = group_list[1]
        .emoji_list
        .iter()
        .find(|item| item.emoji == "👍")
        .unwrap();
    assert_eq!(thumbs.tone_list, ["👍🏻", "👍🏼", "👍🏽", "👍🏾", "👍🏿"]);
}

#[test]
fn a_revocation_from_an_unknown_account_is_checked_once_its_keys_arrive() {
    let (mut world, _, mina, _) = pair();
    let sara = world.person("sara", WORDS);
    let (account, device) = (world.account(sara), world.device_of(sara));
    let statement = sign_revocation(&derive(WORDS).unwrap(), &account, &device);
    world.push(
        mina,
        ServerFrame::Revoked {
            account,
            device,
            statement: Bytes(statement.to_vec()),
        },
    );
    world.settle();
    assert_eq!(
        world.asked(mina, &format!("GET /api/v1/accounts/{account}")),
        1
    );
    assert!(world.errors(mina).is_empty(), "{:?}", world.errors(mina));
    for statement in [vec![1; 64], vec![1; 3]] {
        world.push(
            mina,
            ServerFrame::Revoked {
                account,
                device,
                statement: Bytes(statement),
            },
        );
    }
    world.settle();
    assert_eq!(world.errors(mina), vec!["bad_signature", "bad_signature"]);
}

#[test]
fn rate_limited_background_requests_wait_and_go_again() {
    let (mut world, omid, _, _) = pair();
    world.fail_rest(
        omid,
        "POST /api/v1/key_packages",
        RestFault::Answer(429, "rate_limited"),
    );
    world.cut(omid);
    world.advance(2 * SECOND);
    let tried = world.asked(omid, "POST /api/v1/key_packages");
    world.advance(5 * SECOND);
    assert!(world.asked(omid, "POST /api/v1/key_packages") > tried);
    assert!(world.errors(omid).is_empty(), "{:?}", world.errors(omid));
}

#[test]
fn a_restore_whose_wraps_are_refused_or_unreadable_shows_what_waited_and_lets_the_words_go() {
    for fault in [RestFault::Answer(403, "not_member"), RestFault::Unreadable] {
        let (mut world, omid, _, chat) = pair();
        tell(&mut world, omid, chat, "history");
        let second = world.log_in("omid");
        world.fail_rest(second, &format!("GET /api/v1/chats/{chat}/wraps"), fault);
        world.restore(second, OMID_WORDS);
        assert!(world.ready(second, chat), "{:?}", world.errors(second));
        assert_eq!(world.errors(second).len(), 1, "{:?}", world.errors(second));
        // The key from before this device joined never came, so the saved history has no text.
        let mut shown = Vec::new();
        for event in &world.phones[second].events {
            if let Event::Message { message } = event
                && message.chat == chat
            {
                shown.push(message.text.is_some());
            }
        }
        assert_eq!(shown, vec![false]);
        // Nothing else is waiting on the words: a later chat is not restored with them.
        assert_eq!(
            world.asked(second, &format!("GET /api/v1/chats/{chat}/wraps")),
            1
        );
    }
}

#[test]
fn an_unreadable_group_info_fails_the_join_and_releases_what_waited() {
    let (mut world, omid, _, chat) = pair();
    tell(&mut world, omid, chat, "before");
    let second = world.log_in("omid");
    world.fail_rest(
        second,
        &format!("GET /api/v1/chats/{chat}/group_info"),
        RestFault::Unreadable,
    );
    world.restore(second, OMID_WORDS);
    assert!(!world.ready(second, chat));
    assert_eq!(world.errors(second), vec!["bad_reply"]);
    // The device joins the next time it connects.
    world.cut(second);
    world.advance(2 * SECOND);
    assert!(world.ready(second, chat), "{:?}", world.errors(second));
}

#[test]
fn a_key_change_whose_answer_was_lost_is_found_and_one_that_was_dropped_goes_again() {
    for fault in [Fault::Lose, Fault::Drop] {
        let (mut world, omid, mina, chat) = pair();
        world.advance(8 * DAY);
        let commits = commit_count(&world, chat);
        world.phones[omid].frame_faults.push(("commit", fault));
        let local = tell(&mut world, omid, chat, "after the change");
        assert!(world.sent_seq(omid, local).is_none());
        world.cut(omid);
        world.advance(2 * SECOND);
        assert!(world.sent_seq(omid, local).is_some());
        assert_eq!(commit_count(&world, chat), commits + 1);
        assert_eq!(world.texts(mina, chat), vec!["after the change"]);
        assert!(world.errors(omid).is_empty(), "{:?}", world.errors(omid));
    }
}

#[test]
fn a_reload_after_a_key_change_whose_answer_never_came_rejoins_and_carries_on() {
    let (mut world, omid, mina, chat) = pair();
    world.advance(8 * DAY);
    world.phones[omid]
        .frame_faults
        .push(("commit", Fault::Lose));
    let lost = tell(&mut world, omid, chat, "lost with the queue");
    assert!(world.sent_seq(omid, lost).is_none());
    let omid = world.reload(omid);
    world.settle();
    // Its own commit came from a state it no longer has, so it joined again.
    assert!(world.ready(omid, chat), "{:?}", world.errors(omid));
    let local = tell(&mut world, omid, chat, "after the reload");
    assert!(world.sent_seq(omid, local).is_some());
    assert_eq!(world.texts(mina, chat), vec!["after the reload"]);
    tell(&mut world, mina, chat, "read");
    assert_eq!(world.texts(omid, chat), vec!["read"]);
}

#[test]
fn live_messages_arriving_during_a_sync_are_kept_and_shown_after_it() {
    let (mut world, omid, mina, chat) = pair();
    // A first reconnect syncs the self chat's notice, so the sync below brings this chat's alone.
    world.cut(mina);
    world.advance(2 * SECOND);
    world.offline(mina);
    tell(&mut world, omid, chat, "one");
    world.phones[mina].network = true;
    world.command(mina, Command::NetworkBack);
    let mut filling = false;
    while !filling {
        assert!(world.step_one(mina));
        for frame in &world.phones[mina].sent {
            if let ClientFrame::Sync { since, .. } = frame
                && since.is_some()
            {
                filling = true;
            }
        }
    }
    world.say(omid, chat, "two");
    while world.phones[mina].inbox.is_empty() {
        assert!(world.step_one(omid));
    }
    let pages = world.sent_frames(mina, "sync");
    world.settle();
    assert_eq!(world.texts(mina, chat), vec!["one", "two"]);
    // The live one followed what the sync brought, so it needed no sync of its own.
    assert_eq!(world.sent_frames(mina, "sync"), pages + 1);
}

#[test]
fn the_network_back_with_the_socket_still_up_says_online_and_syncs() {
    let (mut world, _, mina, _) = pair();
    let pages = world.sent_frames(mina, "sync");
    world.phones[mina].events.clear();
    world.command(mina, Command::NetworkBack);
    world.settle();
    let events = &world.phones[mina].events;
    let online = events
        .iter()
        .position(|event| matches!(event, Event::Online));
    let listed = events
        .iter()
        .position(|event| matches!(event, Event::Chats { .. }));
    assert!(online.is_some() && online < listed, "{events:?}");
    assert_eq!(world.sent_frames(mina, "sync"), pages + 1);
}

#[test]
fn a_sync_lost_with_the_connection_is_asked_again() {
    let (mut world, omid, mina, chat) = pair();
    world.offline(mina);
    for n in 0..60 {
        tell(&mut world, omid, chat, &format!("p{n}"));
    }
    world.phones[mina].frame_faults.push(("sync", Fault::Drop));
    world.online(mina);
    assert!(world.texts(mina, chat).is_empty());
    world.cut(mina);
    world.advance(2 * SECOND);
    assert_eq!(world.texts(mina, chat).len(), 60);
    assert!(world.errors(mina).is_empty(), "{:?}", world.errors(mina));
}

#[test]
fn a_device_whose_stamp_does_not_verify_is_refused_and_its_messages_are_not_trusted() {
    let (mut world, omid, mina, chat) = pair();
    let index = world.device_index(world.device_of(omid)).unwrap();
    world.devices[index].stamp = vec![7; 64];
    let mina = world.reload_cold(mina);
    world.settle();
    tell(&mut world, omid, chat, "unproven");
    world.command(mina, Command::OpenChat { chat });
    world.settle();
    assert!(world.errors(mina).contains(&"bad_device".to_string()));
    assert!(world.texts(mina, chat).is_empty());
    assert!(problems(&world, mina, chat).contains(&Problem::UnknownDevice));
}

#[test]
fn logging_in_as_another_account_on_a_device_is_refused() {
    let (mut world, omid, _, _) = pair();
    world.fail_rest(
        omid,
        "POST /api/v1/key_packages",
        RestFault::Answer(401, "unauthorized"),
    );
    world.cut(omid);
    world.advance(2 * SECOND);
    world.command(
        omid,
        Command::LogIn {
            username: "mina".to_string(),
            password: Secret("a long enough password".to_string()),
            captcha: None,
        },
    );
    world.settle();
    assert!(world.errors(omid).contains(&"wrong_account".to_string()));
    assert!(!world.phones[omid].wiped);
    assert!(!world.phones[omid].up);
}

#[test]
fn a_lowered_device_limit_stops_a_device_until_another_is_terminated() {
    let mut world = World::new();
    let first = world.person("omid", OMID_WORDS);
    let second = world.log_in("omid");
    world.restore(second, OMID_WORDS);
    world.max_devices = Some(1);
    world.cut(second);
    world.advance(2 * SECOND);
    assert!(has_limit(&world, second));
    let connects = world.phones[second].connects;
    world.advance(60 * SECOND);
    assert_eq!(world.phones[second].connects, connects);
    world.command(
        second,
        Command::Terminate {
            device: world.device_of(first),
            words: Secret(OMID_WORDS.to_string()),
        },
    );
    world.settle();
    assert!(world.phones[second].up);
    assert!(world.phones[first].wiped);

    // A request refused for the limit stops the device the same way.
    let (mut world, omid, _, _) = pair();
    world.fail_rest(
        omid,
        "POST /api/v1/key_packages",
        RestFault::Answer(403, "device_limit"),
    );
    world.cut(omid);
    world.advance(2 * SECOND);
    assert!(has_limit(&world, omid));
}

#[test]
fn small_refusals_say_what_failed_and_leave_the_rest_working() {
    let (mut world, omid, mina, chat) = pair();
    // A refused message fails with the server's code.
    world.phones[omid]
        .frame_faults
        .push(("send", Fault::Refuse("too_large")));
    let refused = tell(&mut world, omid, chat, "too much");
    assert_eq!(world.failed(omid, refused).as_deref(), Some("too_large"));
    // A refused chat start can be asked again.
    world.fail_rest(
        omid,
        "POST /api/v1/chats",
        RestFault::Answer(403, "forbidden"),
    );
    world.command(
        omid,
        Command::StartChat {
            account: world.account(mina),
        },
    );
    world.settle();
    world.command(
        omid,
        Command::StartChat {
            account: world.account(mina),
        },
    );
    world.settle();
    assert_eq!(world.asked(omid, "POST /api/v1/chats"), 3);
    // Starting the self chat again finds it ready.
    let own = world.self_chat(world.account(omid));
    world.command(
        omid,
        Command::StartChat {
            account: world.account(omid),
        },
    );
    world.settle();
    let mut ready = 0;
    for event in &world.phones[omid].events {
        if *event == (Event::ChatReady { chat: own }) {
            ready += 1;
        }
    }
    assert_eq!(ready, 2);
    // A wrong password, the chat list, typing and the device list.
    let stranger = world.phone(Auth::Token);
    world.command(
        stranger,
        Command::LogIn {
            username: "nobody".to_string(),
            password: Secret("a long enough password".to_string()),
            captcha: None,
        },
    );
    world.command(mina, Command::ChatList);
    world.command(
        mina,
        Command::Typing {
            thread: None,
            topic: None,
            chat,
            on: true,
        },
    );
    world.command(omid, Command::Devices);
    world.settle();
    assert_eq!(world.errors(stranger), vec!["bad_login"]);
    assert!(world.phones[omid].events.contains(&Event::Typing {
        chat,
        account: world.account(mina),
        on: true,
        topic: None,
        thread: None,
    }));
    assert!(
        world.phones[omid]
            .events
            .iter()
            .any(|event| matches!(event, Event::DeviceList { .. }))
    );
    assert_eq!(world.errors(omid), vec!["forbidden"]);
}

#[test]
fn a_welcome_from_someone_whose_master_key_changed_is_refused() {
    let (mut world, omid, mina, chat) = pair();
    // Someone claiming Omid's account under other words starts a chat with one of Mina's packages.
    let omid_account = world.account(omid);
    let mina_account = world.account(mina);
    let forged = derive(WORDS).unwrap();
    let mina_keys = derive(MINA_WORDS).unwrap();
    let account_list = vec![
        AccountKey {
            account: omid_account,
            account_public: *forged.account_public(),
            master_public: *forged.master_public(),
            stamp: stamp_account_key(&forged, &omid_account),
        },
        AccountKey {
            account: mina_account,
            account_public: *mina_keys.account_public(),
            master_public: *mina_keys.master_public(),
            stamp: stamp_account_key(&mina_keys, &mina_account),
        },
    ];
    let mut forger = Device::create(&forged, omid_account, Ulid::new().unwrap()).unwrap();
    let other = Ulid::new().unwrap();
    forger.create_chat(other, world.now, &account_list).unwrap();
    let mina_device = world.device_of(mina);
    let mut package = None;
    for (owner, body) in &world.packages {
        if *owner == mina_device {
            package = Some(body.clone());
        }
    }
    let commit = forger
        .add_devices(other, &[package.unwrap()], &account_list)
        .unwrap();
    world.push(
        mina,
        ServerFrame::Welcome {
            id: Ulid::new().unwrap(),
            chat: other,
            body: Bytes(commit.welcome.unwrap()),
        },
    );
    world.settle();
    assert_eq!(world.errors(mina), vec!["bad_welcome"]);
    assert!(!world.ready(mina, other));
    tell(&mut world, mina, chat, "still here");
    assert_eq!(world.texts(omid, chat), vec!["still here"]);
}

#[test]
fn a_device_whose_saved_state_fell_behind_catches_up_when_a_newer_key_change_arrives() {
    let (mut world, omid, mina, chat) = pair();
    tell(&mut world, omid, chat, "before");
    let old = world.phones[mina].slots.clone();
    // Two new devices of Omid's join: two key changes with no message after them.
    for _ in 0..2 {
        let more = world.log_in("omid");
        world.restore(more, OMID_WORDS);
        assert!(world.ready(more, chat), "{:?}", world.errors(more));
    }
    world.see_all(mina, chat);
    // Both slots hold the state from before those joins, and the list does not say how far the
    // chat has moved. The old state's `since` is older too, so its `sync` brings the key changes.
    world.phones[mina].slots = old;
    world.hide_epoch = true;
    let mina = world.reload(mina);
    world.settle();
    assert_eq!(world.texts(mina, chat), vec!["before"]);
    world.advance(8 * DAY);
    tell(&mut world, omid, chat, "after");
    assert!(world.errors(mina).is_empty(), "{:?}", world.errors(mina));
    assert_eq!(world.texts(mina, chat), vec!["before", "after"]);
    tell(&mut world, mina, chat, "caught up");
    assert_eq!(world.texts(omid, chat), vec!["caught up"]);
}

#[test]
fn an_unencrypted_message_shows_as_such_and_one_with_no_device_is_malformed() {
    let (mut world, omid, mina, chat) = pair();
    let [first, second] = world.phones[omid].slots.clone();
    let device = Device::import(first.as_deref(), second.as_deref())
        .unwrap()
        .device;
    let mut message = MessageFrame {
        hidden: false,
        thread_seq: None,
        topic: None,
        chat,
        seq: 0,
        device: Some(world.device_of(omid)),
        kind: Some(Kind::Content),
        content_kind: Some(ContentKind::Text),
        encrypted: Some(false),
        epoch: world.hub_chat(chat).epoch,
        pointer_seq: None,
        client_sent_at: Some(world.now),
        server_saved_at: Some(world.now),
        body: Some(Bytes(br#"{"text":"in the clear"}"#.to_vec())),
        signature: None,
    };
    let signature = device
        .sign(
            &message.header().unwrap(),
            &message.body.as_ref().unwrap().0,
        )
        .unwrap();
    message.signature = Some(Bytes(signature.to_vec()));
    let clear = world.append(message.clone());
    message.device = None;
    let malformed = world.append(message);
    world.settle();
    let mut shown = Vec::new();
    for event in &world.phones[mina].events {
        if let Event::Message { message } = event
            && message.chat == chat
        {
            shown.push((
                message.seq,
                message.encrypted,
                message.text.as_ref().map(|text| text.0.clone()),
                message.problem,
            ));
        }
    }
    assert_eq!(
        shown,
        vec![
            (clear, false, Some("in the clear".to_string()), None),
            (malformed, false, None, Some(Problem::Malformed)),
        ]
    );
}

#[test]
fn a_device_removed_by_a_commit_keeps_what_it_could_read_stops_and_rejoins_on_reconnect() {
    let (mut world, omid, mina, chat) = pair();
    tell(&mut world, omid, chat, "before");
    // Another device of Omid's removes Mina's device alone, which keryx itself never does.
    let more = world.log_in("omid");
    world.restore(more, OMID_WORDS);
    assert!(world.ready(more, chat), "{:?}", world.errors(more));
    let [first, second] = world.phones[more].slots.clone();
    let mut device = Device::import(first.as_deref(), second.as_deref())
        .unwrap()
        .device;
    let mut account_list = Vec::new();
    for (phone, words) in [(omid, OMID_WORDS), (mina, MINA_WORDS)] {
        let keys = derive(words).unwrap();
        account_list.push(AccountKey {
            account: world.account(phone),
            account_public: *keys.account_public(),
            master_public: *keys.master_public(),
            stamp: stamp_account_key(&keys, &world.account(phone)),
        });
    }
    let removal = device
        .remove_devices(chat, &[world.device_of(mina)], &account_list)
        .unwrap();
    let index = world.chat_index(chat).unwrap();
    world.chats[index].epoch = Some(removal.epoch);
    world.chats[index].group_info = Some((removal.epoch, removal.group_info));
    let commits = world.sent_frames(mina, "commit");
    let join_info = format!("GET /api/v1/chats/{chat}/group_info");
    let asked = world.asked(mina, &join_info);
    world.append(MessageFrame {
        hidden: false,
        thread_seq: None,
        topic: None,
        chat,
        seq: 0,
        device: Some(world.device_of(more)),
        kind: Some(Kind::Commit),
        content_kind: None,
        encrypted: Some(true),
        epoch: Some(removal.epoch),
        pointer_seq: None,
        client_sent_at: Some(world.now),
        server_saved_at: Some(world.now),
        body: Some(Bytes(removal.commit)),
        signature: None,
    });
    world.settle();
    assert!(
        world.phones[mina]
            .events
            .contains(&Event::ChatLeft { chat })
    );
    // It stops: no join until the next connection.
    assert_eq!(world.sent_frames(mina, "commit"), commits);
    assert_eq!(world.asked(mina, &join_info), asked);
    assert!(world.errors(mina).is_empty(), "{:?}", world.errors(mina));
    // The keys it had stay, so what it could read still opens.
    let mina = world.reload(mina);
    world.settle();
    world.command(mina, Command::OpenChat { chat });
    world.settle();
    assert!(world.texts(mina, chat).contains(&"before".to_string()));
    // Its account is still in the chat, so it joins again.
    assert!(world.ready(mina, chat), "{:?}", world.errors(mina));
    assert_eq!(world.asked(mina, &join_info), 1);
}

#[test]
fn messages_from_this_account_are_marked_as_its_own_after_a_reload() {
    let (mut world, omid, mina, chat) = pair();
    tell(&mut world, omid, chat, "from omid");
    tell(&mut world, mina, chat, "from mina");
    let omid = world.reload(omid);
    world.settle();
    assert_eq!(world.texts(omid, chat), vec!["from mina"]);
    world.phones[omid].events.clear();
    world.command(omid, Command::OpenChat { chat });
    world.settle();
    let mut shown = Vec::new();
    for event in &world.phones[omid].events {
        if let Event::Message { message } = event
            && message.chat == chat
        {
            shown.push((message.text.as_ref().unwrap().0.clone(), message.mine));
        }
    }
    assert_eq!(
        shown,
        vec![
            ("from omid".to_string(), true),
            ("from mina".to_string(), false)
        ]
    );
}

fn spec(handle: u64, kind: ContentKind, size: u64) -> FileSpec {
    FileSpec {
        handle,
        kind,
        name: format!("file {handle}"),
        mime: "application/octet-stream".to_string(),
        size,
        width: None,
        height: None,
        thumbnail: None,
        description: None,
        title: None,
        artist: None,
        duration: None,
        waveform: None,
    }
}

/// The files `p` was shown in a chat, by sequence id, the latest event for each winning.
fn shown_files(
    world: &World,
    p: usize,
    chat: Ulid,
) -> BTreeMap<u64, (Option<String>, Vec<FileInfo>)> {
    let mut by_seq = BTreeMap::new();
    for event in &world.phones[p].events {
        // An edit replaces what its target shows.
        let (message, seq) = match event {
            Event::Message { message } => (message, message.seq),
            Event::Edited {
                message,
                target_seq,
            } => (message, *target_seq),
            _ => continue,
        };
        if message.chat == chat && !message.files.is_empty() {
            let text = message.text.as_ref().map(|text| text.0.clone());
            by_seq.insert(seq, (text, message.files.clone()));
        }
    }
    by_seq
}

fn progress(world: &World, p: usize, handle: u64) -> Vec<(u64, u64)> {
    let mut list = Vec::new();
    for event in &world.phones[p].events {
        if let Event::Progress {
            handle: of,
            done,
            total,
        } = event
            && *of == handle
        {
            list.push((*done, *total));
        }
    }
    list
}

fn transfer_failed(world: &World, p: usize, handle: u64) -> Option<String> {
    let mut found = None;
    for event in &world.phones[p].events {
        if let Event::TransferFailed { handle: of, code } = event
            && *of == handle
        {
            found = Some(code.clone());
        }
    }
    found
}

fn downloaded(world: &World, p: usize, handle: u64) -> bool {
    world.phones[p]
        .events
        .contains(&Event::Downloaded { handle })
}

fn source(
    world: &mut World,
    p: usize,
    name: &str,
    kind: ContentKind,
    size: u64,
) -> AttachmentSource {
    let byte = name.as_bytes()[0];
    world.phones[p].file_disk.sources.insert(
        name.to_string(),
        SourceFile {
            size,
            byte,
            denied: false,
        },
    );
    AttachmentSource {
        source: Secret(name.to_string()),
        spec: spec(0, kind, size),
    }
}

fn attachment_send(chat: Ulid, files: Vec<AttachmentSource>, batch: Option<Ulid>) -> Command {
    Command::SendAttachments {
        chat,
        files,
        text: None,
        topic: None,
        thread: None,
        reply: None,
        batch,
    }
}

fn succeeded_seq(world: &World, p: usize, job: Ulid) -> u64 {
    let Some(OutboxStatus::Succeeded { seq: Some(seq) }) = world.outbox_status(p, job) else {
        panic!("send did not succeed: {:?}", world.outbox_status(p, job));
    };
    *seq
}

fn upload_id(world: &World, p: usize, action: Ulid) -> Ulid {
    world.phones[p]
        .events
        .iter()
        .find_map(|event| match event {
            Event::FileJob {
                job,
                action: Some(id),
                ..
            } if *id == action => Some(*job),
            _ => None,
        })
        .unwrap()
}

fn stage_job(world: &World, p: usize, name: &str) -> Option<Ulid> {
    world.phones[p]
        .archive_work
        .iter()
        .find_map(|work| match work {
            Output::FileStore { request, .. } => match request.as_ref() {
                FileStoreRequest::Stage { job, source, .. } if source.0 == name => Some(*job),
                _ => None,
            },
            _ => None,
        })
}

#[test]
fn a_durable_upload_stages_after_its_intent_and_before_its_reply_dependency() {
    let (mut world, omid, mina, chat) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    world.offline(omid);
    let (parent, action) = (id(), id());
    world.submit(omid, parent, queued_text(chat, "parent", None), Vec::new());
    world.settle();
    let picked = source(&mut world, omid, "picked", ContentKind::File, 11);
    world.phones[omid].stall_event_store = true;
    world.submit(
        omid,
        action,
        Command::SendAttachments {
            chat,
            files: vec![picked],
            text: None,
            topic: None,
            thread: None,
            reply: Some(Pointer::Queued(parent)),
            batch: None,
        },
        vec![parent],
    );
    assert!(stage_job(&world, omid, "picked").is_none());
    let (request, insert) = world.take_event_commit(omid);
    assert_eq!(insert.outbox_insert.as_ref().unwrap().id, action);
    let result = world.phones[omid].commit_events(insert);
    world.input(omid, storage_reply(request, result));
    let staged = stage_job(&world, omid, "picked").expect("staging before the reply target exists");
    world.phones[omid].stall_event_store = false;
    world.settle();
    assert_eq!(world.phones[omid].file_disk.staged[&staged], vec![b'p'; 11]);
    assert!(world.files.is_empty());
    world.phones[omid].file_disk.sources.clear();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let parent_seq = succeeded_seq(&world, omid, parent);
    let seq = succeeded_seq(&world, omid, action);
    assert_eq!(seq, parent_seq + 1);
    assert!(world.phones[mina].events.iter().any(|event| matches!(
        event, Event::Message { message }
            if message.seq == seq && message.reply == Some(parent_seq)
    )));
    assert!(!world.phones[omid].file_disk.staged.contains_key(&staged));
    assert!(world.phones[omid].file_disk.source_reads.is_empty());
    assert_eq!(world.phones[omid].file_disk.stage_list, [staged]);
    let attachment = Attachment {
        chat,
        seq,
        file: shown_files(&world, mina, chat)[&seq].1[0].id,
    };
    assert_eq!(
        file_state(&world, omid, attachment),
        (staged, 1, &TransferStatus::Available)
    );
    assert_eq!(
        world.phones[omid].file_disk.finished[&staged],
        vec![b'p'; 11]
    );

    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    assert_eq!(
        file_state(&world, omid, attachment).2,
        &TransferStatus::Available
    );
    assert_eq!(
        world.phones[omid].file_disk.finished[&staged],
        vec![b'p'; 11]
    );
    assert!(queued_chunks(&world, omid, attachment).is_empty());

    // If the platform evicts the ready copy, the next tap can request it again.
    world.phones[omid].file_disk.finished.remove(&staged);
    world.phones[omid].stall_gets = true;
    world.input(omid, Input::RetryFile { job: staged });
    world.settle();
    assert_eq!(queued_chunks(&world, omid, attachment), [0]);
}

#[test]
fn a_durable_upload_reuses_its_file_id_when_allocation_succeeds_before_a_restart() {
    let (mut world, omid, mina, chat) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let picked = source(&mut world, omid, "picked", ContentKind::File, 17);
    let action = id();
    let route = format!("POST /api/v1/chats/{chat}/files");
    world.fail_rest(omid, &route, RestFault::Lose);
    world.submit(
        omid,
        action,
        attachment_send(chat, vec![picked], None),
        Vec::new(),
    );
    world.settle();
    assert_eq!(world.files.len(), 1);
    let allocated = world.files[0].id;
    assert!(world.files[0].held.is_empty());
    assert!(matches!(
        world.outbox_status(omid, action),
        Some(OutboxStatus::Retrying { .. })
    ));

    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    world.advance(120 * SECOND);
    let seq = succeeded_seq(&world, omid, action);
    assert_eq!(world.files.len(), 1);
    assert_eq!(world.files[0].held.len(), 1);
    assert_eq!(shown_files(&world, mina, chat)[&seq].1[0].id, allocated);
}

#[test]
fn a_durable_upload_checks_server_progress_and_resolves_a_lost_final_send_without_the_source() {
    let (mut world, omid, mina, chat) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let picked = source(
        &mut world,
        omid,
        "picked",
        ContentKind::File,
        file::CHUNK + 17,
    );
    let (action, text) = (id(), id());
    world.fail_rest(omid, "PUT /api/v1/files/*", RestFault::Lose);
    world.submit(
        omid,
        action,
        attachment_send(chat, vec![picked], None),
        Vec::new(),
    );
    world.settle();
    let file = world.files[0].id;
    assert_eq!(world.files[0].held.len(), 1);
    world.submit(
        omid,
        text,
        queued_text(chat, "through first", None),
        Vec::new(),
    );
    world.settle();
    let text_seq = succeeded_seq(&world, omid, text);
    assert!(matches!(
        world.outbox_status(omid, action),
        Some(OutboxStatus::Retrying { .. })
    ));
    let omid = world.reopen_with_event_store(omid, true);
    world.phones[omid].frame_faults.push(("send", Fault::Lose));
    world.settle();
    world.advance(120 * SECOND);
    assert_eq!(
        world.outbox_status(omid, action),
        Some(&OutboxStatus::Attempting)
    );
    let asked = &world.phones[omid].asked_list;
    assert!(asked.contains(&format!("GET /api/v1/files/{file}")));
    assert!(!asked.contains(&format!("PUT /api/v1/files/{file}/chunks/0")));
    assert_eq!(world.files.len(), 1);
    let received = shown_files(&world, mina, chat);
    assert_eq!(received.len(), 1);
    assert_eq!(received[&(text_seq + 1)].1[0].id, file);

    world.phones[omid].file_disk.sources.clear();
    world.phones[omid].file_disk.staged.clear();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    assert_eq!(succeeded_seq(&world, omid, action), text_seq + 1);
    assert_eq!(world.sent_frames(omid, "send"), 0);
    assert!(
        world.phones[omid]
            .asked_list
            .iter()
            .all(|path| !path.contains("/files"))
    );
}

#[test]
fn a_sent_voice_uses_its_staged_original_after_an_acknowledgement_is_lost() {
    let (mut world, omid, mina, chat) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let voice = source(&mut world, omid, "voice", ContentKind::Voice, 123);
    let action = id();
    world.phones[omid].frame_faults.push(("send", Fault::Lose));
    world.submit(
        omid,
        action,
        attachment_send(chat, vec![voice], None),
        Vec::new(),
    );
    world.settle();
    let staged = upload_id(&world, omid, action);
    assert!(world.phones[omid].file_disk.staged.contains_key(&staged));

    world.phones[omid].file_disk.sources.clear();
    let omid = world.reopen_with_event_store(omid, true);
    world.phones[omid].stall_gets = true;
    world.settle();
    let seq = succeeded_seq(&world, omid, action);
    let attachment = Attachment {
        chat,
        seq,
        file: shown_files(&world, mina, chat)[&seq].1[0].id,
    };
    assert_eq!(
        file_state(&world, omid, attachment),
        (staged, 1, &TransferStatus::Available)
    );
    assert_eq!(
        world.phones[omid].file_disk.finished[&staged],
        vec![b'v'; 123]
    );
    assert!(queued_chunks(&world, omid, attachment).is_empty());
}

#[test]
fn a_durable_upload_rekeys_an_expired_upload_and_checks_the_original_at_the_copy_boundary() {
    let (mut world, omid, mina, chat) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let copied = source(
        &mut world,
        omid,
        "copied",
        ContentKind::File,
        file::CHUNK + 4,
    );
    let big = source(&mut world, omid, "big", ContentKind::File, 50 << 20);
    let (small_action, large_action) = (id(), id());
    world.fail_rest(omid, "PUT /api/v1/files/*", RestFault::Lose);
    world.submit(
        omid,
        small_action,
        attachment_send(chat, vec![copied], None),
        Vec::new(),
    );
    world.settle();
    let expired = world.files[0].held[0].clone();
    world.files[0].removed = true;
    world.advance(120 * SECOND);
    let seq = succeeded_seq(&world, omid, small_action);
    let shown = shown_files(&world, mina, chat);
    let sent = &shown[&seq].1[0];
    assert_eq!(world.files.len(), 2);
    assert_eq!(world.files[1].id, sent.id);
    assert_ne!(world.files[1].held[0], expired);
    assert!(file::open_chunk(&sent.key.0, 0, false, &expired).is_err());
    assert_eq!(
        file::open_chunk(&sent.key.0, 0, false, &world.files[1].held[0])
            .unwrap()
            .as_slice(),
        vec![b'c'; file::CHUNK as usize]
    );

    world.submit(
        omid,
        large_action,
        attachment_send(chat, vec![big], None),
        Vec::new(),
    );
    let create = format!("POST /api/v1/chats/{chat}/files");
    while !world.phones[omid]
        .requests
        .iter()
        .any(|(_, method, path, _)| format!("{method} {path}") == create)
    {
        assert!(
            world.step_one(omid),
            "large source should be verified before creating an upload"
        );
    }
    let disk = &mut world.phones[omid].file_disk;
    assert_eq!(disk.stage_list.len(), 1);
    assert_eq!(disk.source_reads.len(), 50);
    disk.sources.get_mut("big").unwrap().byte = 0;
    world.settle();
    assert_eq!(world.files[2].held.len(), 0);
    assert_eq!(
        world.outbox_status(omid, large_action),
        Some(&OutboxStatus::AttachmentPaused {
            code: "source_changed".to_string()
        })
    );
    world.phones[omid]
        .file_disk
        .sources
        .get_mut("big")
        .unwrap()
        .denied = true;
    world.input(omid, Input::RetryFile { job: large_action });
    world.settle();
    assert_eq!(
        world.outbox_status(omid, large_action),
        Some(&OutboxStatus::AttachmentPaused {
            code: "permission_denied".to_string()
        })
    );
    assert_eq!(world.files[2].held.len(), 0);
}

#[test]
fn an_offline_large_upload_preserves_its_source_digests_across_restart_and_retry() {
    let (mut world, omid, mina, chat) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    world.offline(omid);
    let picked = source(&mut world, omid, "original", ContentKind::File, 50 << 20);
    let action = id();
    world.submit(
        omid,
        action,
        attachment_send(chat, vec![picked], None),
        Vec::new(),
    );
    world.settle();
    let disk = &mut world.phones[omid].file_disk;
    assert!(disk.stage_list.is_empty());
    assert_eq!(disk.source_reads.len(), 50);
    assert!(world.files.is_empty());
    let mut changed = disk.sources.remove("original").unwrap();

    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    assert_eq!(
        world.outbox_status(omid, action),
        Some(&OutboxStatus::AttachmentPaused {
            code: "source_missing".to_string()
        })
    );
    changed.byte = 0;
    world.phones[omid]
        .file_disk
        .sources
        .insert("original".to_string(), changed);
    world.input(omid, Input::RetryFile { job: action });
    world.settle();
    assert_eq!(
        world.outbox_status(omid, action),
        Some(&OutboxStatus::AttachmentPaused {
            code: "source_changed".to_string()
        })
    );
    assert!(world.files.iter().all(|file| file.held.is_empty()));
    assert!(shown_files(&world, mina, chat).is_empty());
}

#[test]
fn a_failed_durable_upload_blocks_its_batch_and_discard_keeps_a_receipt() {
    let (mut world, omid, mina, chat) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let first = source(&mut world, omid, "first", ContentKind::File, 21);
    let next = source(&mut world, omid, "next", ContentKind::File, 21);
    let other = source(&mut world, omid, "other", ContentKind::File, 21);
    let (batch, first_id, next_id, other_id, reply_id) = (id(), id(), id(), id(), id());
    let command = attachment_send(chat, vec![first], Some(batch));
    world.fail_rest(
        omid,
        "PUT /api/v1/files/*",
        RestFault::Answer(403, "no_permission"),
    );
    world.submit(omid, first_id, command.clone(), Vec::new());
    world.submit(
        omid,
        next_id,
        attachment_send(chat, vec![next], Some(batch)),
        Vec::new(),
    );
    world.submit(
        omid,
        other_id,
        attachment_send(chat, vec![other], None),
        Vec::new(),
    );
    world.submit(
        omid,
        reply_id,
        queued_text(chat, "dependent", Some(Pointer::Queued(first_id))),
        vec![first_id],
    );
    world.settle();
    let staged = upload_id(&world, omid, first_id);
    assert!(world.phones[omid].file_disk.staged.contains_key(&staged));
    assert_eq!(
        world.outbox_status(omid, first_id),
        Some(&OutboxStatus::AttachmentPaused {
            code: "no_permission".to_string()
        })
    );
    assert_eq!(
        world.outbox_status(omid, next_id),
        Some(&OutboxStatus::Queued)
    );
    assert_eq!(
        world.outbox_status(omid, reply_id),
        Some(&OutboxStatus::Queued)
    );
    let other_seq = succeeded_seq(&world, omid, other_id);
    assert_eq!(shown_files(&world, mina, chat).len(), 1);
    world.input(omid, Input::DiscardUpload { id: first_id });
    world.settle();
    assert!(!world.phones[omid].file_disk.staged.contains_key(&staged));
    assert_eq!(succeeded_seq(&world, omid, next_id), other_seq + 1);
    assert!(matches!(
        world.outbox_status(omid, reply_id),
        Some(OutboxStatus::Failed { .. })
    ));
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    world.submit(omid, first_id, command, Vec::new());
    world.settle();
    assert_eq!(
        world.outbox_status(omid, first_id),
        Some(&OutboxStatus::Discarded)
    );
    assert_eq!(world.sent_frames(omid, "send"), 0);
    assert!(world.phones[omid].outbox_records[&first_id].completed);
}

#[test]
fn a_durable_album_sends_only_after_every_file_is_ready() {
    let (mut world, omid, mina, chat) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let first = source(&mut world, omid, "first", ContentKind::Image, 17);
    let second = source(&mut world, omid, "second", ContentKind::Video, 19);
    let action = id();
    world.fail_rest(
        omid,
        "PUT /api/v1/files/*",
        RestFault::Answer(403, "no_permission"),
    );
    world.submit(
        omid,
        action,
        attachment_send(chat, vec![first, second], None),
        Vec::new(),
    );
    world.settle();
    assert!(shown_files(&world, mina, chat).is_empty());
    assert!(matches!(
        world.outbox_status(omid, action),
        Some(OutboxStatus::AttachmentPaused { .. })
    ));
    world.input(omid, Input::RetryFile { job: action });
    world.settle();
    let seq = succeeded_seq(&world, omid, action);
    let all = shown_files(&world, mina, chat);
    assert_eq!(all.len(), 1);
    let files = &all[&seq].1;
    assert_eq!(
        files.iter().map(|file| file.kind).collect::<Vec<_>>(),
        [ContentKind::Image, ContentKind::Video]
    );
    assert_eq!(world.files.len(), 2);
    assert_eq!(world.files.iter().filter(|file| file.used).count(), 2);
}

fn send_for_download(
    world: &mut World,
    sender: usize,
    receiver: usize,
    chat: Ulid,
    name: &str,
    size: u64,
) -> Attachment {
    let action = id();
    let picked = source(world, sender, name, ContentKind::File, size);
    world.submit(
        sender,
        action,
        attachment_send(chat, vec![picked], None),
        Vec::new(),
    );
    world.settle();
    let seq = succeeded_seq(world, sender, action);
    Attachment {
        chat,
        seq,
        file: shown_files(world, receiver, chat)[&seq].1[0].id,
    }
}

fn file_state(world: &World, p: usize, attachment: Attachment) -> (Ulid, u64, &TransferStatus) {
    world.phones[p]
        .events
        .iter()
        .rev()
        .find_map(|event| match event {
            Event::FileJob {
                job,
                attachment: Some(key),
                done,
                status,
                ..
            } if *key == attachment => Some((*job, *done, status)),
            _ => None,
        })
        .expect("file job event")
}

fn queued_chunks(world: &World, p: usize, attachment: Attachment) -> Vec<u64> {
    let prefix = format!("/api/v1/files/{}/chunks/", attachment.file);
    world.phones[p]
        .gets
        .iter()
        .filter_map(|(_, path)| path.strip_prefix(&prefix).map(|n| n.parse().unwrap()))
        .collect()
}

#[test]
fn durable_downloads_obey_all_limits_and_restore_out_of_order_chunks() {
    let (mut world, omid, mina, chat) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    let parallel_boundary = 10 << 20;
    let boundary = send_for_download(&mut world, omid, mina, chat, "boundary", parallel_boundary);
    let big = send_for_download(&mut world, omid, mina, chat, "big", parallel_boundary + 1);
    let huge = send_for_download(&mut world, omid, mina, chat, "huge", parallel_boundary + 2);
    let small = send_for_download(&mut world, omid, mina, chat, "small", 5);
    assert!(
        world.phones[mina].download_records.is_empty(),
        "receive schedules bytes only on request"
    );
    world.phones[mina].stall_gets = true;
    let attachments = [boundary, big, huge, small];
    for attachment in attachments {
        world.input(mina, Input::DownloadAttachment { attachment });
        world.settle();
    }
    assert_eq!(world.phones[mina].gets.len(), 6);
    assert_eq!(queued_chunks(&world, mina, boundary), [0]);
    assert_eq!(queued_chunks(&world, mina, big), [0, 1, 2]);
    assert_eq!(queued_chunks(&world, mina, huge), [0, 1]);
    assert_eq!(file_state(&world, mina, small).2, &TransferStatus::Queued);
    let (job, _, _) = file_state(&world, mina, big);
    world.input(mina, Input::DownloadAttachment { attachment: big });
    world.settle();
    assert_eq!(file_state(&world, mina, big).0, job);
    assert_eq!(world.phones[mina].download_records.len(), 4);

    let chunk_two = format!("/api/v1/files/{}/chunks/2", big.file);
    let index = world.phones[mina]
        .gets
        .iter()
        .position(|(_, path)| *path == chunk_two)
        .unwrap();
    world.fetch_at(mina, index);
    world.settle();
    assert_eq!(
        file_state(&world, mina, big),
        (job, 1, &TransferStatus::Active)
    );
    assert!(world.phones[mina].file_disk.partial[&job].contains_key(&(2 * file::CHUNK)));
    assert_eq!(world.phones[mina].gets.len(), 6);

    let mina = world.reopen_with_event_store(mina, true);
    world.phones[mina].stall_gets = true;
    world.settle();
    assert_eq!(
        file_state(&world, mina, big),
        (job, 1, &TransferStatus::Active)
    );
    assert_eq!(queued_chunks(&world, mina, big), [0, 1, 3]);
    assert_eq!(world.phones[mina].gets.len(), 6);
    world.phones[mina].stall_gets = false;
    world.settle();
    for (attachment, (byte, size)) in attachments.into_iter().zip([
        (b'b', parallel_boundary),
        (b'b', parallel_boundary + 1),
        (b'h', parallel_boundary + 2),
        (b's', 5),
    ]) {
        let (job, done, status) = file_state(&world, mina, attachment);
        assert_eq!(done, file::chunks_for(size));
        assert_eq!(status, &TransferStatus::Available);
        let bytes = &world.phones[mina].file_disk.finished[&job];
        assert_eq!(bytes.len() as u64, size);
        assert!(bytes.iter().all(|value| *value == byte));
    }
    assert!(
        !world.phones[mina]
            .asked_list
            .contains(&format!("GET {chunk_two}"))
    );
}

#[test]
fn a_durable_download_retries_a_full_disk_and_repeats_finalization_after_restart() {
    let (mut world, omid, mina, chat) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    let attachment = send_for_download(&mut world, omid, mina, chat, "file", file::CHUNK + 7);
    world.phones[mina].stall_gets = true;
    world.input(mina, Input::DownloadAttachment { attachment });
    world.settle();
    world.fetch_at(mina, 0);
    world.settle();
    let (job, _, _) = file_state(&world, mina, attachment);
    world.phones[mina].file_disk.fail_write = Some(StorageError::Full);
    world.fetch_at(mina, 0);
    world.settle();
    assert_eq!(
        file_state(&world, mina, attachment),
        (
            job,
            1,
            &TransferStatus::Paused {
                error: StorageError::Full
            }
        )
    );
    world.advance(120 * SECOND);
    assert!(world.phones[mina].gets.is_empty());
    world.input(mina, Input::RetryFile { job });
    world.settle();
    assert_eq!(queued_chunks(&world, mina, attachment), [1]);
    world.fetch_at(mina, 0);

    let index = loop {
        if let Some(index) = world.phones[mina].archive_work.iter().position(|work| matches!(
            work, Output::FileStore { request, .. } if matches!(**request, FileStoreRequest::Finalize { .. })
        )) {
            break index;
        }
        assert!(
            world.step_one(mina),
            "download should ask the platform to finalize"
        );
    };
    let work = world.phones[mina].archive_work.remove(index).unwrap();
    world.phones[mina].archive_do(work);
    assert_eq!(
        file_state(&world, mina, attachment),
        (job, 2, &TransferStatus::Active)
    );
    assert!(world.phones[mina].file_disk.finished.contains_key(&job));

    let mina = world.reopen_with_event_store(mina, true);
    let index = loop {
        if let Some(index) = world.phones[mina].archive_work.iter().position(|work| matches!(
            work, Output::FileStore { request, .. } if matches!(**request, FileStoreRequest::Finalize { .. })
        )) {
            break index;
        }
        assert!(
            world.step_one(mina),
            "restart should repeat the finalization"
        );
    };
    let work = world.phones[mina].archive_work.remove(index).unwrap();
    let input = world.phones[mina].archive_do(work);
    world.phones[mina].stall_event_store = true;
    world.input(mina, input);
    assert_eq!(
        file_state(&world, mina, attachment),
        (job, 2, &TransferStatus::Active)
    );
    world.phones[mina].stall_event_store = false;
    world.settle();
    assert_eq!(
        file_state(&world, mina, attachment),
        (job, 2, &TransferStatus::Available)
    );
    assert!(
        world.phones[mina]
            .asked_list
            .iter()
            .all(|path| !path.contains("/chunks/"))
    );
}

#[test]
fn hiding_an_archived_album_removes_finished_and_partial_files_across_restart() {
    let (mut world, omid, mina, chat) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    let image = source(&mut world, omid, "image", ContentKind::Image, 19);
    let video = source(
        &mut world,
        omid,
        "video",
        ContentKind::Video,
        file::CHUNK + 5,
    );
    let action = id();
    world.submit(
        omid,
        action,
        attachment_send(chat, vec![image, video], None),
        Vec::new(),
    );
    world.settle();
    let seq = succeeded_seq(&world, omid, action);
    let shown = shown_files(&world, mina, chat);
    let attachments: Vec<_> = shown[&seq]
        .1
        .iter()
        .map(|file| Attachment {
            chat,
            seq,
            file: file.id,
        })
        .collect();
    let [finished, partial] = attachments[..] else {
        panic!("album")
    };
    world.input(
        mina,
        Input::DownloadAttachment {
            attachment: finished,
        },
    );
    world.settle();
    let (finished_job, _, _) = file_state(&world, mina, finished);
    assert!(
        world.phones[mina]
            .file_disk
            .finished
            .contains_key(&finished_job)
    );
    world.phones[mina].stall_gets = true;
    world.input(
        mina,
        Input::DownloadAttachment {
            attachment: partial,
        },
    );
    world.settle();
    world.fetch_at(mina, 0);
    world.settle();
    let (partial_job, _, _) = file_state(&world, mina, partial);
    assert_eq!(queued_chunks(&world, mina, partial), [1]);
    assert!(
        world.phones[mina]
            .file_disk
            .partial
            .contains_key(&partial_job)
    );

    let index = world.chat_index(chat).unwrap();
    let row = &mut world.chats[index].message_list[seq as usize - 1];
    let hidden = MessageFrame::hidden(chat, seq, row.server_saved_at);
    *row = hidden.clone();
    world.phones[mina].file_disk.fail_remove = Some(StorageError::PermissionDenied);
    world.push(mina, ServerFrame::Message(Box::new(hidden)));
    world.settle();
    assert!(world.phones[mina].archive[&(chat, seq)].hidden);
    assert_eq!(
        file_state(&world, mina, partial).2,
        &TransferStatus::Removed
    );
    assert_eq!(
        file_state(&world, mina, finished).2,
        &TransferStatus::Removed
    );
    assert!(
        world.phones[mina]
            .file_disk
            .partial
            .contains_key(&partial_job)
    );
    assert!(
        world.phones[mina]
            .file_disk
            .finished
            .contains_key(&finished_job)
    );
    world.fetch_at(mina, 0);
    world.settle();
    assert_eq!(world.phones[mina].file_disk.partial[&partial_job].len(), 1);

    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    assert!(world.phones[mina].download_records.is_empty());
    assert!(world.phones[mina].file_disk.partial.is_empty());
    assert!(world.phones[mina].file_disk.finished.is_empty());
    world.input(
        mina,
        Input::DownloadAttachment {
            attachment: finished,
        },
    );
    world.settle();
    assert_eq!(
        file_state(&world, mina, finished),
        (
            Ulid::ZERO,
            0,
            &TransferStatus::Failed {
                code: "no_such_file".to_string()
            }
        )
    );
    assert!(world.phones[mina].gets.is_empty());
}

#[test]
fn a_signed_album_edit_removes_only_dropped_files_and_a_delete_removes_the_rest() {
    let (mut world, omid, mina, chat) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    let image = source(&mut world, omid, "image", ContentKind::Image, 19);
    let video = source(&mut world, omid, "video", ContentKind::Video, 20);
    let album = id();
    world.submit(
        omid,
        album,
        attachment_send(chat, vec![image, video], None),
        Vec::new(),
    );
    world.settle();
    let seq = succeeded_seq(&world, omid, album);
    let shown = shown_files(&world, mina, chat);
    let [kept, dropped] = shown[&seq].1.as_slice() else {
        panic!("album")
    };
    let keep = Attachment {
        chat,
        seq,
        file: kept.id,
    };
    let removed = Attachment {
        chat,
        seq,
        file: dropped.id,
    };
    for attachment in [keep, removed] {
        world.input(mina, Input::DownloadAttachment { attachment });
    }
    world.settle();
    let (keep_job, _, state) = file_state(&world, mina, keep);
    assert_eq!(state, &TransferStatus::Available);
    let (drop_job, _, state) = file_state(&world, mina, removed);
    assert_eq!(state, &TransferStatus::Available);
    let edit = id();
    world.submit(
        omid,
        edit,
        Command::Edit {
            chat,
            target: Pointer::Seq(seq),
            text: Secret("one file left".to_string()),
            files: vec![kept.clone()],
            remove: vec![dropped.id],
        },
        Vec::new(),
    );
    world.settle();
    assert!(succeeded_seq(&world, omid, edit) > seq);
    assert_eq!(
        file_state(&world, mina, removed).2,
        &TransferStatus::Removed
    );
    assert!(
        !world.phones[mina]
            .file_disk
            .finished
            .contains_key(&drop_job)
    );
    assert!(
        world.phones[mina]
            .file_disk
            .finished
            .contains_key(&keep_job)
    );
    world.input(
        mina,
        Input::DownloadAttachment {
            attachment: removed,
        },
    );
    world.input(mina, Input::DownloadAttachment { attachment: keep });
    world.settle();
    assert_eq!(
        file_state(&world, mina, keep),
        (keep_job, 1, &TransferStatus::Available)
    );
    assert_eq!(file_state(&world, mina, removed).0, Ulid::ZERO);
    let delete = id();
    world.submit(
        omid,
        delete,
        Command::Delete {
            chat,
            target: Pointer::Seq(seq),
            remove: vec![kept.id],
        },
        Vec::new(),
    );
    world.settle();
    assert!(succeeded_seq(&world, omid, delete) > seq);
    assert_eq!(file_state(&world, mina, keep).2, &TransferStatus::Removed);
    assert!(world.phones[mina].download_records.is_empty());
    assert!(world.phones[mina].file_disk.finished.is_empty());
}

#[test]
fn ending_a_device_drains_pending_file_writes_then_clears_bytes_before_events() {
    let (mut world, omid, mina, chat) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    let attachment = send_for_download(&mut world, omid, mina, chat, "file", 19);
    world.phones[mina].stall_gets = true;
    world.input(mina, Input::DownloadAttachment { attachment });
    world.settle();
    let (job, _, _) = file_state(&world, mina, attachment);
    world.fetch_at(mina, 0);
    let work = world.phones[mina]
        .archive_work
        .pop_front()
        .expect("pending chunk write");
    assert!(matches!(
        &work, Output::FileStore { request, .. } if matches!(**request, FileStoreRequest::Write { .. })
    ));
    world.phones[mina].up = false;
    world.input(
        mina,
        Input::Closed {
            code: 4403,
            reason: "device_ended".to_string(),
        },
    );
    world.settle();
    assert!(!world.phones[mina].wiped);
    assert!(world.phones[mina].download_records.contains_key(&job));
    assert!(world.phones[mina].archive_work.is_empty());
    let written = world.phones[mina].archive_do(work);
    assert!(world.phones[mina].file_disk.partial.contains_key(&job));
    world.input(mina, written);
    let clear = world.phones[mina]
        .archive_work
        .pop_front()
        .expect("clear files");
    assert!(matches!(
        &clear, Output::FileStore { request, .. } if matches!(**request, FileStoreRequest::Clear)
    ));
    assert!(!world.phones[mina].wiped);
    assert!(world.phones[mina].archive_work.is_empty());
    let cleared = world.phones[mina].archive_do(clear);
    assert!(world.phones[mina].file_disk.partial.is_empty());
    world.input(mina, cleared);
    assert!(matches!(
        world.phones[mina].archive_work.front(),
        Some(Output::EventStore { request, .. }) if matches!(**request, EventStoreRequest::Clear)
    ));
    world.settle();
    assert!(world.phones[mina].wiped);
    assert!(world.phones[mina].download_records.is_empty());
    assert!(world.phones[mina].archive.is_empty());
}

#[test]
fn a_file_goes_up_in_chunks_after_text_sent_meanwhile_and_comes_down_whole() {
    let (mut world, omid, mina, chat) = pair();
    let bytes: Vec<u8> = (0..file::CHUNK + 10).map(|at| (at % 251) as u8).collect();
    world.phones[omid].held.insert(1, bytes.clone());
    // Nothing answers the first put, and the second's answer is lost after it was stored, so
    // the same chunk goes again and is taken as the last one sent again.
    world.fail_rest(omid, "PUT /api/v1/files/*", RestFault::Answer(0, ""));
    world.fail_rest(omid, "PUT /api/v1/files/*", RestFault::Lose);
    let mut picture = spec(1, ContentKind::Image, bytes.len() as u64);
    picture.width = Some(640);
    picture.height = Some(480);
    picture.thumbnail = Some(Thumbnail {
        width: 4,
        height: 4,
        rgba: vec![120; 4 * 4 * 4],
    });
    world.input(
        omid,
        Input::Tagged {
            tag: 1,
            command: Command::SendFiles {
                reply: None,
                thread: None,
                topic: None,
                chat,
                files: vec![picture],
                text: Some(Secret("look".to_string())),
            },
        },
    );
    tell(&mut world, omid, chat, "while it goes up");
    assert!(
        !world.phones[omid]
            .events
            .iter()
            .any(|event| matches!(event, Event::Answered { tag: 1, .. }))
    );
    world.advance(120_000);
    world.settle();
    assert_eq!(progress(&world, omid, 1), vec![(0, 2), (1, 2), (2, 2)]);
    assert!(world.errors(omid).is_empty(), "{:?}", world.errors(omid));
    // The text was not held behind the upload, and the caption comes after it.
    assert_eq!(
        world.texts(mina, chat),
        vec!["while it goes up".to_string(), "look".to_string()]
    );
    let files = shown_files(&world, mina, chat);
    let (seq, (caption, list)) = files.iter().next().unwrap();
    assert!(*seq > 1);
    assert!(world.phones[omid].events.contains(&Event::Answered {
        tag: 1,
        seq: Some(*seq),
        code: None,
        message: None,
        seconds: None,
    }));
    assert_eq!(caption.as_deref(), Some("look"));
    let info = list[0].clone();
    assert_eq!(shown_files(&world, omid, chat).get(seq), files.get(seq));
    assert_eq!(
        (info.kind, info.size, info.chunks, info.width, info.height),
        (
            ContentKind::Image,
            bytes.len() as u64,
            2,
            Some(640),
            Some(480)
        )
    );
    assert!(info.blurhash.is_some());
    // Mina's first fetch finds nothing answering, and is retried.
    world.fail_rest(mina, "GET /api/v1/files/*", RestFault::Answer(0, ""));
    world.command(
        mina,
        Command::Download {
            file: info,
            handle: 7,
        },
    );
    world.settle();
    world.advance(120_000);
    assert!(downloaded(&world, mina, 7));
    assert_eq!(progress(&world, mina, 7), vec![(0, 2), (1, 2), (2, 2)]);
    assert_eq!(world.phones[mina].held[&7], bytes);
}

#[test]
fn a_retained_file_resumes_in_both_directions_and_a_lost_send_is_found_by_id() {
    let (mut world, omid, mina, chat) = pair();
    let bytes: Vec<u8> = (0..file::CHUNK + 19).map(|at| (at % 251) as u8).collect();
    world.phones[omid].held.insert(1, bytes.clone());
    world.fail_rest(omid, "PUT /api/v1/files/*", RestFault::Lose);
    world.command(
        omid,
        Command::SendFilesRetained {
            chat,
            reply: None,
            topic: None,
            thread: None,
            text: None,
            files: vec![spec(1, ContentKind::File, bytes.len() as u64)],
        },
    );
    world.settle();
    let (checkpoint, ids) = world.phones[omid].checkpoints[&(true, 1)].clone();
    let [id] = ids[..] else {
        panic!("one retained file");
    };
    assert_eq!(world.files[0].held.len(), 1);

    let omid = world.reload(omid);
    world.phones[omid].held.insert(1, bytes.clone());
    world.settle();
    world.phones[omid].frame_faults.push(("send", Fault::Lose));
    world.command(
        omid,
        Command::ResumeUpload {
            handle: 1,
            checkpoint,
        },
    );
    world.settle();
    assert_eq!(progress(&world, omid, 1), vec![(1, 2), (2, 2)]);
    assert_eq!(world.files.len(), 1);
    assert!(
        !world.phones[omid]
            .asked_list
            .contains(&format!("PUT /api/v1/files/{id}/chunks/0"))
    );
    let received = shown_files(&world, mina, chat);
    let (&seq, (_, files)) = received.iter().next().unwrap();
    assert_eq!(received.len(), 1);
    let info = files[0].clone();
    assert_eq!(info.id, id);

    let omid = world.reload(omid);
    world.settle();
    let rows = world.phones[omid]
        .archive
        .values()
        .filter(|row| row.chat == chat)
        .cloned()
        .collect();
    world.command(
        omid,
        Command::MatchFiles {
            handle: 1,
            chat,
            files: ids,
            rows,
        },
    );
    assert!(world.phones[omid].events.contains(&Event::FilesMatched {
        handle: 1,
        seq: Some(seq)
    }));
    assert_eq!(shown_files(&world, mina, chat).len(), 1);

    world.fail_rest(
        mina,
        &format!("GET /api/v1/files/{id}/chunks/1"),
        RestFault::Answer(0, ""),
    );
    world.command(
        mina,
        Command::DownloadRetained {
            handle: 7,
            file: info,
        },
    );
    world.settle();
    let checkpoint = world.phones[mina].checkpoints[&(false, 7)].0.clone();
    let partial = world.phones[mina].held.remove(&7).unwrap();
    assert_eq!(partial, bytes[..file::CHUNK as usize]);
    let mina = world.reload(mina);
    world.phones[mina].held.insert(7, partial);
    world.phones[mina].retained_downloads.insert(7);
    world.settle();
    world.command(
        mina,
        Command::ResumeDownload {
            handle: 7,
            checkpoint,
            done: 1,
        },
    );
    world.settle();
    assert_eq!(progress(&world, mina, 7), vec![(1, 2), (2, 2)]);
    assert!(downloaded(&world, mina, 7));
    assert!(
        !world.phones[mina]
            .asked_list
            .contains(&format!("GET /api/v1/files/{id}/chunks/0"))
    );
    assert_eq!(world.phones[mina].held[&7], bytes);
}

#[test]
fn a_bundle_holds_images_and_videos_and_an_edit_and_a_delete_name_the_files_they_drop() {
    let (mut world, omid, mina, chat) = pair();
    for handle in [1, 2] {
        world.phones[omid].held.insert(handle, Vec::new());
    }
    let mut first = spec(1, ContentKind::Image, 0);
    first.description = Some("the first".to_string());
    // Pixels that do not match their size make no BlurHash, and the file still goes.
    first.thumbnail = Some(Thumbnail {
        width: 4,
        height: 4,
        rgba: vec![1, 2, 3],
    });
    let second = spec(2, ContentKind::Video, 0);
    world.command(
        omid,
        Command::SendFiles {
            reply: None,
            thread: None,
            topic: None,
            chat,
            files: vec![first, second],
            text: None,
        },
    );
    world.settle();
    let files = shown_files(&world, mina, chat);
    let (&seq, (caption, list)) = files.iter().next().unwrap();
    assert_eq!(*caption, None);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].description.as_deref(), Some("the first"));
    assert_eq!(list[0].blurhash, None);
    let mut shown_kind = None;
    for event in &world.phones[mina].events {
        if let Event::Message { message } = event
            && message.seq == seq
            && message.chat == chat
        {
            shown_kind = message.content_kind;
        }
    }
    assert_eq!(shown_kind, Some(ContentKind::MediaBundle));
    let (kept, dropped) = (list[0].clone(), list[1].id);
    // The edit keeps the first and drops the second, which the server then removes.
    world.command(
        omid,
        Command::Edit {
            chat,
            target: Pointer::Seq(seq),
            text: Secret("one left".to_string()),
            files: vec![kept.clone()],
            remove: vec![dropped],
        },
    );
    world.settle();
    let files = shown_files(&world, mina, chat);
    assert_eq!(files[&seq].1, vec![kept.clone()]);
    assert!(
        world
            .files
            .iter()
            .any(|item| item.id == dropped && item.removed)
    );
    world.command(
        mina,
        Command::Download {
            file: list[1].clone(),
            handle: 9,
        },
    );
    world.settle();
    assert_eq!(
        transfer_failed(&world, mina, 9).as_deref(),
        Some("no_such_file")
    );
    world.command(
        omid,
        Command::Delete {
            chat,
            target: Pointer::Seq(seq),
            remove: vec![kept.id],
        },
    );
    world.settle();
    assert!(world.files.iter().all(|item| item.removed));
    assert!(world.errors(omid).is_empty(), "{:?}", world.errors(omid));
}

#[test]
fn music_keeps_its_tags_and_cover_and_voice_keeps_its_preview() {
    let (mut world, omid, mina, chat) = pair();
    for handle in [1, 2, 3, 4] {
        world.phones[omid].held.insert(handle, vec![7; 10]);
    }
    let tagged = |mut one: FileSpec| {
        one.title = Some("Song".to_string());
        one.artist = Some("Band".to_string());
        one.duration = Some(225_500);
        one.waveform = Some((0..64).collect());
        one
    };
    let mut song = tagged(spec(1, ContentKind::Music, 10));
    song.mime = file::MUSIC_TYPE.to_string();
    song.width = Some(300);
    song.height = Some(300);
    song.thumbnail = Some(Thumbnail {
        width: 4,
        height: 4,
        rgba: vec![90; 4 * 4 * 4],
    });
    let plain = tagged(spec(2, ContentKind::File, 10));
    let note = tagged(spec(3, ContentKind::Voice, 10));
    let old_note = spec(4, ContentKind::Voice, 10);
    for one in [song, plain, note, old_note] {
        world.command(
            omid,
            Command::SendFiles {
                reply: None,
                thread: None,
                topic: None,
                chat,
                files: vec![one],
                text: None,
            },
        );
        world.settle();
    }
    assert!(world.errors(omid).is_empty(), "{:?}", world.errors(omid));
    let files = shown_files(&world, mina, chat);
    let mut shown = files.values().map(|(_, list)| list[0].clone());
    let music = shown.next().unwrap();
    assert_eq!(
        (
            music.kind,
            music.mime.as_str(),
            music.title.as_deref(),
            music.artist.as_deref(),
            music.duration,
            music.width
        ),
        (
            ContentKind::Music,
            "audio/mpeg",
            Some("Song"),
            Some("Band"),
            Some(225_500),
            Some(300)
        )
    );
    assert!(music.blurhash.is_some());
    assert_eq!(music.waveform, None);
    let other = shown.next().unwrap();
    assert_eq!(
        (
            other.kind,
            other.title,
            other.artist,
            other.duration,
            other.waveform
        ),
        (ContentKind::File, None, None, None, None)
    );
    let note = shown.next().unwrap();
    assert_eq!(note.kind, ContentKind::Voice);
    assert_eq!((note.title, note.artist), (None, None));
    assert_eq!(note.duration, Some(225_500));
    assert_eq!(note.waveform, Some((0..64).collect()));
    let old_note = shown.next().unwrap();
    assert_eq!((old_note.duration, old_note.waveform), (None, None));
}

#[test]
fn a_message_holds_one_file_or_a_bundle_and_a_client_with_no_device_sends_none() {
    let mut client = Client::new(Auth::Cookie, platform());
    let out = command(
        &mut client,
        Command::SendFiles {
            reply: None,
            thread: None,
            topic: None,
            chat: id(),
            files: vec![spec(1, ContentKind::File, 1)],
            text: None,
        },
    );
    assert!(matches!(&events(&out)[0], Event::Error { code, .. } if code == "no_device"));
    let (mut world, omid, _, chat) = pair();
    let image = |handle| spec(handle, ContentKind::Image, 1);
    let mut mp3 = spec(2, ContentKind::Music, 1);
    mp3.mime = file::MUSIC_TYPE.to_string();
    let bad_shape = "A message holds one file, or up to 20 images and videos";
    for (files, expected) in [
        (Vec::new(), bad_shape),
        (vec![spec(1, ContentKind::Reaction, 1)], bad_shape),
        (vec![image(1), spec(2, ContentKind::Doc, 1)], bad_shape),
        ((0..21).map(image).collect(), bad_shape),
        // Music is an MP3 only, and never in a bundle.
        (
            vec![spec(1, ContentKind::Music, 1)],
            "Music is an MP3 only, of type audio/mpeg",
        ),
        (vec![image(1), mp3], bad_shape),
    ] {
        let before = world.phones[omid].events.len();
        world.command(
            omid,
            Command::SendFiles {
                reply: None,
                thread: None,
                topic: None,
                chat,
                files,
                text: None,
            },
        );
        assert!(matches!(
            &world.phones[omid].events[before..],
            [Event::Error { code, message, .. }] if code == "bad_files" && message == expected
        ));
    }
    world.settle();
    assert_eq!(
        world.asked(omid, &format!("POST /api/v1/chats/{chat}/files")),
        0
    );
}

#[test]
fn an_upload_that_is_refused_or_read_short_stops_and_its_message_is_never_sent() {
    let (mut world, omid, mina, chat) = pair();
    for handle in 1..=4 {
        world.phones[omid].held.insert(handle, vec![5; 10]);
    }
    let send = |world: &mut World, files: Vec<FileSpec>| {
        world.command(
            omid,
            Command::SendFiles {
                reply: None,
                thread: None,
                topic: None,
                chat,
                files,
                text: None,
            },
        );
        world.settle();
    };
    // Every file of a refused bundle is told.
    let create = format!("POST /api/v1/chats/{chat}/files");
    world.fail_rest(omid, &create, RestFault::Answer(403, "forbidden"));
    send(
        &mut world,
        vec![
            spec(1, ContentKind::Image, 10),
            spec(2, ContentKind::Image, 10),
        ],
    );
    assert_eq!(
        transfer_failed(&world, omid, 1).as_deref(),
        Some("forbidden")
    );
    assert_eq!(
        transfer_failed(&world, omid, 2).as_deref(),
        Some("forbidden")
    );
    world.fail_rest(
        omid,
        "PUT /api/v1/files/*",
        RestFault::Answer(409, "chunk_out_of_order"),
    );
    send(&mut world, vec![spec(3, ContentKind::Doc, 10)]);
    assert_eq!(
        transfer_failed(&world, omid, 3).as_deref(),
        Some("chunk_out_of_order")
    );
    world.phones[omid].short_reads = 1;
    send(&mut world, vec![spec(4, ContentKind::Voice, 10)]);
    assert_eq!(
        transfer_failed(&world, omid, 4).as_deref(),
        Some("read_failed")
    );
    assert!(shown_files(&world, mina, chat).is_empty());
    assert!(world.files.iter().all(|item| !item.used));
    // What answers nothing that was asked is ignored.
    world.input(
        omid,
        Input::ChunkRead {
            handle: 99,
            n: 0,
            bytes: Vec::new(),
        },
    );
    world.input(
        omid,
        Input::Fetched {
            id: 99_999,
            status: 200,
            bytes: Vec::new(),
        },
    );
    assert!(world.errors(omid).is_empty(), "{:?}", world.errors(omid));
}

#[test]
fn a_download_that_is_changed_cut_or_unreadable_stops_with_its_reason() {
    let (mut world, omid, mina, chat) = pair();
    world.phones[omid].held.insert(1, vec![5; 10]);
    world.command(
        omid,
        Command::SendFiles {
            reply: None,
            thread: None,
            topic: None,
            chat,
            files: vec![spec(1, ContentKind::File, 10)],
            text: None,
        },
    );
    world.settle();
    let info = shown_files(&world, mina, chat)
        .into_values()
        .next()
        .unwrap()
        .1
        .remove(0);
    let download = |world: &mut World, handle: u64| {
        world.command(
            mina,
            Command::Download {
                file: info.clone(),
                handle,
            },
        );
        world.settle();
    };
    world.garble_chunks = true;
    download(&mut world, 1);
    assert_eq!(
        transfer_failed(&world, mina, 1).as_deref(),
        Some("bad_file")
    );
    world.garble_chunks = false;
    world.fail_rest(mina, "GET /api/v1/files/*", RestFault::Unreadable);
    download(&mut world, 2);
    assert_eq!(
        transfer_failed(&world, mina, 2).as_deref(),
        Some("bad_file")
    );
    world.fail_rest(
        mina,
        "GET /api/v1/files/*",
        RestFault::Answer(404, "no_such_file"),
    );
    download(&mut world, 3);
    assert_eq!(
        transfer_failed(&world, mina, 3).as_deref(),
        Some("no_such_file")
    );
    // A chunk's answer handed back as a plain reply cannot be its bytes.
    world.command(
        mina,
        Command::Download {
            file: info.clone(),
            handle: 4,
        },
    );
    let (asked, _) = world.phones[mina].gets.pop_front().unwrap();
    world.input(
        mina,
        Input::Reply {
            id: asked,
            status: 200,
            body: "{}".to_string(),
        },
    );
    assert_eq!(
        transfer_failed(&world, mina, 4).as_deref(),
        Some("bad_reply")
    );
    // The one that is whole still comes down.
    download(&mut world, 5);
    assert!(downloaded(&world, mina, 5));
    assert_eq!(world.phones[mina].held[&5], vec![5; 10]);
}

fn call_events(world: &World, phone: usize) -> Vec<ShownCallEvent> {
    let mut list = Vec::new();
    for event in &world.phones[phone].events {
        if let Event::CallEvent { event } = event {
            list.push(event.clone());
        }
    }
    list
}

fn last_call_output(world: &World, phone: usize) -> Output {
    world.phones[phone].call_outputs.last().unwrap().clone()
}

/// What the relay does with text from a device's `text` track: saves it in the call, and every
/// device in it reads it back from the `events` track.
fn relay_text(world: &mut World, from: usize, to: &[usize]) -> CallEvent {
    let Output::CallText {
        chat,
        call_seq,
        frame,
    } = last_call_output(world, from)
    else {
        panic!("no text went up");
    };
    let device = world.phones[from].device.unwrap();
    let event = world.call_event(chat, call_seq, CallEventKind::Text, device, Some(frame));
    for &p in to {
        world.input(
            p,
            Input::CallEvent {
                event: event.clone(),
            },
        );
    }
    event
}

fn start_call(world: &mut World, from: usize, to: usize, chat: Ulid) -> u64 {
    world.command(
        from,
        Command::StartCall {
            chat,
            video: true,
            voice: true,
            record: false,
        },
    );
    world.settle();
    let mut ring = None;
    for event in &world.phones[to].events {
        if let Event::Message { message } = event
            && message.content_kind == Some(ContentKind::Call)
        {
            ring = Some(message.clone());
        }
    }
    // The start is a message, and its delivery is the ring.
    let ring = ring.unwrap();
    assert_eq!(
        ring.call,
        Some(CallBody {
            video: true,
            voice: true,
            record: false,
        })
    );
    assert_eq!(ring.call_outcome, None);
    ring.seq
}

#[test]
fn a_call_rings_is_declined_joined_written_in_and_replayed() {
    let (mut world, omid, mina, chat) = pair();
    let call_seq = start_call(&mut world, omid, mina, chat);

    // Mina declines, and Omid sees it inside the call.
    world.command(mina, Command::DeclineCall { chat, call_seq });
    world.settle();
    let declined = call_events(&world, omid);
    assert_eq!(declined.len(), 1);
    assert_eq!(declined[0].kind, CallEventKind::Decline);
    assert_eq!(declined[0].n, 1);
    assert!(!declined[0].mine);

    // Both join: the same secret, each its own index, the same path.
    world.command(
        omid,
        Command::JoinCall {
            chat,
            call_seq,
            record: false,
        },
    );
    world.command(
        mina,
        Command::JoinCall {
            chat,
            call_seq,
            record: false,
        },
    );
    let Output::JoinCall {
        path,
        key: omid_key,
        index_list,
        ..
    } = last_call_output(&world, omid)
    else {
        panic!("no join went out");
    };
    let Output::JoinCall { key: mina_key, .. } = last_call_output(&world, mina) else {
        panic!("no join went out");
    };
    assert_eq!(path, format!("/api/v1/calls/{chat}/{call_seq}/moq"));
    assert_eq!(omid_key.secret, mina_key.secret);
    assert_ne!(omid_key.index, mina_key.index);
    assert_eq!(index_list.len(), 2);

    // Text written in the call reaches both, once, even when it comes twice.
    world.command(
        omid,
        Command::CallText {
            chat,
            call_seq,
            text: Secret("سلام in the call".to_string()),
        },
    );
    let event = relay_text(&mut world, omid, &[omid, mina]);
    world.input(mina, Input::CallEvent { event });
    world.settle();
    let mina_saw = call_events(&world, mina);
    // The decline went to her other devices, not back to the one that sent it.
    assert_eq!(mina_saw.len(), 1);
    assert_eq!(
        mina_saw[0].text,
        Some(Secret("سلام in the call".to_string()))
    );
    assert_eq!(mina_saw[0].kind, CallEventKind::Text);
    assert!(!mina_saw[0].mine);
    let omid_saw = call_events(&world, omid);
    assert!(omid_saw.last().unwrap().mine);
    assert_eq!(omid_saw.last().unwrap().text, mina_saw[0].text);
    // The chat itself holds no row for it.
    assert!(
        !world
            .texts(mina, chat)
            .iter()
            .any(|text| text.contains("in the call"))
    );

    // The app restarts and replays the call from its archive, which kept every row of it.
    let reader = world.reload(mina);
    world.settle();
    world.command(reader, Command::OpenChat { chat });
    world.settle();
    let replay = call_events(&world, reader);
    assert_eq!(replay.len(), 2);
    assert_eq!(replay[1].text, Some(Secret("سلام in the call".to_string())));

    // Leaving tells the call code, and a second leave does nothing.
    world.command(omid, Command::LeaveCall { chat });
    assert!(matches!(
        last_call_output(&world, omid),
        Output::LeaveCall { .. }
    ));
    let count = world.phones[omid].call_outputs.len();
    world.command(omid, Command::LeaveCall { chat });
    assert_eq!(world.phones[omid].call_outputs.len(), count);
}

#[test]
fn text_in_a_call_that_does_not_check_out_shows_its_problem() {
    let (mut world, omid, mina, chat) = pair();
    let call_seq = start_call(&mut world, omid, mina, chat);
    // Not joined yet: nothing to write in.
    world.command(
        omid,
        Command::CallText {
            chat,
            call_seq,
            text: Secret("too early".to_string()),
        },
    );
    assert_eq!(error_count(&world, omid, "not_in_call"), 1);
    world.command(
        omid,
        Command::JoinCall {
            chat,
            call_seq,
            record: false,
        },
    );
    world.command(
        omid,
        Command::CallText {
            chat,
            call_seq,
            text: Secret("checked".to_string()),
        },
    );
    let good = relay_text(&mut world, omid, &[]);

    let mut changed = good.clone();
    changed.n = 10;
    changed.body.as_mut().unwrap().0[5] ^= 1;
    let mut unsigned = good.clone();
    unsigned.n = 11;
    unsigned.signature = None;
    let mut stranger = good.clone();
    stranger.n = 12;
    stranger.device = Ulid::from_bytes([77; 16]);
    for event in [changed, unsigned, stranger] {
        world.input(mina, Input::CallEvent { event });
    }
    world.settle();
    let problems: Vec<Option<Problem>> = call_events(&world, mina)
        .iter()
        .map(|event| event.problem)
        .collect();
    assert_eq!(
        problems,
        vec![
            Some(Problem::BadSignature),
            Some(Problem::Malformed),
            Some(Problem::UnknownDevice)
        ]
    );
}

#[test]
fn a_joined_call_gets_the_new_key_when_the_chat_moves_on_and_there_is_one_call_at_a_time() {
    let (mut world, omid, mina, chat) = pair();
    let call_seq = start_call(&mut world, omid, mina, chat);
    world.command(
        omid,
        Command::JoinCall {
            chat,
            call_seq,
            record: false,
        },
    );
    let Output::JoinCall { key: first, .. } = last_call_output(&world, omid) else {
        panic!("no join went out");
    };
    // A week on, the next send changes the key first, and the call follows it.
    world.advance(8 * DAY);
    tell(&mut world, omid, chat, "after a week");
    let Output::CallKey { key: next, .. } = last_call_output(&world, omid) else {
        panic!("no new key went out");
    };
    assert_eq!(next.epoch, first.epoch + 1);
    assert_ne!(next.secret, first.secret);

    // Joining another call leaves this one first.
    world.command(
        omid,
        Command::JoinCall {
            chat,
            call_seq: call_seq + 100,
            record: false,
        },
    );
    let outputs = &world.phones[omid].call_outputs;
    assert!(matches!(
        outputs[outputs.len() - 2],
        Output::LeaveCall { .. }
    ));
    assert!(matches!(
        outputs[outputs.len() - 1],
        Output::JoinCall { .. }
    ));

    // A chat this device is not in has no call to join.
    world.command(
        omid,
        Command::JoinCall {
            chat: Ulid::from_bytes([88; 16]),
            call_seq: 1,
            record: false,
        },
    );
    assert_eq!(error_count(&world, omid, "not_joined"), 1);

    // Declining needs the socket.
    world.offline(mina);
    world.command(mina, Command::DeclineCall { chat, call_seq });
    assert_eq!(error_count(&world, mina, "offline"), 1);
}

#[cfg(feature = "script")]
#[test]
fn client_scripts_resume_from_saved_actions_and_keep_one_durable_send() {
    use keryx_core::client::{ScriptRequest, ScriptResult};
    use keryx_core::script::{Arguments, Decision, Operation, Policy, Progress, RunKey, Runner};

    let (mut world, omid, mina, chat) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let request = 40;
    let key = RunKey {
        device: world.device_of(omid),
        chat,
        request,
    };
    world.input(
        omid,
        Input::Frame {
            text: serde_json::to_string(&ServerFrame::ScriptClaimState {
                reference: None,
                chat,
                seq: request,
                claim: Some(keryx_core::protocol::ScriptClaim {
                    device: key.device,
                    action: keryx_core::protocol::ScriptClaimAction::Run,
                    at: world.now,
                }),
            })
            .unwrap(),
        },
    );
    let source = format!(
        r#"
sent, err = keryx.send("{chat}", "invoice reminder", task="Remind Mina today")
hits, err = keryx.search_messages("invoice", task="Find the reminder that was sent")
if hits["hit_list"]:
    opened, err = keryx.ui_goto("message", ["{chat}", sent["seq"]], task="Open the saved reminder")
    print("Navigation", err["code"])
print("Matches", len(hits["hit_list"]))
"#
    );
    let mut runner = Runner::new(
        key,
        ScriptRequest {
            api_version: 1,
            title: Secret("Find the invoice".to_string()),
            preview: Secret("Share the result of the reminder".to_string()),
            source: Secret(source),
            previous_request: None,
        },
    );
    let mut policy = Policy {
        available: [
            Operation::SendText,
            Operation::SearchMessages,
            Operation::UiGoto,
        ]
        .into_iter()
        .collect(),
        ..Policy::default()
    };
    let save = |world: &mut World, phone, runner: &mut Runner, policy: &Policy| {
        let Progress::Save { revision, journal } = runner.progress(policy) else {
            panic!("expected a save");
        };
        let persisted = serde_json::to_string(&journal).unwrap();
        let acknowledged = |event: &Event| {
            matches!(
                event,
                Event::ScriptRunSaved { chat: got, request: seq, revision: saved }
                    if *got == chat && *seq == request && *saved == revision
            )
        };
        world.input(
            phone,
            Input::SaveScriptRun {
                journal: Secret(persisted.clone()),
            },
        );
        assert!(!world.phones[phone].events.iter().any(acknowledged));
        world.settle();
        assert!(world.phones[phone].events.iter().any(acknowledged));
        assert!(!runner.saved(revision + 1));
        assert!(runner.saved(revision));
        persisted
    };
    let restore = |world: &mut World, phone, expected: &str| {
        world.input(phone, Input::ReadScriptRuns);
        let Some(Event::ScriptRuns { journal_list, .. }) = world.phones[phone]
            .events
            .iter()
            .rev()
            .find(|event| matches!(event, Event::ScriptRuns { .. }))
        else {
            panic!("expected a saved script run");
        };
        assert_eq!(journal_list.len(), 1);
        assert_eq!(journal_list[0].0, expected);
        Runner::restored(serde_json::from_str(&journal_list[0].0).unwrap())
    };

    save(&mut world, omid, &mut runner, &policy);
    save(&mut world, omid, &mut runner, &policy);
    let Progress::Approve(action) = runner.progress(&policy) else {
        panic!("expected send approval");
    };
    assert_eq!(action.task.0, "Remind Mina today");
    assert_eq!(action.arguments.description(), "Send a text message");
    assert!(runner.decide(&mut policy, Decision::Always));
    let executing = save(&mut world, omid, &mut runner, &policy);
    let Progress::Run { id: send, action } = runner.progress(&policy) else {
        panic!("expected send");
    };
    world.submit(omid, send, action.arguments.command().unwrap(), Vec::new());
    world.settle();
    assert_eq!(world.texts(mina, chat), ["invoice reminder"]);
    assert!(world.phones[mina].events.iter().any(|event| matches!(
        event, Event::Message { message } if message.ai_generated
            && message.text.as_ref().is_some_and(|text| text.0 == "invoice reminder")
    )));

    // The operation has been saved by the server, but its outcome has yet to reach the journal.
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let mut runner = restore(&mut world, omid, &executing);
    let Progress::Run { id, action } = runner.progress(&policy) else {
        panic!("expected recovery");
    };
    assert_eq!(id, send);
    world.submit(omid, id, action.arguments.command().unwrap(), Vec::new());
    world.settle();
    let Some(OutboxStatus::Succeeded { seq: Some(seq) }) = world.outbox_status(omid, id) else {
        panic!("expected saved outbox receipt");
    };
    assert!(runner.completed(id, Ok(json!({"seq": seq}))));
    save(&mut world, omid, &mut runner, &policy);
    let waiting = save(&mut world, omid, &mut runner, &policy);
    let Progress::Approve(action) = runner.progress(&policy) else {
        panic!("expected search approval");
    };
    assert_eq!(action.arguments.operation(), Operation::SearchMessages);

    let mut runner = restore(&mut world, omid, &waiting);
    assert!(runner.decide(&mut policy, Decision::Yes));
    save(&mut world, omid, &mut runner, &policy);
    let Progress::Run { id, action } = runner.progress(&policy) else {
        panic!("expected search");
    };
    world.command(omid, action.arguments.command().unwrap());
    world.settle();
    let results = world.phones[omid]
        .events
        .iter()
        .rev()
        .find_map(|event| match event {
            Event::MessageHits {
                hit_list,
                done: true,
                more,
                ..
            } => Some(json!({
                "hit_list": hit_list, "more": more,
            })),
            _ => None,
        })
        .unwrap();
    assert_eq!(results["hit_list"].as_array().unwrap().len(), 1);
    assert!(runner.completed(id, Ok(results)));
    save(&mut world, omid, &mut runner, &policy);
    save(&mut world, omid, &mut runner, &policy);
    let Progress::Approve(action) = runner.progress(&policy) else {
        panic!("expected navigation approval");
    };
    assert!(
        matches!(action.arguments, Arguments::UiGoto { destination: keryx_core::script::Destination::Message { chat: target, .. } } if target == chat)
    );
    assert!(runner.decide(&mut policy, Decision::No));
    save(&mut world, omid, &mut runner, &policy);
    save(&mut world, omid, &mut runner, &policy);
    let Progress::Approve(action) = runner.progress(&policy) else {
        panic!("expected output approval");
    };
    assert_eq!(action.task.0, "Share the result of the reminder");
    assert!(
        matches!(&action.arguments, Arguments::ShareResult { text } if text.0 == "Navigation denied\nMatches 1\n")
    );
    assert!(runner.decide(&mut policy, Decision::Yes));
    let done = save(&mut world, omid, &mut runner, &policy);
    let mut runner = restore(&mut world, omid, &done);
    let Progress::Finish { id, result } = runner.progress(&policy) else {
        panic!("expected a result");
    };
    assert_eq!(result.status, "done");
    assert_eq!(result.action_list.len(), 3);
    let send_result = |result: ScriptResult| Command::SendScriptResult {
        chat,
        result: Box::new(result),
    };
    world.submit(omid, id, send_result(result.clone()), Vec::new());
    world.settle();
    world.submit(omid, id, send_result(result.clone()), Vec::new());
    world.settle();
    let [first, second] = world.phones[omid].slots.clone();
    for stored in [
        Device::import(first.as_deref(), None).unwrap(),
        Device::import(None, second.as_deref()).unwrap(),
    ] {
        let shelf: Value = serde_json::from_slice(stored.device.shelf()).unwrap();
        assert!(shelf.get("script_runs").is_none());
        assert_eq!(shelf["script_completions"][0]["request"], request);
    }
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    world.input(omid, Input::ReadScriptRuns);
    assert!(world.phones[omid].events.iter().any(|event| matches!(
        event, Event::ScriptRuns { journal_list, completion_list, .. }
            if journal_list.is_empty() && completion_list.len() == 1
                && completion_list[0].request == request && completion_list[0].status == "done"
    )));
    assert_eq!(world.texts(mina, chat), ["invoice reminder"]);
    assert_eq!(world.phones[mina].events.iter().filter(|event| matches!(
        event, Event::Message { message } if message.script_result.as_deref() == Some(&result)
    )).count(), 1);
}

#[cfg(feature = "script")]
#[test]
fn script_discovery_reports_local_policy_and_deduplicates_a_reply_after_reconnect() {
    use keryx_core::client::{ScriptCapability, ScriptCapabilityStatus, ScriptFunctionState};
    use keryx_core::script::{Grant, Mode, Operation, Policy};

    let (mut world, omid, mina, chat) = pair();
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    let agent = world.account(omid);
    let policy = Policy {
        mode: Mode::ReadOnly,
        grants: [
            (Operation::SearchMessages, Grant::Always),
            (Operation::SendText, Grant::Always),
        ]
        .into_iter()
        .collect(),
        available: [
            Operation::SearchMessages,
            Operation::SendText,
            Operation::UiGoto,
        ]
        .into_iter()
        .collect(),
        ..Policy::default()
    };
    world.input(
        mina,
        Input::SetScriptPolicy {
            agent,
            policy: Some(Box::new(policy)),
        },
    );
    world.command(omid, Command::RequestScriptCapabilities { chat });
    world.settle();
    let response = world.phones[omid]
        .events
        .iter()
        .find_map(|event| match event {
            Event::Message { message } => match message.script_capability.as_deref() {
                Some(ScriptCapability::Response {
                    api_version: 1,
                    status: ScriptCapabilityStatus::Supported,
                    function_list,
                    ..
                }) => Some((message.device, function_list)),
                _ => None,
            },
            _ => None,
        })
        .unwrap();
    assert_eq!(response.0, Some(world.device_of(mina)));
    assert_eq!(
        response
            .1
            .iter()
            .map(|entry| (entry.name.as_str(), entry.state))
            .collect::<Vec<_>>(),
        [
            ("keryx.search_messages", ScriptFunctionState::Allowed),
            ("keryx.send", ScriptFunctionState::Denied),
            ("keryx.ui_goto", ScriptFunctionState::Asks),
        ]
    );
    assert!(response.1.iter().all(|entry| !entry.docs.is_empty()));

    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    world.command(mina, Command::OpenChat { chat });
    world.settle();
    assert_eq!(
        world.phones[omid]
            .events
            .iter()
            .filter(|event| matches!(
                event, Event::Message { message } if matches!(
                    message.script_capability.as_deref(), Some(ScriptCapability::Response { .. })
                )
            ))
            .count(),
        1
    );

    // A redelivery did not send a second response. A fresh request sees the saved policy.
    world.command(omid, Command::RequestScriptCapabilities { chat });
    world.settle();
    assert_eq!(world.phones[omid].events.iter().filter(|event| matches!(
        event, Event::Message { message } if matches!(
            message.script_capability.as_deref(),
            Some(ScriptCapability::Response { api_version: 1, status: ScriptCapabilityStatus::Supported, function_list, .. })
                if function_list.iter().any(|entry| entry.name == "keryx.search_messages" && entry.state == ScriptFunctionState::Allowed)
        )
    )).count(), 2);
}

#[cfg(feature = "script")]
fn script_test_runner(chat: Ulid, request: u64, device: Ulid) -> keryx_core::script::Runner {
    use keryx_core::client::ScriptRequest;
    use keryx_core::script::{RunKey, Runner};

    Runner::new(
        RunKey {
            chat,
            request,
            device,
        },
        ScriptRequest {
            api_version: 1,
            title: Secret("Find the invoice".to_string()),
            preview: Secret("Report the result".to_string()),
            source: Secret("print(1)".to_string()),
            previous_request: None,
        },
    )
}

#[cfg(feature = "script")]
fn show_script_claim(
    world: &mut World,
    phone: usize,
    chat: Ulid,
    seq: u64,
    device: Ulid,
    action: keryx_core::protocol::ScriptClaimAction,
) {
    world.input(
        phone,
        Input::Frame {
            text: serde_json::to_string(&ServerFrame::ScriptClaimState {
                reference: None,
                chat,
                seq,
                claim: Some(keryx_core::protocol::ScriptClaim {
                    device,
                    action,
                    at: world.now,
                }),
            })
            .unwrap(),
        },
    );
}

#[cfg(feature = "script")]
#[test]
fn a_script_checkpoint_requires_this_devices_run_claim_and_an_exact_revision() {
    use keryx_core::protocol::ScriptClaimAction;
    use keryx_core::script::{Policy, Progress};

    let (mut world, omid, mina, chat) = pair();
    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    let request = 23;
    let device = world.device_of(omid);
    let other = world.device_of(mina);
    let mut runner = script_test_runner(chat, request, device);
    let Progress::Save {
        revision: 1,
        journal,
    } = runner.progress(&Policy::default())
    else {
        panic!("expected the first checkpoint");
    };
    let submit = |world: &mut World, journal: String| {
        world.input(
            omid,
            Input::SaveScriptRun {
                journal: Secret(journal),
            },
        );
        world.settle();
    };
    let checkpoint = serde_json::to_string(&journal).unwrap();
    submit(&mut world, checkpoint.clone());
    show_script_claim(
        &mut world,
        omid,
        chat,
        request,
        other,
        ScriptClaimAction::Run,
    );
    submit(&mut world, checkpoint.clone());
    show_script_claim(
        &mut world,
        omid,
        chat,
        request,
        device,
        ScriptClaimAction::Deny,
    );
    submit(&mut world, checkpoint.clone());
    assert_eq!(error_count(&world, omid, "bad_script_journal"), 3);
    assert!(
        !world.phones[omid]
            .events
            .iter()
            .any(|event| matches!(event, Event::ScriptRunSaved { .. }))
    );

    show_script_claim(
        &mut world,
        omid,
        chat,
        request,
        device,
        ScriptClaimAction::Run,
    );
    let mut incorrect_device = serde_json::to_value(&journal).unwrap();
    incorrect_device["key"]["device"] = json!(other);
    submit(&mut world, incorrect_device.to_string());
    let mut skipped_revision = serde_json::to_value(&journal).unwrap();
    skipped_revision["revision"] = json!(2);
    submit(&mut world, skipped_revision.to_string());

    submit(&mut world, checkpoint.clone());
    let mut same_revision_different_content = serde_json::to_value(&journal).unwrap();
    same_revision_different_content["request"]["source"] = json!("print(2)");
    submit(&mut world, same_revision_different_content.to_string());
    submit(&mut world, checkpoint.clone());
    assert_eq!(error_count(&world, omid, "bad_script_journal"), 6);
    assert_eq!(world.phones[omid].events.iter().filter(|event| matches!(
        event, Event::ScriptRunSaved { chat: got, request: seq, revision: 1 } if *got == chat && *seq == request
    )).count(), 2);

    let omid = world.reopen_with_event_store(omid, true);
    world.settle();
    world.input(omid, Input::ReadScriptRuns);
    assert!(world.phones[omid].events.iter().any(|event| matches!(
        event, Event::ScriptRuns { journal_list, .. } if journal_list.len() == 1 && journal_list[0].0 == checkpoint
    )));
}

#[cfg(feature = "script")]
#[test]
fn a_full_disk_delays_the_script_checkpoint_acknowledgement_until_retry() {
    use keryx_core::protocol::ScriptClaimAction;
    use keryx_core::script::{Policy, Progress};

    let (mut world, owner, _, chat) = pair();
    let owner = world.reopen_with_event_store(owner, true);
    world.settle();
    let device = world.device_of(owner);
    let request = 13;
    show_script_claim(
        &mut world,
        owner,
        chat,
        request,
        device,
        ScriptClaimAction::Run,
    );
    let mut runner = script_test_runner(chat, request, device);
    let Progress::Save {
        revision: 1,
        journal,
    } = runner.progress(&Policy::default())
    else {
        panic!("expected a checkpoint");
    };
    let checkpoint = serde_json::to_string(&journal).unwrap();
    world.phones[owner].stall_event_store = true;
    world.input(
        owner,
        Input::SaveScriptRun {
            journal: Secret(checkpoint.clone()),
        },
    );
    let (failed, transaction) = world.take_event_commit(owner);
    let error = StorageError::Full;
    world.input(
        owner,
        storage_reply(failed, EventStoreResult::Failed { error }),
    );
    assert!(
        world.phones[owner]
            .events
            .contains(&Event::StorageFailed { error })
    );
    world.input(owner, Input::ReadScriptRuns);
    assert!(world.phones[owner].events.iter().any(|event| matches!(
        event, Event::ScriptRuns { journal_list, .. } if journal_list.is_empty()
    )));
    assert!(
        !world.phones[owner]
            .events
            .iter()
            .any(|event| matches!(event, Event::ScriptRunSaved { .. }))
    );

    world.input(owner, Input::RetryStorage);
    let (retry, again) = world.take_event_commit(owner);
    assert_ne!(retry, failed);
    assert_eq!(
        serde_json::to_value(again.clone()).unwrap(),
        serde_json::to_value(transaction).unwrap()
    );
    world.input(owner, storage_reply(failed, EventStoreResult::Committed));
    assert!(
        !world.phones[owner]
            .events
            .iter()
            .any(|event| matches!(event, Event::ScriptRunSaved { .. }))
    );
    let stored = world.phones[owner].commit_events(again);
    world.input(owner, storage_reply(retry, stored));
    assert!(world.phones[owner].events.iter().any(|event| matches!(
        event, Event::ScriptRunSaved { chat: got, request: seq, revision: 1 } if *got == chat && *seq == request
    )));
    assert!(runner.saved(1));

    let owner = world.reopen_with_event_store(owner, true);
    world.settle();
    world.input(owner, Input::ReadScriptRuns);
    assert!(world.phones[owner].events.iter().any(|event| matches!(
        event, Event::ScriptRuns { journal_list, .. } if journal_list.len() == 1 && journal_list[0].0 == checkpoint
    )));
}

#[cfg(feature = "script")]
#[test]
fn first_sync_advertises_platform_functions_before_any_agent_chat_opens() {
    use keryx_core::client::{ScriptCapability, ScriptCapabilityStatus, ScriptFunctionState};
    use keryx_core::script::{Grant, Mode, Operation, Policy};

    let (mut world, omid, mina, chat) = pair();
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    let device = world.device_of(mina);
    let account = world.account(mina);
    let agent = world.account(omid);
    world.offline(mina);
    world.command(omid, Command::RequestScriptCapabilities { chat });
    world.settle();

    let mina = world.reopen_phone(mina, Some(account), Some(device));
    world.phones[mina].client = Client::with_storage(
        Auth::Cookie,
        platform(),
        StorageScope {
            hostname: "chat.example".to_string(),
            account,
        },
    )
    .with_script_policy(Policy {
        available: [
            Operation::SearchMessages,
            Operation::SendText,
            Operation::UiGoto,
        ]
        .into(),
        ..Policy::default()
    });
    world.input(
        mina,
        Input::StartStorage {
            resume: true,
            token: None,
        },
    );
    world.settle();
    let response = |world: &World| {
        world.phones[omid]
            .events
            .iter()
            .rev()
            .find_map(|event| match event {
                Event::Message { message } if message.device == Some(device) => {
                    match message.script_capability.as_deref() {
                        Some(ScriptCapability::Response {
                            status: ScriptCapabilityStatus::Supported,
                            function_list,
                            ..
                        }) => Some(
                            function_list
                                .iter()
                                .map(|function| (function.name.clone(), function.state))
                                .collect::<Vec<_>>(),
                        ),
                        _ => None,
                    }
                }
                _ => None,
            })
            .expect("capability reply from this device")
    };
    assert_eq!(
        response(&world),
        ["keryx.search_messages", "keryx.send", "keryx.ui_goto"]
            .map(|name| (name.to_string(), ScriptFunctionState::Asks)),
    );

    world.input(
        mina,
        Input::SetScriptPolicy {
            agent,
            policy: Some(Box::new(Policy {
                mode: Mode::ReadOnly,
                grants: [(Operation::SearchMessages, Grant::Always)].into(),
                navigation_disabled: true,
                ..Policy::default()
            })),
        },
    );
    world.settle();
    world.command(omid, Command::RequestScriptCapabilities { chat });
    world.settle();
    assert_eq!(
        response(&world)
            .into_iter()
            .map(|(_, state)| state)
            .collect::<Vec<_>>(),
        [
            ScriptFunctionState::Allowed,
            ScriptFunctionState::Denied,
            ScriptFunctionState::Denied,
        ]
    );
}

#[cfg(feature = "script")]
#[test]
fn deleting_a_claimed_request_removes_its_private_checkpoint_on_restart() {
    use keryx_core::client::ScriptRequest;
    use keryx_core::protocol::ScriptClaimAction;
    use keryx_core::script::{Policy, Progress};

    let (mut world, omid, mina, chat) = pair();
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    world.command(
        omid,
        Command::SendScriptRequest {
            chat,
            request: Box::new(ScriptRequest {
                api_version: 1,
                title: Secret("Find the invoice".to_string()),
                preview: Secret("Search the local messages".to_string()),
                source: Secret("print(1)".to_string()),
                previous_request: None,
            }),
            reply: None,
        },
    );
    world.settle();
    let request = world.phones[mina]
        .events
        .iter()
        .find_map(|event| match event {
            Event::Message { message } if message.script_request.is_some() => Some(message.seq),
            _ => None,
        })
        .expect("script request saved");
    let device = world.device_of(mina);
    show_script_claim(
        &mut world,
        mina,
        chat,
        request,
        device,
        ScriptClaimAction::Run,
    );
    let mut runner = script_test_runner(chat, request, device);
    let Progress::Save { journal, .. } = runner.progress(&Policy::default()) else {
        panic!("initial script checkpoint");
    };
    let encoded = serde_json::to_string(&journal).unwrap();
    world.input(
        mina,
        Input::SaveScriptRun {
            journal: Secret(encoded.clone()),
        },
    );
    world.settle();
    world.input(mina, Input::ReadScriptRuns);
    assert!(
        matches!(world.phones[mina].events.last(), Some(Event::ScriptRuns { journal_list, .. })
        if journal_list.len() == 1)
    );

    world.command(
        omid,
        Command::Delete {
            chat,
            target: Pointer::Seq(request),
            remove: vec![],
        },
    );
    world.settle();
    let mina = world.reopen_with_event_store(mina, false);
    world.settle();
    world.input(mina, Input::ReadScriptRuns);
    assert!(
        matches!(world.phones[mina].events.last(), Some(Event::ScriptRuns { journal_list, .. })
        if journal_list.is_empty())
    );
    world.input(
        mina,
        Input::SaveScriptRun {
            journal: Secret(encoded),
        },
    );
    assert_eq!(error_count(&world, mina, "bad_script_journal"), 1);
}

#[cfg(feature = "script")]
#[test]
fn offline_script_discovery_gets_one_reply_after_sync_and_no_reply_loop() {
    use keryx_core::client::{ScriptCapability, ScriptCapabilityStatus};

    let (mut world, omid, mina, chat) = pair();
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    let device = world.device_of(mina);
    world.offline(mina);
    world.command(omid, Command::RequestScriptCapabilities { chat });
    world.settle();
    let request = world.phones[omid]
        .events
        .iter()
        .rev()
        .find_map(|event| match event {
            Event::Sent { chat: got, seq, .. } if *got == chat => Some(*seq),
            _ => None,
        })
        .unwrap();
    let responses = |world: &World| {
        world.phones[omid].events.iter().filter(|event| matches!(
            event, Event::Message { message } if message.device == Some(device) && matches!(
                message.script_capability.as_deref(),
                Some(ScriptCapability::Response { api_version: 1, request: prior, status: ScriptCapabilityStatus::Unsupported, function_list })
                    if *prior == request && function_list.is_empty()
            )
        )).count()
    };
    assert_eq!(responses(&world), 0);
    world.online(mina);
    world.settle();
    assert_eq!(responses(&world), 1);

    world.offline(mina);
    world.online(mina);
    world.command(mina, Command::OpenChat { chat });
    world.settle();
    assert_eq!(responses(&world), 1);
    assert_eq!(world.sent_frames(omid, "send"), 1);
}

#[cfg(feature = "script")]
#[test]
fn the_device_rejects_an_auto_policy_for_an_agent_the_account_does_not_own() {
    use keryx_core::client::{ScriptCapability, ScriptCapabilityStatus};
    use keryx_core::script::{Mode, Operation, Policy};

    let (mut world, omid, mina, chat) = pair();
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    let agent = world.account(omid);
    world.input(
        mina,
        Input::SetScriptPolicy {
            agent,
            policy: Some(Box::new(Policy {
                mode: Mode::Auto,
                available: [Operation::SendText].into_iter().collect(),
                ..Policy::default()
            })),
        },
    );
    world.settle();
    assert_eq!(error_count(&world, mina, "no_permission"), 1);
    world.command(omid, Command::RequestScriptCapabilities { chat });
    world.settle();
    assert!(world.phones[omid].events.iter().any(|event| matches!(
        event, Event::Message { message } if matches!(
            message.script_capability.as_deref(),
            Some(ScriptCapability::Response { status: ScriptCapabilityStatus::Unsupported, .. })
        )
    )));
}

#[test]
fn malformed_encrypted_capabilities_are_archived_as_errors_without_an_automatic_reply() {
    use keryx_core::protocol::Header;

    let (mut world, omid, mina, chat) = pair();
    let mina = world.reopen_with_event_store(mina, true);
    world.settle();
    let device = world.phones[omid].client.device().unwrap();
    let header = Header {
        chat,
        device: device.record().device,
        kind: Kind::Content,
        content_kind: Some(ContentKind::ScriptCapability),
        encrypted: true,
        epoch: Some(device.epoch(chat).unwrap()),
        pointer_seq: None,
        call_seq: None,
        topic: None,
        thread_seq: None,
        client_sent_at: world.now,
    };
    let encoded = [
        br#"{"type":"request","api_version":0}"#.as_slice(),
        br#"{"type":"request"}"#.as_slice(),
        br#"{"type":"response","api_version":1,"request":0,"status":"unsupported","function_list":[]}"#.as_slice(),
    ]
    .into_iter()
    .map(|body| device.seal(&header, body).unwrap())
    .collect::<Vec<_>>();
    let mut seq_list = Vec::new();
    for (body, signature) in encoded {
        seq_list.push(world.append(MessageFrame {
            chat,
            seq: 0,
            hidden: false,
            device: Some(header.device),
            kind: Some(header.kind),
            content_kind: header.content_kind,
            encrypted: Some(true),
            epoch: header.epoch,
            pointer_seq: None,
            topic: None,
            thread_seq: None,
            client_sent_at: Some(header.client_sent_at),
            server_saved_at: Some(world.now),
            body: Some(Bytes(body)),
            signature: Some(Bytes(signature.to_vec())),
        }));
    }
    world.settle();
    assert_eq!(world.sent_frames(mina, "send"), 0);
    for seq in seq_list {
        assert_eq!(
            world.phones[mina].archive_problems[&(chat, seq)],
            Problem::Malformed
        );
        assert!(world.phones[mina].events.iter().any(|event| matches!(
            event, Event::Message { message } if message.seq == seq && message.chat == chat
                && message.problem == Some(Problem::Malformed) && message.script_capability.is_none()
        )));
    }
}
