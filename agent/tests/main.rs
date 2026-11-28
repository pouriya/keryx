use std::fs;
use std::process::{Command, Output};

use keryx_agent::store::{EventKind, NewEvent, Store};
use keryx_core::client::{
    ArchiveRows, EventStoreRequest, EventStoreResult, EventTransaction, SnapshotWrite,
};
use keryx_core::protocol::{Bytes, MessageFrame};
use keryx_core::ulid::Ulid;
use tempfile::TempDir;

const TEMPLATE: &str = include_str!("../src/agent.toml");

fn agent(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_keryx-agent"))
        .args(args)
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).to_string()
}

/// Writes `body` as agent.toml in a new directory and runs `check` on it.
fn check(body: &str) -> Output {
    let directory = TempDir::new().unwrap();
    let path = directory.path().join("agent.toml");
    fs::write(&path, body).unwrap();
    agent(&["--config", path.to_str().unwrap(), "check"])
}

#[test]
fn bare_command_prints_its_long_help_and_exits_zero() {
    let bare = agent(&[]);
    assert!(bare.status.success());
    assert!(text(&bare.stdout).contains("Every command needs --config"));
    assert!(text(&bare.stdout).contains("check"));
}

#[test]
fn config_is_required_with_no_default() {
    let output = agent(&["check"]);
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("--config is required"));
}

#[test]
fn the_template_is_fine() {
    let output = check(TEMPLATE);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stdout),
        "agent.toml is fine: 0 wake rules, 0 skills\n"
    );
    assert!(output.stderr.is_empty());
}

#[test]
fn a_failed_core_commit_keeps_neither_the_archive_row_nor_the_wake() {
    let directory = TempDir::new().unwrap();
    let mut store = Store::open(directory.path()).unwrap();
    let chat = Ulid::new().unwrap();
    let message = MessageFrame::hidden(chat, 1, Some(1));
    let wake = NewEvent {
        kind: EventKind::Message,
        chat: Some(chat),
        topic: None,
        thread_seq: None,
        seq: Some(1),
        body: serde_json::json!({"event": "message"}),
        until: None,
    };
    let request = |slot| EventStoreRequest::Commit {
        transaction: Box::new(EventTransaction {
            archive: Some(ArchiveRows {
                message_list: vec![message.clone()],
                ..ArchiveRows::default()
            }),
            snapshot: Some(SnapshotWrite {
                slot,
                bytes: Bytes(vec![5]),
            }),
            ..EventTransaction::default()
        }),
    };
    assert!(
        store
            .core_request(request(2), std::slice::from_ref(&wake), 1)
            .is_err()
    );
    assert!(store.message_row(chat, 1).unwrap().is_none());
    assert!(store.waiting_events(1).unwrap().is_empty());
    for _ in 0..2 {
        assert!(matches!(
            store
                .core_request(request(1), std::slice::from_ref(&wake), 1)
                .unwrap(),
            EventStoreResult::Committed
        ));
    }
    drop(store);
    let store = Store::open(directory.path()).unwrap();
    assert!(store.message_row(chat, 1).unwrap().is_some());
    assert_eq!(store.slots().unwrap()[1], Some(vec![5]));
    assert_eq!(store.waiting_events(1).unwrap().len(), 1);
}

#[test]
fn a_second_runtime_cannot_open_the_same_agent_directory() {
    let directory = TempDir::new().unwrap();
    let lock = fs::File::create(directory.path().join("agent.lock")).unwrap();
    lock.try_lock().unwrap();
    let path = directory.path().join("agent.toml");
    let body = TEMPLATE.replace("/var/lib/keryx-agent", directory.path().to_str().unwrap());
    fs::write(&path, body).unwrap();
    let output = agent(&["--config", path.to_str().unwrap(), "run"]);
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("already running in this directory"));
    assert!(!directory.path().join("agent.db").exists());
}

#[cfg(unix)]
#[test]
fn the_template_with_every_commented_part_on_is_fine() {
    let mut body = String::new();
    for line in TEMPLATE.lines() {
        // Uncomment `# key = ...` and `# [table]` lines, but not the prose ones.
        let Some(uncommented) = line.strip_prefix("# ") else {
            body.push_str(line);
            body.push('\n');
            continue;
        };
        let is_setting = match uncommented.split_once(" = ") {
            Some((key, _)) => !key.contains(' '),
            None => uncommented.starts_with('['),
        };
        if is_setting {
            body.push_str(uncommented);
        } else {
            body.push_str(line);
        }
        body.push('\n');
    }
    let directory = TempDir::new().unwrap();
    let script = directory.path().join("sara.star");
    let skills = directory.path().join("skills");
    fs::write(&script, "def wake(event):\n    return True\n").unwrap();
    fs::create_dir(&skills).unwrap();
    let stt = directory.path().join("keryx-stt");
    let tts = directory.path().join("keryx-tts");
    let taraneh = directory.path().join("ggml-model-f16.bin");
    let cilla = directory.path().join("cilla");
    fs::write(&taraneh, []).unwrap();
    fs::create_dir(&cilla).unwrap();
    fs::write(cilla.join("model.safetensors"), []).unwrap();
    speech_cli(
        &stt,
        r#"{"version":1,"sources":{"taraneh":{"model_files":["."],"languages":["fa","en"]}}}"#,
        "printf '%s\\n' '{\"elapsed_ms\":15000}'",
    );
    speech_cli(
        &tts,
        r#"{"version":1,"sources":{"cilla":{"model_files":["model.safetensors"],"voices":["woman"]}}}"#,
        "printf '%s\\n' '{\"elapsed_ms\":19000}'",
    );
    let body = body
        .replace("\"01J...\"", "\"01JC0000000000000000000000\"")
        .replace(
            "\"/var/lib/keryx-agent/wake/sara.star\"",
            &format!("{script:?}"),
        )
        .replace("\"/var/lib/keryx-agent/skills\"", &format!("{skills:?}"))
        .replace("\"/usr/local/bin/keryx-stt\"", &format!("{stt:?}"))
        .replace("\"/usr/local/bin/keryx-tts\"", &format!("{tts:?}"))
        .replace(
            "\"/usr/local/share/keryx/voice/taraneh/ggml-model-f16.bin\"",
            &format!("{taraneh:?}"),
        )
        .replace(
            "\"/usr/local/share/keryx/voice/cilla\"",
            &format!("{cilla:?}"),
        );
    let output = check(&body);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stdout),
        "agent.toml is fine: 1 wake rule, 0 skills\n"
    );
}

#[cfg(unix)]
fn speech_cli(path: &std::path::Path, capabilities: &str, measure: &str) {
    use std::os::unix::fs::PermissionsExt;

    let body = format!(
        "#!/bin/sh\ncase \"$1\" in\ncapabilities) printf '%s\\n' '{capabilities}' ;;\n\
         measure) {measure} ;;\n*) exit 1 ;;\nesac\n"
    );
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

#[cfg(unix)]
#[test]
fn configured_speech_tools_must_be_available_and_compatible() {
    let directory = TempDir::new().unwrap();
    let binary = directory.path().join("keryx-stt");
    let model = directory.path().join("taraneh.ggml");
    speech_cli(
        &binary,
        r#"{"version":2,"sources":{"taraneh":{"model_files":["."],"languages":["fa"]}}}"#,
        "exit 1",
    );
    let body = format!(
        "{TEMPLATE}\n[voice.stt]\nbinary = {binary:?}\nsource = \"taraneh\"\nmodel = {model:?}\nlanguage = \"fa\"\n"
    );
    let output = check(&body);
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("unsupported CLI version 2"));

    let capabilities =
        r#"{"version":1,"sources":{"taraneh":{"model_files":["."],"languages":["fa"]}}}"#;
    speech_cli(&binary, capabilities, "exit 1");
    let output = check(&body);
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("voice.stt: model file"));
    fs::write(&model, []).unwrap();
    let output = check(&body);
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("voice.stt: startup measurement failed"));
    assert!(text(&output.stderr).contains("\"msg\":\"Speech startup probe failed\""));

    speech_cli(
        &binary,
        capabilities,
        "printf '%s\\n' '{\"elapsed_ms\":\"fast\"}'",
    );
    let output = check(&body);
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("voice.stt: invalid startup measurement result"));

    speech_cli(
        &binary,
        capabilities,
        "printf '%s\\n' '{\"elapsed_ms\":15000}'",
    );
    let output = check(&body);
    assert!(output.status.success(), "{}", text(&output.stderr));
}

#[test]
fn speech_speed_cutoffs_include_two_and_ten_seconds() {
    use std::time::Duration;

    use keryx_agent::speech::Speed;

    for (elapsed_ms, expected) in [
        (2_000, "fast"),
        (2_001, "normal"),
        (10_000, "normal"),
        (10_001, "slow"),
    ] {
        let speed = Speed::from(Duration::from_millis(elapsed_ms));
        assert_eq!(serde_json::to_value(speed).unwrap(), expected);
    }
}

#[test]
fn settings_left_out_take_their_defaults() {
    let output = check(
        "url = \"https://keryx.example\"\ntoken = \"t\"\nwords = \"w\"\ndirectory = \"/agent\"\n\
         [llm]\nurl = \"https://llm.example\"\nkey = \"k\"\nmodel = \"m\"\n",
    );
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stdout),
        "agent.toml is fine: 0 wake rules, 0 skills\n"
    );
}

#[test]
fn every_system_template_is_compiled_and_tested_before_startup() {
    let (before, rest) = TEMPLATE.split_once("\nsystem = \"\"\"\n").unwrap();
    let (_, after) = rest.split_once("\n\"\"\"\n").unwrap();
    let body = format!(
        "{before}\nsystem = '{{{{ not_a_template_variable }}}}'\n{after}\
         \n[[wake]]\naction = \"wake\"\n[wake.prompt]\nsystem = '{{{{ owner.missing_field }}}}'\n\
         [[wake]]\naction = \"ignore\"\n[wake.prompt]\nsystem = '{{% if nickname_list %}}'\n"
    );
    let output = check(&body);
    assert!(!output.status.success());
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("prompt.system: unknown template variables: not_a_template_variable"),
        "{stderr}"
    );
    assert!(
        stderr.contains("wake #1 prompt.system: undefined value"),
        "{stderr}"
    );
    assert!(
        stderr.contains("wake #2 prompt.system: syntax error"),
        "{stderr}"
    );
}

#[test]
fn an_unknown_key_stops_and_says_where() {
    let output = check(&TEMPLATE.replace("[search]\n", "[search]\nfuzzy = true\n"));
    assert!(!output.status.success());
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("Could not read the configuration"),
        "{stderr}"
    );
    assert!(stderr.contains("fuzzy"), "{stderr}");
}

#[test]
fn a_missing_required_key_stops() {
    let output = check(&TEMPLATE.replace("words = \"...\"", ""));
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("words"));
}

#[test]
fn every_problem_is_listed_at_once() {
    let mut body = TEMPLATE
        .replace(
            "url = \"http://127.0.0.1:7777\"",
            "url = \"ws://127.0.0.1:7777\"",
        )
        .replace("https://api.openai.com/v1", "api.openai.com")
        .replace(
            "protocol = \"chat_completions\"",
            "protocol = \"responses\"",
        )
        .replace("timezone = \"UTC\"", "timezone = \"Mars/Olympus\"")
        .replace("storage_warn = 0.8", "storage_warn = 1.5")
        .replace(
            "directory = \"/var/lib/keryx-agent\"",
            "directory = \"keryx-agent\"",
        )
        .replace(
            "# [skills]\n# directory = \"/var/lib/keryx-agent/skills\"",
            "[skills]\ndirectory = \"skills\"",
        );
    body.push_str(
        "\n[[wake]]\nchat_type = [\"room\"]\ncontent_kind = [\"gif\"]\nevent = [\"poke\"]\n\
         chat = [\"nope\"]\ntopic = [\"01JC0000000000000000000000\", \"bad\"]\n\
         script = \"wake.star\"\naction = \"maybe\"\n",
    );
    let output = check(&body);
    assert!(!output.status.success());
    let stderr = text(&output.stderr);
    for expected in [
        "is not fine:",
        "url must start with http:// or https://",
        "llm.url must start with http:// or https://",
        "llm.protocol is \"responses\"",
        "timezone \"Mars/Olympus\" is not a known IANA zone",
        "limits.storage_warn is 1.5",
        "directory must be an absolute path",
        "skills.directory must be an absolute path",
        "wake #1 script must be an absolute path",
        "wake #1 action is \"maybe\"",
        "wake #1 chat_type has an unknown \"room\"",
        "wake #1 content_kind has an unknown \"gif\"",
        "wake #1 event has an unknown \"poke\"",
        "wake #1 chat has \"nope\", which is not an id",
        "wake #1 topic has \"bad\", which is not an id",
    ] {
        assert!(
            stderr.contains(expected),
            "{expected} missing from {stderr}"
        );
    }
    assert!(!stderr.contains("01JC0000000000000000000000"), "{stderr}");
}

#[test]
fn an_empty_wake_list_is_refused() {
    let output = check(&format!(
        "{TEMPLATE}\n[[wake]]\nchat_type = []\naction = \"wake\"\n"
    ));
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("chat_type"));
}

#[test]
fn a_secret_needs_its_hosts() {
    let output = check(&format!(
        "{TEMPLATE}\n[secrets]\ngithub = {{ value = \"x\", hosts = [] }}\n"
    ));
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("hosts"));
}

#[test]
fn logging_flags_are_accepted_before_or_after_the_command() {
    let directory = TempDir::new().unwrap();
    let path = directory.path().join("agent.toml");
    fs::write(&path, TEMPLATE).unwrap();
    let path = path.to_str().unwrap();
    for flag in ["--quiet", "--info", "--debug", "--trace"] {
        let before = agent(&[flag, "--config", path, "check"]);
        assert!(before.status.success(), "{flag}");
        let after = agent(&["check", "--config", path, flag]);
        assert!(after.status.success(), "{flag}");
    }
}
