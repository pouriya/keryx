#![cfg(feature = "script")]

use keryx_core::client::{ScriptFunctionState, ScriptRequest, ScriptResult, Secret};
use keryx_core::script::{
    Arguments, Decision, Grant, Journal, Mode, Operation, Policy, Progress, RunKey, Runner,
};
use keryx_core::ulid::Ulid;
use serde_json::{Value, json};

const CHAT: &str = "00000000000000000000000002";
const SEARCH: &str = r#"keryx.search_messages("invoice", reason="Find the invoice")"#;

fn runner(api_version: u32, source: impl Into<String>) -> Runner {
    Runner::new(
        RunKey {
            device: Ulid::from_bytes([1; 16]),
            chat: Ulid::parse(CHAT).unwrap(),
            request: 9,
        },
        ScriptRequest {
            api_version,
            title: Secret("Find the invoice".to_string()),
            preview: Secret("Report what the search found".to_string()),
            source: Secret(source.into()),
            previous_request: None,
        },
    )
}

fn policy(available: &[Operation]) -> Policy {
    Policy {
        available: available.iter().copied().collect(),
        ..Policy::default()
    }
}

fn save(runner: &mut Runner, policy: &Policy) -> Journal {
    let Progress::Save { revision, journal } = runner.progress(policy) else {
        panic!("expected a checkpoint");
    };
    assert_eq!(revision, journal.revision());
    assert!(runner.saved(revision));
    *journal
}

fn result(runner: &mut Runner, policy: &Policy) -> ScriptResult {
    let Progress::Finish { result, .. } = runner.progress(policy) else {
        panic!("expected a terminal observation");
    };
    assert_eq!(result.request, 9);
    result
}

#[test]
fn policy_reports_the_same_states_the_script_uses_at_execution() {
    let mut policy = policy(&[
        Operation::SearchMessages,
        Operation::SendText,
        Operation::OpenChat,
    ]);
    assert_eq!(policy.mode, Mode::Restricted);
    assert_eq!(
        policy.state(Operation::OpenMessage),
        ScriptFunctionState::Unavailable
    );
    policy
        .grants
        .insert(Operation::SearchMessages, Grant::Never);
    policy.grants.insert(Operation::SendText, Grant::Always);

    for mode in [Mode::Restricted, Mode::Auto, Mode::ReadOnly] {
        policy.mode = mode;
        let entries = policy.functions();
        assert_eq!(entries.len(), 3);
        assert!(
            entries
                .iter()
                .all(|entry| entry.signature.contains("reason") && !entry.docs.is_empty())
        );
        assert_eq!(entries[0].state, ScriptFunctionState::Denied);
        assert_eq!(
            entries[1].state,
            if mode == Mode::ReadOnly {
                ScriptFunctionState::Denied
            } else {
                ScriptFunctionState::Allowed
            }
        );
        assert_eq!(entries[2].state, ScriptFunctionState::Asks);
    }

    let mut run = runner(
        1,
        format!(
            r#"
value, err = keryx.send("{CHAT}", "Hello", reason="Reply to the sender")
print(err["code"])
"#
        ),
    );
    save(&mut run, &policy);
    save(&mut run, &policy);
    save(&mut run, &policy);
    save(&mut run, &policy);
    let Progress::Approve(action) = run.progress(&policy) else {
        panic!("expected only the result approval");
    };
    assert_eq!(
        action.arguments,
        Arguments::ShareResult {
            text: Secret("denied\n".to_string())
        }
    );
}

#[test]
fn an_unavailable_operation_can_take_an_alternate_branch_without_running() {
    let mut policy = policy(&[Operation::SearchMessages]);
    policy
        .grants
        .insert(Operation::SearchMessages, Grant::Always);
    let source = format!(
        r#"
_, nav_error = keryx.open_chat("{CHAT}", reason="Return to the conversation")
if nav_error["code"] == "unavailable":
    hits, error = {SEARCH}
    print(hits["count"] if error == None else error["code"])
"#
    );
    let mut run = runner(1, source);
    // Persist the unavailable action and its error before reaching the alternate.
    for _ in 0..5 {
        save(&mut run, &policy);
    }
    let Progress::Run { id, action } = run.progress(&policy) else {
        panic!("expected the search after the unavailable navigation");
    };
    assert_eq!(action.arguments.operation(), Operation::SearchMessages);
    assert!(run.completed(id, Ok(json!({"count": 2}))));
    save(&mut run, &policy);
    save(&mut run, &policy);
    let Progress::Approve(action) = run.progress(&policy) else {
        panic!("expected to show the alternate outcome");
    };
    assert_eq!(
        action.arguments,
        Arguments::ShareResult {
            text: Secret("2\n".to_string())
        }
    );
}

#[test]
fn a_no_applies_once_and_never_applies_to_following_calls() {
    let mut policy = policy(&[Operation::SearchMessages]);
    let mut run = runner(
        1,
        format!(
            r#"
for attempt in range(3):
    _, err = {SEARCH}
    print(err["code"])
"#
        ),
    );
    save(&mut run, &policy);
    save(&mut run, &policy);
    assert!(matches!(run.progress(&policy), Progress::Approve(_)));
    assert!(run.decide(&mut policy, Decision::No));
    save(&mut run, &policy);
    save(&mut run, &policy);
    assert_eq!(
        policy.state(Operation::SearchMessages),
        ScriptFunctionState::Asks
    );
    assert!(matches!(run.progress(&policy), Progress::Approve(_)));
    assert!(run.decide(&mut policy, Decision::Never));
    assert_eq!(
        policy.state(Operation::SearchMessages),
        ScriptFunctionState::Denied
    );
    for _ in 0..4 {
        save(&mut run, &policy);
    }
    let Progress::Approve(action) = run.progress(&policy) else {
        panic!("expected approval for the concatenated output");
    };
    assert_eq!(
        action.arguments,
        Arguments::ShareResult {
            text: Secret("denied\ndenied\ndenied\n".to_string())
        }
    );
    assert!(run.decide(&mut policy, Decision::No));
    save(&mut run, &policy);
    let result = result(&mut run, &policy);
    assert_eq!(result.status, "output_denied");
    assert_eq!(result.output, None);
    assert_eq!(
        result.action_list,
        vec![json!({"operation":"keryx.search_messages","status":"denied"}); 3]
    );
}

#[test]
fn execution_waits_for_the_exact_checkpoint_and_outcome_id() {
    let mut policy = policy(&[Operation::SearchMessages]);
    let mut run = runner(1, SEARCH);
    assert!(!run.decide(&mut policy, Decision::Yes));
    save(&mut run, &policy);
    save(&mut run, &policy);
    assert!(run.decide(&mut policy, Decision::Yes));
    let Progress::Save { revision, journal } = run.progress(&policy) else {
        panic!("approval must be saved before execution");
    };
    assert!(!run.saved(revision - 1));
    assert!(matches!(run.progress(&policy), Progress::Save { .. }));
    assert!(!run.completed(Ulid::parse(CHAT).unwrap(), Ok(Value::Null)));

    let mut run = Runner::restored(*journal);
    let Progress::Run { id, .. } = run.progress(&policy) else {
        panic!("a saved approval can execute after reopening");
    };
    assert!(!run.completed(Ulid::parse(CHAT).unwrap(), Ok(Value::Null)));
    assert!(!run.stop());
    assert!(run.completed(id, Err("offline".to_string())));
    assert!(!run.completed(id, Ok(Value::Null)));
    save(&mut run, &policy);
    assert!(run.stop());
    save(&mut run, &policy);
    let result = result(&mut run, &policy);
    assert_eq!(result.status, "stopped");
    assert_eq!(
        result.action_list,
        [json!({"operation":"keryx.search_messages","status":"offline"})]
    );
}

#[test]
fn replay_aborts_if_the_saved_call_does_not_match() {
    let mut policy = policy(&[Operation::SearchMessages]);
    let mut run = runner(1, SEARCH);
    save(&mut run, &policy);
    save(&mut run, &policy);
    assert!(run.decide(&mut policy, Decision::Yes));
    save(&mut run, &policy);
    let Progress::Run { id, .. } = run.progress(&policy) else {
        panic!("expected a search");
    };
    assert!(run.completed(id, Ok(json!({"count": 2}))));
    let mut journal = serde_json::to_value(save(&mut run, &policy)).unwrap();
    journal["request"]["source"] =
        json!(r#"keryx.search_messages("another query", reason="Find the invoice")"#);
    let mut run = Runner::restored(serde_json::from_value(journal).unwrap());
    save(&mut run, &policy);
    let result = result(&mut run, &policy);
    assert_eq!(result.status, "script_replay_mismatch");
    assert_eq!(result.output, None);
}

#[test]
fn unsupported_versions_imports_invalid_source_and_blank_reasons_fail_closed() {
    let policy = policy(&[Operation::SearchMessages]);
    for (api_version, source, status) in [
        (2, SEARCH, "unsupported"),
        (1, r#"load("external.star", "run")"#, "bad_script"),
        (1, "if True", "bad_script"),
        (
            1,
            r#"keryx.search_messages("invoice", reason="  ")"#,
            "script_error",
        ),
        (1, r#"keryx.search_messages("invoice")"#, "script_error"),
        (
            1,
            r#"keryx.search_messages(" ", reason="Find it")"#,
            "script_error",
        ),
    ] {
        let mut run = runner(api_version, source);
        save(&mut run, &policy);
        save(&mut run, &policy);
        let result = result(&mut run, &policy);
        assert_eq!(result.status, status, "{source}");
        assert_eq!(result.output, None, "{source}");
        assert!(result.action_list.is_empty(), "{source}");
    }
}

#[test]
fn source_and_print_limits_account_for_utf8_and_the_final_newline() {
    let mut policy = Policy::default();
    let prefix = "print(\"é\" * 12287 + \"x\")\n#";
    let at_source_limit = format!("{prefix}{}", "z".repeat(64 * 1024 - prefix.len()));
    let mut run = runner(1, at_source_limit.clone());
    save(&mut run, &policy);
    save(&mut run, &policy);
    let Progress::Approve(action) = run.progress(&policy) else {
        panic!("text within the limit must be shown for approval");
    };
    assert_eq!(action.reason.0, "Report what the search found");
    let Arguments::ShareResult { text } = action.arguments else {
        panic!("expected printed output");
    };
    assert_eq!(text.0.len(), 24 * 1024);
    assert!(text.0.ends_with("éx\n"));
    assert!(run.decide(&mut policy, Decision::Yes));
    save(&mut run, &policy);
    assert_eq!(result(&mut run, &policy).output, Some(json!(text)));

    for (source, status) in [
        (format!("{at_source_limit}z"), "bad_script"),
        (r#"print("é" * 12288)"#.to_string(), "script_output_limit"),
    ] {
        let mut run = runner(1, source);
        save(&mut run, &policy);
        save(&mut run, &policy);
        let result = result(&mut run, &policy);
        assert_eq!(result.status, status);
        assert_eq!(result.output, None);
    }
}

#[test]
fn the_hundred_and_first_action_returns_a_terminal_limit_error() {
    let mut policy = policy(&[Operation::SearchMessages]);
    policy
        .grants
        .insert(Operation::SearchMessages, Grant::Never);
    let mut run = runner(1, format!("for n in range(101):\n    {SEARCH}"));
    save(&mut run, &policy);
    for _ in 0..100 {
        save(&mut run, &policy);
        save(&mut run, &policy);
    }
    save(&mut run, &policy);
    let result = result(&mut run, &policy);
    assert_eq!(result.status, "script_action_limit");
    assert_eq!(result.action_list.len(), 100);
    assert!(
        result
            .action_list
            .iter()
            .all(|receipt| receipt["status"] == "denied")
    );
}

#[test]
fn a_compute_only_script_honors_the_evaluator_deadline() {
    let policy = Policy::default();
    let mut run = runner(1, "for n in range(2000000000):\n    pass\n");
    save(&mut run, &policy);
    save(&mut run, &policy);
    assert_eq!(result(&mut run, &policy).status, "script_timeout");
}

#[test]
fn the_heap_limit_stops_a_script_before_its_next_operation() {
    let policy = policy(&[Operation::SearchMessages]);
    let source = format!(
        r#"
chunk = "x" * 1000000
parts = []
for n in range(40):
    parts.append(chunk + str(n))
{SEARCH}
"#
    );
    let mut run = runner(1, source);
    save(&mut run, &policy);
    save(&mut run, &policy);
    let result = result(&mut run, &policy);
    assert_eq!(result.status, "script_memory_limit");
    assert_eq!(result.output, None);
    assert!(result.action_list.is_empty());
}
