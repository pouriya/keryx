//! The schema's rules, and the storage trait's own promises.

use keryx::storage::sqlite::Sqlite;
use keryx::storage::{
    BuiltInRole, NewAccount, NewAccountKeys, NewDevice, NewSession, Registered, SetupLink, Storage,
    SyncFrom,
};
use keryx_core::protocol::{CallEventKind, CallOutcome};
use keryx_core::ulid::Ulid;
use rusqlite::{Connection, params};
use tempfile::TempDir;

const SCHEMA: &str = include_str!("../src/storage/sqlite.sql");

fn database() -> Connection {
    let connection = Connection::open_in_memory().unwrap();
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .unwrap();
    connection.execute_batch(SCHEMA).unwrap();
    connection
}

fn id(byte: u8) -> [u8; 16] {
    [byte; 16]
}

fn account(connection: &Connection, byte: u8, username: &str) {
    connection
        .execute(
            "INSERT INTO account (id, username, created_at) VALUES (?1, ?2, 1)",
            params![id(byte), username],
        )
        .unwrap();
}

fn device(connection: &Connection, byte: u8, owner: u8) {
    connection
        .execute(
            "INSERT INTO device (id, account_id, signing_public_key, master_stamp, platform, os,
             os_version, first_ip, last_ip, created_at, last_active_at)
             VALUES (?1, ?2, x'00', x'00', 0, 'linux', '7', 'ip', 'ip', 1, 1)",
            params![id(byte), id(owner)],
        )
        .unwrap();
}

fn direct(connection: &Connection, byte: u8, low: u8, high: u8) -> rusqlite::Result<usize> {
    connection.execute(
        "INSERT INTO conversation (id, type, direct_low, direct_high, created_at)
         VALUES (?1, ?2, ?3, ?4, 1)",
        params![id(byte), if low == high { 0 } else { 1 }, id(low), id(high)],
    )
}

fn message(
    connection: &Connection,
    chat: u8,
    seq: i64,
    device_byte: u8,
    kind: i64,
    content_kind: Option<i64>,
    epoch: Option<i64>,
) -> rusqlite::Result<usize> {
    connection.execute(
        "INSERT INTO message (conversation_id, seq, device_id, kind, content_kind, encrypted, epoch,
         client_sent_at, server_saved_at, signature, body)
         VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, 1, 1, x'00', x'00')",
        params![id(chat), seq, id(device_byte), kind, content_kind, epoch],
    )
}

/// A world with two accounts, a device each, and a chat.
fn world() -> Connection {
    let connection = database();
    account(&connection, 1, "sara_x");
    account(&connection, 2, "babak_x");
    device(&connection, 11, 1);
    device(&connection, 12, 2);
    direct(&connection, 30, 1, 2).unwrap();
    connection
}

#[test]
fn every_field_names_the_feature_that_needs_it() {
    let mut inside_table = false;
    let mut commented = false;
    let mut checked = 0;
    for line in SCHEMA.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("CREATE TABLE") {
            inside_table = true;
            commented = false;
            continue;
        }
        if trimmed.starts_with(')') && inside_table && !line.starts_with(' ') {
            inside_table = false;
            continue;
        }
        if !inside_table {
            continue;
        }
        if trimmed.starts_with("-- [") {
            commented = true;
            continue;
        }
        if trimmed.starts_with("--") {
            continue;
        }
        let mut words = trimmed.split_whitespace();
        let first = words.next().unwrap_or("");
        let second = words.next().unwrap_or("");
        let is_column = first.chars().all(|c| c.is_ascii_lowercase() || c == '_')
            && !first.is_empty()
            && ["BLOB", "TEXT", "INTEGER"].contains(&second);
        if is_column {
            assert!(commented, "{first} names no feature");
            commented = false;
            checked += 1;
        }
    }
    assert!(checked > 90, "the check read only {checked} fields");
}

#[test]
fn every_table_is_strict() {
    let connection = database();
    let mut statement = connection
        .prepare("SELECT name, strict FROM pragma_table_list WHERE schema = 'main' AND type = 'table' AND name NOT LIKE 'sqlite_%'")
        .unwrap();
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .unwrap();
    let mut count = 0;
    for row in rows {
        let (name, strict) = row.unwrap();
        assert_eq!(strict, 1, "{name}");
        count += 1;
    }
    assert!(count > 20, "{count}");
}

#[test]
fn usernames_are_lowercase_handles_not_starting_with_a_digit() {
    let connection = database();
    for username in ["", "Sara", "1sara", "سارا", "sa ra", "sa-ra"] {
        assert!(
            connection
                .execute(
                    "INSERT INTO account (id, username, created_at) VALUES (?1, ?2, 1)",
                    params![id(1), username],
                )
                .is_err(),
            "{username}"
        );
    }
    account(&connection, 1, "s");
    assert!(
        connection
            .execute(
                "INSERT INTO account (id, username, created_at) VALUES (?1, 's', 1)",
                params![id(2)],
            )
            .is_err()
    );
}

#[test]
fn account_rows_require_the_username_suffix_of_their_account_type() {
    let connection = database();
    account(&connection, 1, "sara_x");
    for username in ["sara_agent", "sara_group", "sara_channel"] {
        assert!(
            connection
                .execute(
                    "UPDATE account SET username = ?1 WHERE id = ?2",
                    params![username, id(1)],
                )
                .is_err()
        );
    }
    for username in ["helper_x", "helper_group", "helper_channel"] {
        assert!(connection
            .execute(
                "INSERT INTO account (id, username, owner_id, created_at) VALUES (?1, ?2, ?3, 1)",
                params![id(2), username, id(1)],
            )
            .is_err());
    }
    connection
        .execute(
            "INSERT INTO account (id, username, owner_id, created_at) VALUES (?1, ?2, ?3, 1)",
            params![id(2), "helper_group_agent", id(1)],
        )
        .unwrap();
}

#[test]
fn a_pair_gets_one_chat_and_their_order_is_fixed() {
    let connection = world();
    assert!(direct(&connection, 31, 1, 2).is_err());
    assert!(
        direct(&connection, 31, 2, 1).is_err(),
        "low must come first"
    );
    direct(&connection, 31, 1, 1).unwrap();
    assert!(direct(&connection, 32, 1, 1).is_err(), "one self chat");
    assert!(
        connection
            .execute(
                "INSERT INTO conversation (id, type, created_at) VALUES (?1, 1, 1)",
                params![id(33)],
            )
            .is_err(),
        "a direct chat names its pair"
    );
    assert!(
        connection
            .execute(
                "INSERT INTO conversation (id, type, direct_low, direct_high, created_at)
                 VALUES (?1, 2, ?2, ?3, 1)",
                params![id(33), id(1), id(2)],
            )
            .is_err(),
        "a group has no pair"
    );
    connection
        .execute(
            "INSERT INTO conversation (id, type, username_base, created_at) VALUES (?1, 2, 'group1', 1)",
            params![id(33)],
        )
        .unwrap();
}

#[test]
fn a_message_is_whole_or_only_its_sequence_id() {
    let connection = world();
    message(&connection, 30, 1, 11, 0, Some(0), Some(1)).unwrap();

    // Partly wiped is refused, field by field.
    for column in [
        "device_id",
        "encrypted",
        "client_sent_at",
        "signature",
        "body",
    ] {
        assert!(
            connection
                .execute(
                    &format!("UPDATE message SET {column} = NULL WHERE seq = 1"),
                    [],
                )
                .is_err(),
            "{column}"
        );
    }
    connection
        .execute(
            "UPDATE message SET device_id = NULL, kind = NULL, content_kind = NULL, encrypted = NULL,
             epoch = NULL, client_sent_at = NULL, server_saved_at = 9, signature = NULL, body = NULL
             WHERE seq = 1",
            [],
        )
        .unwrap();
    // A wiped row keeps the time it was wiped, so sync hands it on.
    assert!(
        connection
            .execute(
                "UPDATE message SET server_saved_at = NULL WHERE seq = 1",
                []
            )
            .is_err()
    );
}

#[test]
fn kinds_and_their_fields_go_together() {
    let connection = world();
    // 21 does not exist. Ownership offers must be encrypted.
    assert!(message(&connection, 30, 1, 11, 0, Some(21), Some(1)).is_err());
    assert!(message(&connection, 30, 1, 11, 5, None, Some(1)).is_err());
    assert!(message(&connection, 30, 1, 11, 0, None, Some(1)).is_err());
    assert!(message(&connection, 30, 1, 11, 1, Some(0), Some(1)).is_err());
    // An edit or delete needs its target.
    assert!(message(&connection, 30, 1, 11, 1, None, Some(1)).is_err());
    assert!(message(&connection, 30, 1, 11, 2, None, Some(1)).is_err());
    // An encrypted message and a commit need their epoch.
    assert!(message(&connection, 30, 1, 11, 0, Some(0), None).is_err());
    assert!(message(&connection, 30, 1, 11, 3, None, None).is_err());
    // A notice is unencrypted.
    assert!(message(&connection, 30, 1, 11, 4, None, Some(1)).is_err());
    message(&connection, 30, 1, 11, 0, Some(16), Some(1)).unwrap();
    message(&connection, 30, 2, 11, 0, Some(17), Some(1)).unwrap();
    message(&connection, 30, 3, 11, 0, Some(18), Some(1)).unwrap();
    message(&connection, 30, 4, 11, 0, Some(19), Some(1)).unwrap();
    message(&connection, 30, 5, 11, 0, Some(20), Some(1)).unwrap();
    assert!(
        connection
            .execute(
                "UPDATE message SET encrypted = 0 WHERE conversation_id = ?1 AND seq = 5",
                [id(30)]
            )
            .is_err()
    );
}

#[test]
fn the_first_commit_for_an_epoch_wins() {
    let connection = world();
    message(&connection, 30, 1, 11, 3, None, Some(1)).unwrap();
    assert!(message(&connection, 30, 2, 12, 3, None, Some(1)).is_err());
    message(&connection, 30, 2, 12, 3, None, Some(2)).unwrap();
    // A message under the same epoch is not a commit, so it is fine.
    message(&connection, 30, 3, 12, 0, Some(0), Some(2)).unwrap();
    // One sequence id, once.
    assert!(message(&connection, 30, 3, 12, 0, Some(0), Some(2)).is_err());
}

#[test]
fn a_device_has_both_its_end_and_its_statement_or_neither() {
    let connection = world();
    for set in ["terminated_at = 5", "revocation = x'00'"] {
        assert!(
            connection
                .execute(
                    &format!("UPDATE device SET {set} WHERE id = ?1"),
                    params![id(11)]
                )
                .is_err(),
            "{set}"
        );
    }
    connection
        .execute(
            "UPDATE device SET terminated_at = 5, revocation = x'00' WHERE id = ?1",
            params![id(11)],
        )
        .unwrap();
}

#[test]
fn foreign_keys_hold_and_a_chat_takes_its_rows_with_it() {
    let connection = world();
    assert!(
        connection
            .execute(
                "INSERT INTO member (conversation_id, account_id, joined_seq) VALUES (?1, ?2, 0)",
                params![id(30), id(99)],
            )
            .is_err()
    );
    connection
        .execute(
            "INSERT INTO member (conversation_id, account_id, joined_seq) VALUES (?1, ?2, 0)",
            params![id(30), id(1)],
        )
        .unwrap();
    message(&connection, 30, 1, 11, 0, Some(0), Some(1)).unwrap();
    connection
        .execute("DELETE FROM conversation WHERE id = ?1", params![id(30)])
        .unwrap();
    let left: i64 = connection
        .query_row("SELECT COUNT(*) FROM message", [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 0);
    let left: i64 = connection
        .query_row("SELECT COUNT(*) FROM member", [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 0);
    // Devices are never deleted while their account lives.
    assert!(
        connection
            .execute("DELETE FROM account WHERE id = ?1", params![id(1)])
            .is_err()
    );
}

#[test]
fn a_challenge_has_only_the_four_purposes() {
    let connection = world();
    for purpose in [0, 1, 2, 3] {
        connection
            .execute(
                "INSERT INTO challenge (value, account_id, purpose, expires_at) VALUES (?1, ?2, ?3, 1)",
                params![vec![purpose as u8], id(1), purpose],
            )
            .unwrap();
    }
    assert!(
        connection
            .execute(
                "INSERT INTO challenge (value, account_id, purpose, expires_at) VALUES (x'09', ?1, 4, 1)",
                params![id(1)],
            )
            .is_err()
    );
}

#[tokio::test]
async fn one_file_with_the_classic_journal_and_opening_twice_keeps_everything() {
    let directory = TempDir::new().unwrap();
    let path = directory.path().join("keryx.db");
    let storage = Sqlite::open(&path).unwrap();
    let role_id = Ulid::new().unwrap();
    let role = || BuiltInRole {
        id: role_id,
        scope: 0,
        name: "member",
        permission_list: vec!["directory.search".to_string()],
    };
    storage.seed_roles(vec![role()]).await.unwrap();
    // A second seed leaves it as it is, and does not fail.
    storage.seed_roles(vec![role()]).await.unwrap();
    assert_eq!(
        storage.permission_names().await.unwrap(),
        vec!["directory.search".to_string()]
    );
    let id = Ulid::new().unwrap();
    let new_account = NewAccount {
        id,
        username: "sara_x".to_string(),
        display_name: None,
        password_hash: None,
        admin: false,
        all_folder: Ulid::new().unwrap(),
        setup: None,
        now: 1,
    };
    assert!(storage.create_account(new_account).await.unwrap());
    assert!(
        storage
            .server_permitted(id, "directory.search")
            .await
            .unwrap()
    );
    assert!(
        !storage
            .server_permitted(id, "account.create")
            .await
            .unwrap()
    );
    drop(storage);

    let mut name_list = Vec::new();
    for entry in std::fs::read_dir(directory.path()).unwrap() {
        name_list.push(entry.unwrap().file_name().to_string_lossy().to_string());
    }
    assert_eq!(name_list, vec!["keryx.db".to_string()]);
    let check = Connection::open(&path).unwrap();
    let mode: String = check
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "delete");
    drop(check);

    let again = Sqlite::open(&path).unwrap();
    let account = again.account_by_id(id).await.unwrap().unwrap();
    assert_eq!(account.username, "sara_x");
}

#[tokio::test]
async fn a_setup_link_says_whether_it_is_unknown_used_or_expired() {
    let directory = TempDir::new().unwrap();
    let path = directory.path().join("keryx.db");
    let storage = Sqlite::open(&path).unwrap();
    let id = Ulid::new().unwrap();
    let hash = [7u8; 32];
    storage
        .create_account(NewAccount {
            id,
            username: "sara_x".to_string(),
            display_name: None,
            password_hash: None,
            admin: false,
            all_folder: Ulid::new().unwrap(),
            setup: Some((hash, 100)),
            now: 1,
        })
        .await
        .unwrap();
    assert!(matches!(
        storage.setup_link([9u8; 32], 50).await.unwrap(),
        SetupLink::Unknown
    ));
    let SetupLink::Ready(ready) = storage.setup_link(hash, 50).await.unwrap() else {
        panic!("the link is inside its 7 days");
    };
    assert_eq!(ready.username, "sara_x");
    assert!(
        storage
            .finish_setup(id, hash, "hash".to_string(), 50)
            .await
            .unwrap()
    );
    assert!(matches!(
        storage.setup_link(hash, 500).await.unwrap(),
        SetupLink::Used
    ));

    let expired = Ulid::new().unwrap();
    storage
        .create_account(NewAccount {
            id: expired,
            username: "old_x".to_string(),
            display_name: None,
            password_hash: None,
            admin: false,
            all_folder: Ulid::new().unwrap(),
            setup: Some(([8u8; 32], 100)),
            now: 1,
        })
        .await
        .unwrap();
    assert!(matches!(
        storage.setup_link([8u8; 32], 101).await.unwrap(),
        SetupLink::Expired
    ));
    assert!(
        !storage
            .finish_setup(expired, [8u8; 32], "hash".to_string(), 101)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn two_registrations_for_the_same_session_create_only_one_device_and_notice() {
    let (_directory, storage, connection) = registration_world().await;
    let session = Ulid::from_bytes(id(2));
    let (a, b) = tokio::join!(
        storage.register_device(new_device(11), session, None),
        storage.register_device(new_device(12), session, None),
    );
    let notice = match (a.unwrap(), b.unwrap()) {
        (Registered::Saved(notice), Registered::HasDevice)
        | (Registered::HasDevice, Registered::Saved(notice)) => notice,
        _ => panic!("one registration must win and one must find the bound session"),
    };
    let winner = notice.device.unwrap();
    let loser = if winner == Ulid::from_bytes(id(11)) {
        12
    } else {
        11
    };
    let account = Ulid::from_bytes(id(1));
    let devices = storage.list_devices(account).await.unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].id, winner);
    let sessions = storage.list_sessions(account).await.unwrap();
    assert_eq!(sessions[0].device, Some(winner));
    assert_eq!(registration_counts(&connection), (1, 1));
    let issued: Vec<u8> = connection
        .query_row("SELECT value FROM challenge", [], |row| row.get(0))
        .unwrap();
    assert_eq!(issued, id(loser));
}

#[tokio::test]
async fn a_revoked_session_cannot_consume_a_device_id_or_create_a_notice() {
    let (_directory, storage, connection) = registration_world().await;
    let account = Ulid::from_bytes(id(1));
    let session = Ulid::from_bytes(id(2));
    assert!(storage.delete_session(account, session).await.unwrap());
    assert!(matches!(
        storage
            .register_device(new_device(11), session, None)
            .await
            .unwrap(),
        Registered::NoSession
    ));
    assert!(storage.list_devices(account).await.unwrap().is_empty());
    assert_eq!(registration_counts(&connection), (0, 2));
}

#[tokio::test]
async fn failed_device_notice_rolls_back_the_device_session_and_issued_id() {
    let (_directory, storage, connection) = registration_world().await;
    connection
        .execute_batch(
            "CREATE TRIGGER fail_notice BEFORE INSERT ON message WHEN NEW.kind = 4
             BEGIN SELECT RAISE(ABORT, 'test device notice failure'); END;",
        )
        .unwrap();
    let session = Ulid::from_bytes(id(2));
    assert!(
        storage
            .register_device(new_device(11), session, None)
            .await
            .is_err()
    );
    let account = Ulid::from_bytes(id(1));
    assert!(storage.list_devices(account).await.unwrap().is_empty());
    assert_eq!(
        storage.list_sessions(account).await.unwrap()[0].device,
        None
    );
    assert_eq!(registration_counts(&connection), (0, 2));
    connection
        .execute_batch("DROP TRIGGER fail_notice;")
        .unwrap();
    assert!(matches!(
        storage.register_device(new_device(11), session, None).await.unwrap(),
        Registered::Saved(notice) if notice.seq == 1
    ));
    assert_eq!(registration_counts(&connection), (1, 1));
}

async fn registration_world() -> (TempDir, Sqlite, Connection) {
    let directory = TempDir::new().unwrap();
    let path = directory.path().join("keryx.db");
    let storage = Sqlite::open(&path).unwrap();
    let connection = Connection::open(&path).unwrap();
    account(&connection, 1, "sara_x");
    let account = Ulid::from_bytes(id(1));
    storage
        .set_account_keys(
            account,
            NewAccountKeys {
                master_public: vec![1; 32],
                account_public: vec![2; 32],
                account_stamp: vec![3; 64],
                invite_public: vec![4; 32],
                invite_stamp: vec![5; 64],
            },
            Ulid::from_bytes(id(30)),
            1,
        )
        .await
        .unwrap();
    storage
        .create_session(NewSession {
            id: Ulid::from_bytes(id(2)),
            token_hash: [4; 32],
            account,
            device: None,
            now: 1,
            expires_at: 20,
        })
        .await
        .unwrap();
    for candidate in [11, 12] {
        storage
            .create_challenge(id(candidate).to_vec(), account, 2, 20, 1)
            .await
            .unwrap();
    }
    (directory, storage, connection)
}

fn new_device(candidate: u8) -> NewDevice {
    NewDevice {
        id: Ulid::from_bytes(id(candidate)),
        account: Ulid::from_bytes(id(1)),
        public_key: vec![candidate; 32],
        stamp: vec![candidate; 64],
        platform: 0,
        os: "test".to_string(),
        os_version: String::new(),
        web_platform: None,
        web_platform_version: None,
        ip: String::new(),
        now: 10,
    }
}

fn registration_counts(connection: &Connection) -> (i64, i64) {
    connection
        .query_row(
            "SELECT (SELECT COUNT(*) FROM message WHERE kind = 4), (SELECT COUNT(*) FROM challenge)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

#[tokio::test]
async fn calls_still_open_at_startup_end_and_keep_an_answer() {
    let directory = TempDir::new().unwrap();
    let path = directory.path().join("keryx.db");
    let storage = Sqlite::open(&path).unwrap();
    let connection = Connection::open(&path).unwrap();
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .unwrap();
    account(&connection, 1, "sara_x");
    account(&connection, 2, "babak_x");
    device(&connection, 11, 1);
    device(&connection, 12, 2);
    direct(&connection, 30, 1, 2).unwrap();
    connection
        .execute(
            "INSERT INTO member (conversation_id, account_id, joined_seq)
             VALUES (?1, ?2, 0), (?1, ?3, 0)",
            params![id(30), id(1), id(2)],
        )
        .unwrap();
    // 1 rings, 2 was answered and has a join, 3 ended long ago, 4 is text.
    for seq in 1..=3 {
        message(&connection, 30, seq, 11, 0, Some(8), Some(1)).unwrap();
    }
    message(&connection, 30, 4, 11, 0, Some(0), Some(1)).unwrap();
    connection
        .execute(
            "INSERT INTO call (conversation_id, call_seq, n, kind, device_id, server_at, outcome)
             VALUES (?1, 2, 1, ?3, ?2, 5, NULL), (?1, 3, 1, ?4, ?5, 7, 0)",
            params![
                id(30),
                id(12),
                CallEventKind::Join as u8,
                CallEventKind::End as u8,
                id(11)
            ],
        )
        .unwrap();

    storage.end_open_calls(500).await.unwrap();

    let chat = Ulid::from_bytes(id(30));
    let page = storage
        .sync(Ulid::from_bytes(id(1)), Some(chat), SyncFrom::Since(0), 100)
        .await
        .unwrap();
    assert!(!page.more);
    let rows = |call_seq: u64| -> Vec<(u64, CallEventKind, i64, Option<CallOutcome>)> {
        let mut row_list = Vec::new();
        for event in &page.call_list {
            if event.call_seq == call_seq {
                row_list.push((event.n, event.kind, event.server_at, event.outcome));
            }
        }
        row_list
    };
    // The one ringing ends as missed, by its caller's device, now.
    assert_eq!(
        rows(1),
        vec![(1, CallEventKind::End, 500, Some(CallOutcome::Missed))]
    );
    let rang = page
        .call_list
        .iter()
        .find(|event| event.call_seq == 1)
        .unwrap();
    assert_eq!(rang.device, Ulid::from_bytes(id(11)));
    // The answered one keeps its answer.
    assert_eq!(
        rows(2),
        vec![
            (1, CallEventKind::Join, 5, None),
            (2, CallEventKind::End, 500, Some(CallOutcome::Answered))
        ]
    );
    // One already ended is left as it was, and text is not a call.
    assert_eq!(
        rows(3),
        vec![(1, CallEventKind::End, 7, Some(CallOutcome::Missed))]
    );
    assert!(rows(4).is_empty());
}

#[tokio::test]
async fn times_come_in_pages_seen_then_received_then_neither_and_hidden_times_do_not_order() {
    let directory = TempDir::new().unwrap();
    let path = directory.path().join("keryx.db");
    let storage = Sqlite::open(&path).unwrap();
    let connection = Connection::open(&path).unwrap();
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .unwrap();
    // Account 1 sends; 2 to 7 are the other members, each with a device 12 to 17.
    for byte in 1..=7 {
        account(&connection, byte, &format!("member_{byte}"));
        device(&connection, 10 + byte, byte);
    }
    let topic = id(90);
    connection
        .execute(
            "INSERT INTO conversation (id, type, username_base, topics_on, created_at)
             VALUES (?1, 2, 'group1', 1, 1)",
            params![id(40)],
        )
        .unwrap();
    for byte in 1..=7 {
        connection
            .execute(
                "INSERT INTO member (conversation_id, account_id, joined_seq) VALUES (?1, ?2, 0)",
                params![id(40), id(byte)],
            )
            .unwrap();
    }
    // 1 in General, 2 in the topic, 3 in the thread under 1.
    for (seq, topic_id, thread_seq) in [(1, None, None), (2, Some(topic), None), (3, None, Some(1))]
    {
        connection
            .execute(
                "INSERT INTO message (conversation_id, seq, device_id, kind, content_kind,
                 encrypted, epoch, client_sent_at, server_saved_at, signature, body, topic_id,
                 thread_seq)
                 VALUES (?1, ?2, ?3, 0, 0, 1, 1, 1, 1, x'00', x'00', ?4, ?5)",
                params![id(40), seq, id(11), topic_id, thread_seq],
            )
            .unwrap();
    }
    let received = |byte: u8, at: i64| {
        connection
            .execute(
                "INSERT INTO received (conversation_id, account_id, kind, place, up_to_seq,
                 device_id, client_received_at, server_received_at)
                 VALUES (?1, ?2, 0, x'', 3, ?3, ?4, ?4)",
                params![id(40), id(byte), id(10 + byte), at],
            )
            .unwrap();
    };
    received(2, 100);
    received(3, 200);
    received(4, 150);
    received(5, 120);
    let seen = |byte: u8, kind: i64, place: Vec<u8>, at: i64| {
        connection
            .execute(
                "INSERT INTO seen (conversation_id, account_id, kind, place, up_to_seq, device_id,
                 client_seen_at, server_seen_at)
                 VALUES (?1, ?2, ?3, ?4, 3, ?5, ?6, ?6)",
                params![id(40), id(byte), kind, place, id(10 + byte), at],
            )
            .unwrap();
    };
    seen(3, 1, topic.to_vec(), 300);
    seen(4, 1, topic.to_vec(), 250);
    // General read past the topic's message, which says nothing of it while topics are on.
    seen(2, 0, Vec::new(), 400);
    seen(7, 2, 1u64.to_be_bytes().to_vec(), 500);

    let chat = Ulid::from_bytes(id(40));
    let both = keryx::storage::TimesShown {
        received: true,
        seen: true,
    };
    let page = |seq: u64, after: Option<u8>, shown: keryx::storage::TimesShown, limit: usize| {
        let storage = &storage;
        async move {
            let (list, more) = storage
                .message_times(
                    chat,
                    seq,
                    after.map(|byte| Ulid::from_bytes(id(byte))),
                    shown,
                    limit,
                )
                .await
                .unwrap()
                .unwrap();
            let order: Vec<u8> = list.iter().map(|item| item.account.bytes()[0]).collect();
            (order, more, list)
        }
    };

    // Seen newest first, then received only newest first, then neither by account, in pages.
    let (order, more, list) = page(2, None, both, 2).await;
    assert_eq!((order, more), (vec![3, 4], true));
    assert_eq!(
        (list[0].received_at, list[0].seen_at),
        (Some(200), Some(300))
    );
    let (order, more, _) = page(2, Some(4), both, 2).await;
    assert_eq!((order, more), (vec![5, 2], true));
    let (order, more, list) = page(2, Some(2), both, 2).await;
    assert_eq!((order, more), (vec![6, 7], false));
    assert_eq!((list[0].received_at, list[0].seen_at), (None, None));
    let (order, more, _) = page(2, None, both, 50).await;
    assert_eq!((order, more), (vec![3, 4, 5, 2, 6, 7], false));

    // Seen hidden: ordered by received alone, so the order does not tell who saw it.
    let received_only = keryx::storage::TimesShown {
        received: true,
        seen: false,
    };
    let (order, _, list) = page(2, None, received_only, 50).await;
    assert_eq!(order, vec![3, 4, 5, 2, 6, 7]);
    assert!(list.iter().all(|item| item.seen_at.is_none()));
    let (order, _, _) = page(2, Some(4), received_only, 2).await;
    assert_eq!(order, vec![5, 2]);

    // A thread's message is seen in its thread only.
    let (order, _, _) = page(3, None, both, 50).await;
    assert_eq!(order, vec![7, 3, 4, 5, 2, 6]);

    // With topics off the one list counts too, so General's reading covers the topic's message.
    connection
        .execute(
            "UPDATE conversation SET topics_on = 0 WHERE id = ?1",
            params![id(40)],
        )
        .unwrap();
    let (order, _, _) = page(2, None, both, 50).await;
    assert_eq!(order, vec![2, 3, 4, 5, 6, 7]);

    // Someone who left between pages still marks where the next page starts.
    connection
        .execute(
            "DELETE FROM member WHERE conversation_id = ?1 AND account_id = ?2",
            params![id(40), id(4)],
        )
        .unwrap();
    let (order, more, _) = page(2, Some(4), both, 50).await;
    assert_eq!((order, more), (vec![5, 6, 7], false));

    // The sender is never listed, and an unknown message is none.
    let (order, _, _) = page(1, None, both, 50).await;
    assert!(!order.contains(&1));
    assert!(
        storage
            .message_times(chat, 99, None, both, 50)
            .await
            .unwrap()
            .is_none()
    );
}
