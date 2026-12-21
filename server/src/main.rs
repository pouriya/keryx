//! The `keryx` binary. `keryx serve` is the server, and every other subcommand is a client of it: it
//! tells the server what to do and shows the reply, and never opens the database.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context;
use clap::{CommandFactory, Parser, Subcommand};
use keryx::api::{self, Settings};
use keryx_core::protocol::{CreateAccountBody, NamesBody};
use serde_json::{Value, json};
use tanzim::validator::{ByteSize, Duration as DurationValue, StaticMap};
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::fmt::{self, format::FmtSpan};

/// A self-hosted messenger: chat, calls, MCP and end-to-end encryption.
///
/// `keryx serve` runs the server. Every other command tells a running server what to do and shows its
/// reply. Every command needs --config.
#[derive(Parser)]
#[command(name = "keryx", version)]
struct CommandLine {
    /// The configuration file. Required on every command, with no default.
    #[arg(long, global = true, value_name = "PATH")]
    config: Option<PathBuf>,
    /// Log nothing.
    #[arg(long, global = true)]
    quiet: bool,
    /// Log at INFO.
    #[arg(long, global = true)]
    info: bool,
    /// Log at DEBUG, with each line's target.
    #[arg(long, global = true)]
    debug: bool,
    /// Log at TRACE, with each line's target, file and line.
    #[arg(long, global = true)]
    trace: bool,
    /// Do not check the server's certificate. Every command accepts this, before or after its name,
    /// and it changes nothing where no certificate would be checked.
    #[arg(long, global = true)]
    insecure: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the server, until SIGINT or SIGTERM. Creates the database the first time.
    Serve,
    /// Manage accounts, on a running server.
    User {
        /// The server, as HOST, HOST:PORT or https://HOST. The default is 127.0.0.1, with the port
        /// from `listen` in the configuration.
        #[arg(long, global = true, value_name = "HOST")]
        remote: Option<String>,
        /// Print the server's whole reply as JSON.
        #[arg(long, global = true)]
        json: bool,
        #[command(subcommand)]
        command: Option<UserCommand>,
    },
    /// Manage the server's sticker packs and stickers, on a running server.
    Sticker {
        /// The server, as HOST, HOST:PORT or https://HOST. The default is 127.0.0.1, with the port
        /// from `listen` in the configuration.
        #[arg(long, global = true, value_name = "HOST")]
        remote: Option<String>,
        /// Print the server's whole reply as JSON.
        #[arg(long, global = true)]
        json: bool,
        #[command(subcommand)]
        command: Option<StickerCommand>,
    },
}

#[derive(Subcommand)]
enum StickerCommand {
    /// Print every pack's id and name, with its stickers' ids and emoji.
    List,
    /// Add or remove a pack.
    Pack {
        #[command(subcommand)]
        command: PackCommand,
    },
    /// Add a WebP of at most 512x512 to a pack, and print the sticker's id.
    Add {
        /// The pack's id, from `pack add` or `list`.
        pack: String,
        /// A static or animated WebP.
        file: PathBuf,
        /// One emoji, for search later.
        #[arg(long)]
        emoji: Option<String>,
    },
    /// Remove a sticker. Messages that sent it show it as unavailable.
    Remove {
        /// The sticker's id, from `add` or `list`.
        sticker: String,
    },
}

#[derive(Subcommand)]
enum PackCommand {
    /// Add a pack, and print its id. Its name is unique, 1 to 64 characters.
    Add { name: String },
    /// Remove a pack and every sticker in it.
    Remove {
        /// The pack's id, from `add` or `list`.
        pack: String,
    },
}

/// What a request to the server carries.
enum Payload {
    None,
    Json(Value),
    Bytes(Vec<u8>),
}

#[derive(Subcommand)]
enum UserCommand {
    /// Create an account, and print the one-time link where its person sets their password.
    Add {
        /// Lowercase a-z, 0-9 and _, not starting with a digit.
        username: String,
        /// Give the account the admin role.
        #[arg(long)]
        admin: bool,
        /// Any language. Shown to others and searched in the directory.
        #[arg(long, value_name = "NAME")]
        display_name: Option<String>,
    },
    /// Change an account's username or display name, such as an offensive or fake one.
    Rename {
        /// The account's username now.
        username: String,
        /// The new username. Lowercase a-z, 0-9 and _, not starting with a digit.
        #[arg(long = "username", value_name = "NEW")]
        new_username: Option<String>,
        /// The new display name, 1 to 64 characters.
        #[arg(long, value_name = "NAME")]
        display_name: Option<String>,
    },
    /// An account's profile photo.
    Photo {
        #[command(subcommand)]
        command: PhotoCommand,
    },
}

#[derive(Subcommand)]
enum PhotoCommand {
    /// Remove an account's photo. Its bio and links stay, and nobody can see them here.
    Remove {
        /// The account's username.
        username: String,
    },
}

/// Reads `server.toml`. Flattening tanzim's error with `{:#}` is the point: that form carries the
/// source, line, column and caret, and wrapping it as a source throws them away.
fn read_configuration(path: &Path) -> anyhow::Result<Settings> {
    let body = StaticMap::new()
        .optional("text", ByteSize::new())
        .optional("reaction", ByteSize::new())
        .optional("voice", ByteSize::new())
        .optional("image", ByteSize::new())
        .optional("music", ByteSize::new())
        .optional("video", ByteSize::new())
        .optional("doc", ByteSize::new())
        .optional("file", ByteSize::new())
        .optional("call", ByteSize::new())
        .optional("media_bundle", ByteSize::new())
        .optional("question", ByteSize::new())
        .optional("answer", ByteSize::new())
        .optional("sticker", ByteSize::new())
        .optional("suggestion", ByteSize::new())
        .optional("ack", ByteSize::new())
        .optional("activity", ByteSize::new())
        .optional("graph", ByteSize::new())
        .optional("script_request", ByteSize::new())
        .optional("script_result", ByteSize::new())
        .optional("script_capability", ByteSize::new())
        .optional("ownership_offer", ByteSize::new())
        .optional("draft", ByteSize::new())
        .optional("folder_name", ByteSize::new())
        .optional("kv_value", ByteSize::new());
    let upload = StaticMap::new()
        .optional("voice", ByteSize::new())
        .optional("image", ByteSize::new())
        .optional("music", ByteSize::new())
        .optional("video", ByteSize::new())
        .optional("doc", ByteSize::new())
        .optional("file", ByteSize::new())
        .optional("sticker", ByteSize::new())
        .optional("photo", ByteSize::new());
    let schema = StaticMap::new()
        .required_any("listen")
        .required_any("public_url")
        .optional_any("name")
        .optional_any("max_devices")
        .required(
            "database",
            StaticMap::new().required_any("type").required_any("path"),
        )
        .optional("operator", StaticMap::new().required_any("token"))
        .optional("agents", StaticMap::new().required_any("secret"))
        .optional(
            "registration",
            StaticMap::new()
                .optional_any("allow")
                .optional_any("password_min_length")
                .optional_any("username_min_length"),
        )
        .optional(
            "session",
            StaticMap::new().optional("lifetime", DurationValue::new().to_int()),
        )
        .optional(
            "chat",
            StaticMap::new()
                .optional("idle_after", DurationValue::new().to_int())
                .optional_any("topics"),
        )
        .optional(
            "calls",
            StaticMap::new()
                .optional("test_ring", DurationValue::new().to_int())
                .optional("test_grace", DurationValue::new().to_int()),
        )
        .required("www", StaticMap::new().required_any("directory"))
        .required("files", StaticMap::new().required_any("directory"))
        .optional(
            "limits",
            StaticMap::new()
                .optional("websocket_frame", ByteSize::new())
                .optional("rest_body", ByteSize::new())
                .optional_any("history_page")
                .optional_any("outgoing_frames")
                .optional("ping_after", DurationValue::new().to_int())
                .optional("ping_every", DurationValue::new().to_int())
                .optional("ping_timeout", DurationValue::new().to_int())
                .optional_any("key_packages")
                .optional("call_frame", ByteSize::new())
                .optional("call_cache", ByteSize::new())
                .optional("call_recording", ByteSize::new())
                .optional_any("folders")
                .optional_any("kv_keys")
                .optional_any("group_members")
                .optional_any("channel_members")
                .optional_any("topics")
                .optional("invitation_lifetime", DurationValue::new().to_int())
                .optional_any("agents")
                .optional("body", body)
                .optional("upload", upload),
        )
        .optional(
            "tcp",
            StaticMap::new()
                .optional("send_timeout", DurationValue::new().to_int())
                .optional("user_timeout", DurationValue::new().to_int())
                .optional_any("nodelay")
                .optional("keepalive_idle", DurationValue::new().to_int())
                .optional("keepalive_interval", DurationValue::new().to_int())
                .optional_any("keepalive_retries")
                .optional("send_buffer", ByteSize::new())
                .optional("receive_buffer", ByteSize::new())
                .optional_any("backlog"),
        )
        .optional(
            "tls",
            StaticMap::new()
                .required_any("certificate")
                .required_any("key"),
        )
        .optional(
            "captcha",
            StaticMap::new()
                .optional_any("length")
                .optional_any("alphabet")
                .optional("ttl", DurationValue::new().to_int())
                .optional_any("difficulty")
                .optional_any("style")
                .optional_any("case_sensitive")
                .optional("sweep_every", DurationValue::new().to_int())
                .optional("keep_for", DurationValue::new().to_int())
                .optional_any("test_answer")
                .optional_any("pass_code"),
        )
        .optional("stickers", StaticMap::new().optional_any("default_pack"));
    let settings: Settings = match tanzim::Config::default()
        .with_source(tanzim::source::file(path.to_string_lossy()))
        .with_schema(schema)
        .try_deserialize()
    {
        Ok(settings) => settings,
        Err(error) => anyhow::bail!("Could not read the configuration: {error:#}"),
    };
    if settings.database.kind != "sqlite" {
        anyhow::bail!(
            "database.type is {:?}, and this build only has \"sqlite\"",
            settings.database.kind
        );
    }
    if !settings.public_url.starts_with("http://") && !settings.public_url.starts_with("https://") {
        anyhow::bail!("public_url must start with http:// or https://");
    }
    if let Some(agents) = &settings.agents
        && agents.secret.chars().count() < 32
    {
        anyhow::bail!("agents.secret must be at least 32 characters");
    }
    let time_list = [
        ("limits.ping_after", Some(settings.limits.ping_after)),
        ("limits.ping_every", Some(settings.limits.ping_every)),
        ("limits.ping_timeout", Some(settings.limits.ping_timeout)),
        (
            "limits.invitation_lifetime",
            Some(settings.limits.invitation_lifetime),
        ),
        ("tcp.send_timeout", Some(settings.tcp.send_timeout)),
        ("tcp.user_timeout", settings.tcp.user_timeout),
        ("tcp.keepalive_idle", settings.tcp.keepalive_idle),
        ("tcp.keepalive_interval", settings.tcp.keepalive_interval),
        ("calls.test_ring", settings.calls.test_ring),
        ("calls.test_grace", settings.calls.test_grace),
    ];
    for (key, value) in time_list {
        if value == Some(0) {
            anyhow::bail!("{key} must be above zero");
        }
    }
    let mut path_list = vec![
        ("database.path", &settings.database.path),
        ("www.directory", &settings.www.directory),
        ("files.directory", &settings.files.directory),
    ];
    if let Some(tls) = &settings.tls {
        path_list.push(("tls.certificate", &tls.certificate));
        path_list.push(("tls.key", &tls.key));
    }
    for (key, value) in path_list {
        if !value.is_absolute() {
            anyhow::bail!("{key} must be an absolute path, and is {value:?}");
        }
    }
    Ok(settings)
}

/// Where a subcommand connects: its origin, and whether to check the certificate. On the default
/// 127.0.0.1 it does not, since the traffic never leaves the machine and a certificate is issued for
/// a name. With --remote it always does, unless --insecure.
fn server_origin(settings: &Settings, remote: Option<String>, insecure: bool) -> (String, bool) {
    let port = settings.listen.port();
    let mut scheme = if settings.tls.is_some() {
        "https"
    } else {
        "http"
    };
    let Some(remote) = remote else {
        return (format!("{scheme}://127.0.0.1:{port}"), false);
    };
    let mut host = remote.as_str();
    if let Some(rest) = host.strip_prefix("https://") {
        scheme = "https";
        host = rest;
    } else if let Some(rest) = host.strip_prefix("http://") {
        scheme = "http";
        host = rest;
    }
    let host = host.trim_end_matches('/');
    let after_address = match host.rfind(']') {
        Some(at) => &host[at..],
        None => host,
    };
    let origin = if after_address.contains(':') {
        format!("{scheme}://{host}")
    } else {
        format!("{scheme}://{host}:{port}")
    };
    (origin, !insecure)
}

/// One request to the server, with the operator's token. A 4xx here is an answer and not a failure:
/// its body carries the code and message, and `--json` prints it whole.
fn request_server(
    settings: &Settings,
    remote: Option<String>,
    insecure: bool,
    method: &str,
    route: &str,
    payload: Payload,
) -> anyhow::Result<Value> {
    let Some(operator) = &settings.operator else {
        anyhow::bail!("The configuration has no [operator] token");
    };
    let (origin, verify) = server_origin(settings, remote, insecure);
    let mut tls = ureq::tls::TlsConfig::builder();
    if !verify {
        tls = tls.disable_verification(true);
    }
    let agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(120)))
        .tls_config(tls.build())
        .build()
        .new_agent();
    let url = format!("{origin}{route}");
    let span = tracing::info_span!("Client", op = "client");
    let _entered = span.enter();
    let started = std::time::Instant::now();
    let bearer = format!("Bearer {}", operator.token);
    let sent = match (method, payload) {
        ("GET", _) => agent.get(&url).header("Authorization", &bearer).call(),
        ("DELETE", _) => agent.delete(&url).header("Authorization", &bearer).call(),
        ("PUT", Payload::Json(body)) => agent
            .put(&url)
            .header("Authorization", &bearer)
            .send_json(&body),
        (_, Payload::Json(body)) => agent
            .post(&url)
            .header("Authorization", &bearer)
            .send_json(&body),
        (_, Payload::Bytes(bytes)) => agent
            .post(&url)
            .header("Authorization", &bearer)
            .header("Content-Type", "image/webp")
            .send(&bytes[..]),
        (_, Payload::None) => agent
            .post(&url)
            .header("Authorization", &bearer)
            .send_empty(),
    };
    let mut response = sent.with_context(|| format!("Could not reach {origin}"))?;
    let status = response.status().as_u16();
    let trace = match response.headers().get("x-trace-id") {
        Some(value) => match value.to_str() {
            Ok(text) => text.to_string(),
            Err(_) => String::new(),
        },
        None => String::new(),
    };
    tracing::info!(
        msg = "HTTP client request",
        http_method = method,
        http_path = route,
        http_status = status,
        total_ms = started.elapsed().as_millis() as u64,
        trace = %trace
    );
    response
        .body_mut()
        .read_json()
        .with_context(|| format!("{origin} did not answer as a keryx server"))
}

fn run_user_add(
    settings: &Settings,
    remote: Option<String>,
    insecure: bool,
    json_output: bool,
    username: String,
    admin: bool,
    display_name: Option<String>,
) -> anyhow::Result<()> {
    let reply = request_server(
        settings,
        remote,
        insecure,
        "POST",
        "/api/v1/accounts",
        Payload::Json(serde_json::to_value(CreateAccountBody {
            username,
            admin,
            display_name,
        })?),
    )?;
    if json_output {
        println!("{}", serde_json::to_string_pretty(&reply)?);
    }
    if reply["ok"] != json!(true) {
        anyhow::bail!(
            "The server refused: {}",
            reply["message"].as_str().unwrap_or("no reason given")
        );
    }
    if !json_output {
        let Some(link) = reply["data"]["link"].as_str() else {
            anyhow::bail!("The server's reply has no link");
        };
        eprintln!("One-time link, for 7 days:");
        println!("{link}");
    }
    Ok(())
}

/// The id of the account with exactly this username, from the directory.
fn account_id(
    settings: &Settings,
    remote: Option<String>,
    insecure: bool,
    username: &str,
) -> anyhow::Result<String> {
    let reply = request_server(
        settings,
        remote,
        insecure,
        "GET",
        &format!("/api/v1/accounts?search={username}"),
        Payload::None,
    )?;
    answered(&reply, false)?;
    if let Some(account_list) = reply["data"]["account_list"].as_array() {
        for account in account_list {
            if account["username"].as_str() == Some(username)
                && let Some(id) = account["id"].as_str()
            {
                return Ok(id.to_string());
            }
        }
    }
    anyhow::bail!("No account has that username")
}

fn run_user_rename(
    settings: &Settings,
    remote: Option<String>,
    insecure: bool,
    json_output: bool,
    username: String,
    new_username: Option<String>,
    display_name: Option<String>,
) -> anyhow::Result<()> {
    if new_username.is_none() && display_name.is_none() {
        anyhow::bail!("Give --username, --display-name, or both");
    }
    let id = account_id(settings, remote.clone(), insecure, &username)?;
    let reply = request_server(
        settings,
        remote,
        insecure,
        "PUT",
        &format!("/api/v1/accounts/{id}/names"),
        Payload::Json(serde_json::to_value(NamesBody {
            display_name,
            username: new_username,
            password: None,
        })?),
    )?;
    answered(&reply, json_output)
}

fn run_photo_remove(
    settings: &Settings,
    remote: Option<String>,
    insecure: bool,
    json_output: bool,
    username: String,
) -> anyhow::Result<()> {
    let id = account_id(settings, remote.clone(), insecure, &username)?;
    let reply = request_server(
        settings,
        remote,
        insecure,
        "DELETE",
        &format!("/api/v1/accounts/{id}/photo"),
        Payload::None,
    )?;
    answered(&reply, json_output)
}

/// Prints the reply whole with `--json`, and stops with the server's reason when it refused.
fn answered(reply: &Value, json_output: bool) -> anyhow::Result<()> {
    if json_output {
        println!("{}", serde_json::to_string_pretty(reply)?);
    }
    if reply["ok"] != json!(true) {
        anyhow::bail!(
            "The server refused: {}",
            reply["message"].as_str().unwrap_or("no reason given")
        );
    }
    Ok(())
}

fn run_sticker(
    settings: &Settings,
    remote: Option<String>,
    insecure: bool,
    json_output: bool,
    command: StickerCommand,
) -> anyhow::Result<()> {
    match command {
        StickerCommand::List => {
            let reply = request_server(
                settings,
                remote,
                insecure,
                "GET",
                "/api/v1/stickers",
                Payload::None,
            )?;
            answered(&reply, json_output)?;
            if json_output {
                return Ok(());
            }
            let Some(pack_list) = reply["data"]["pack_list"].as_array() else {
                anyhow::bail!("The server's reply has no packs");
            };
            for pack in pack_list {
                let id = pack["id"].as_str().unwrap_or("");
                let built_in = if id == keryx::file::DEFAULT_PACK {
                    "  (built in)"
                } else {
                    ""
                };
                println!("{}  {}{built_in}", id, pack["name"].as_str().unwrap_or(""));
                if let Some(sticker_list) = pack["sticker_list"].as_array() {
                    for sticker in sticker_list {
                        println!(
                            "  {}  {}x{}  {}",
                            sticker["id"].as_str().unwrap_or(""),
                            sticker["width"],
                            sticker["height"],
                            sticker["emoji"].as_str().unwrap_or("")
                        );
                    }
                }
            }
            Ok(())
        }
        StickerCommand::Pack {
            command: PackCommand::Add { name },
        } => {
            let reply = request_server(
                settings,
                remote,
                insecure,
                "POST",
                "/api/v1/sticker_packs",
                Payload::Json(json!({ "name": name })),
            )?;
            answered(&reply, json_output)?;
            if !json_output {
                println!("{}", reply["data"]["pack"].as_str().unwrap_or(""));
            }
            Ok(())
        }
        StickerCommand::Pack {
            command: PackCommand::Remove { pack },
        } => {
            let reply = request_server(
                settings,
                remote,
                insecure,
                "DELETE",
                &format!("/api/v1/sticker_packs/{pack}"),
                Payload::None,
            )?;
            answered(&reply, json_output)
        }
        StickerCommand::Add { pack, file, emoji } => {
            let bytes = std::fs::read(&file)
                .with_context(|| format!("Could not read {}", file.display()))?;
            let mut route = format!("/api/v1/sticker_packs/{pack}/stickers");
            if let Some(emoji) = emoji {
                // An emoji is not a secret, so it may go in the query.
                route.push_str("?emoji=");
                for byte in emoji.bytes() {
                    if byte.is_ascii_alphanumeric() {
                        route.push(byte as char);
                    } else {
                        route.push_str(&format!("%{byte:02X}"));
                    }
                }
            }
            let reply = request_server(
                settings,
                remote,
                insecure,
                "POST",
                &route,
                Payload::Bytes(bytes),
            )?;
            answered(&reply, json_output)?;
            if !json_output {
                println!("{}", reply["data"]["sticker"]["id"].as_str().unwrap_or(""));
            }
            Ok(())
        }
        StickerCommand::Remove { sticker } => {
            let reply = request_server(
                settings,
                remote,
                insecure,
                "DELETE",
                &format!("/api/v1/stickers/{sticker}"),
                Payload::None,
            )?;
            answered(&reply, json_output)
        }
    }
}

fn main() -> anyhow::Result<()> {
    let settings = CommandLine::parse();
    let Some(command) = settings.command else {
        CommandLine::command().print_long_help()?;
        return Ok(());
    };
    let bare = match &command {
        Command::User { command: None, .. } => Some("user"),
        Command::Sticker { command: None, .. } => Some("sticker"),
        _ => None,
    };
    if let Some(name) = bare {
        let mut root = CommandLine::command();
        root.build();
        match root.find_subcommand_mut(name) {
            Some(subcommand) => subcommand.print_long_help()?,
            None => root.print_long_help()?,
        }
        return Ok(());
    }

    let level = if settings.quiet {
        LevelFilter::OFF
    } else if settings.trace {
        LevelFilter::TRACE
    } else if settings.debug {
        LevelFilter::DEBUG
    } else if settings.info || matches!(command, Command::Serve) {
        LevelFilter::INFO
    } else {
        LevelFilter::WARN
    };
    fmt::Subscriber::builder()
        .with_max_level(level)
        .json()
        .flatten_event(true)
        .with_span_events(FmtSpan::NEW | FmtSpan::CLOSE)
        .with_target(matches!(level, LevelFilter::DEBUG | LevelFilter::TRACE))
        .with_file(level == LevelFilter::TRACE)
        .with_line_number(level == LevelFilter::TRACE)
        .with_writer(std::io::stderr)
        .init();

    let Some(path) = settings.config else {
        anyhow::bail!("--config is required");
    };
    let configuration = read_configuration(&path)?;
    match command {
        Command::Serve => {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .context("Could not start the runtime")?;
            runtime
                .block_on(api::serve(configuration))
                .context("The server stopped")?;
            Ok(())
        }
        Command::User {
            remote,
            json,
            command,
        } => match command {
            Some(UserCommand::Add {
                username,
                admin,
                display_name,
            }) => run_user_add(
                &configuration,
                remote,
                settings.insecure,
                json,
                username,
                admin,
                display_name,
            ),
            Some(UserCommand::Rename {
                username,
                new_username,
                display_name,
            }) => run_user_rename(
                &configuration,
                remote,
                settings.insecure,
                json,
                username,
                new_username,
                display_name,
            ),
            Some(UserCommand::Photo {
                command: PhotoCommand::Remove { username },
            }) => run_photo_remove(&configuration, remote, settings.insecure, json, username),
            None => Ok(()),
        },
        Command::Sticker {
            remote,
            json,
            command,
        } => match command {
            Some(command) => run_sticker(&configuration, remote, settings.insecure, json, command),
            None => Ok(()),
        },
    }
}
