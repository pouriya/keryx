# keryx core

The Rust crate `keryx-core`, shared by every client: the CLI (inside `server/`), the
browser (WASM) and Android (FFI). Read the root [AGENTS.md](../AGENTS.md) first, above
all its rule to **ask the author before deciding anything**.

## Same rules as the server

**[server/AGENTS.md](../server/AGENTS.md) binds this crate too.** That covers no new
files, inlining, `make` rather than `cargo`, `make all` before reporting finished, the
code style, lint, logging format, dependency and vendoring sections, and the codec and
frame-parsing exception.

**Its make targets differ from the server's.** It is a library with no binary, so it has no `dev`,
`release` or `start-dev`, and no `build/` directory. It has `all`, `version`, `clippy`,
`check-style`, `fmt`, `lint`, `test`, `coverage`, `wasm` and `clean`.

**`make all` is its gate: `clippy` + `coverage` + `check-style` + `wasm`.** `make wasm` compiles this
crate for `wasm32-unknown-unknown` with its `wasm` feature on, chosen by the author, so a change that
breaks the browser build, or a type `tsify` cannot describe, fails here at once and not only in
`web/`'s build.

**The `wasm` feature turns on `tsify` and `wasm-bindgen`, chosen by the author.** The derive that
writes the TypeScript types has to sit on the type itself, so `client.rs`'s and `protocol.rs`'s types
carry `#[cfg_attr(feature = "wasm", ...)]`. It is off for native builds and the tests, so the server
and this crate's coverage see no change, and there is one list of types for Rust and TypeScript.

**Words and key material are wiped from memory when dropped**, with `zeroize`. In WASM this is a
best effort, since copies cannot be ruled out.

## Layout

```
src/lib.rs        The modules
src/protocol.rs   Wire types: what WebSocket and REST carry
src/seed.rs       Words to keys
src/mls.rs        Groups, and the per-epoch keys exported for messages, files and calls
src/wrap.rs       Wrapping epoch keys to accounts and unwrapping them with the words
src/file.rs       Files: sealing and opening chunks, a file's description in a message, BlurHash
src/graph.rs      Graph message data, CSV validation and chart rendering
src/script.rs     Client Starlark evaluation and the documented host operations
src/call.rs       Calls, with no I/O: SFrame, the media frame layout, the state track, call events
src/queue.rs      Client queue records and priority ordering, the same for every client
src/ulid.rs       Ulid, the primary key everywhere. The server uses this one too
src/client.rs     A device's whole flow, the same for every client
tests/            Integration tests. See tests/AGENTS.md
Makefile          Every build and check entry point
fonts/graph/      The graph renderer's two Noto families in regular and bold, and their license
```

## Hard constraints

- **Same words, same keys, on every platform.** A derivation that differs by one byte
  between the CLI, WASM and Android locks a person out of their own history. Any change
  to it is a break for every existing account, so ask first.
- **It must build for WASM and for Android as well as for the CLI.** A dependency or
  API that rules one out needs the author's approval first.
- **`keryx serve` uses the wire types and `verify_*` functions from this crate, and nothing else of
  its crypto.**
- **Never log, print or persist a word, a key or plaintext.** Handing key material back
  to the caller is the whole job of `seed.rs`, so it does that and nothing else with it.
- **Words are generated from the operating system's random source, never chosen by a
  person and never derived from anything a person typed.**

## Session and account failures

The author chose to distinguish the reason a client needs sign-in. Opening a
fresh client yields an initial login. A saved device with no token requires
sign-in again. A declined saved session carries a rejection reason. A
WebSocket handshake HTTP 401 is a rejection, and transport failures retain
the normal retry and offline behavior. A rejected session keeps the device,
archive and durable queue available for the next sign-in.

Failures from account forms, recovery and presence identify their operation.
A tagged request also carries its tag through the failure, including when a
login waits for the platform to open the account's saved data. The display
surface and localized wording belong to each client.

## Client Starlark

**The client runner is in `src/script.rs`, chosen by the author.** Its `script` Cargo feature
uses the agent's pinned Starlark 0.14.2. The server uses the shared wire protocol without the
interpreter. The host offers named operations, each with a required task description for the person, and
returns a `(value, error)` pair. A function's definition supplies its name, signature and plain
usage docs to the capability response. Use `print` to append lines to the result. The app
asks to share the exact text with the agent, showing the request preview as the task description.
The extended dialect allows top-level loops and conditions and disables imports. Evaluation allows
64 KiB of source, 24 KiB of printed output, 100 host actions, and ten seconds per replay, excluding
time waiting for action approval and results. The 32 MiB Starlark heap guard checks between
interpreter instructions and at the end of each replay. An overrun finishes with
`script_memory_limit` before dispatching another action. The native core gate enables the runner.

**Resume from a device-local execution log, chosen by the author.** Keep the script version,
pending action, and the arguments and outcomes of completed calls. Replay checks that each
completed call matches before using its saved outcome. The same durable outbox action id follows
a write across process restart so it can recover the existing outcome. Core saves policies and
journals in the existing protected device snapshot. The worker starts its first checkpoint after
this device wins Run and waits for the snapshot acknowledgement at each checkpoint. Android will
evaluate on an in-process worker, chosen by the author. Core and the platform handle the actual
actions and the approval UI. After the durable outbox confirms the terminal result, core removes the private
replay journal and keeps the terminal status and result sequence. Core refreshes both protected
snapshot slots to remove the journal. A write
without a durable outcome recovery path gets one before the script API exposes it, chosen by
the author.

**The first recovery checkpoint covers search, sending text, opening a chat or message, and
returning results, chosen by the author.** The full account operation surface follows that
checkpoint. A device's capability response lists operations when that device implements them. Matching operations reuse
the agent tool's names and arguments with the client's required task description. Core adds
`ai_generated: true` to an encrypted text message's body when a client script sends it. The
recipient client reads that field to render the AI badge.

For example, find a saved invoice and let the user open the matching message:

```python
hits, err = keryx.search_messages("invoice", task="Find the invoice you asked about")
if err != None:
    print("Search", err["code"])
elif hits["hit_list"]:
    hit = hits["hit_list"][0]
    _, err = keryx.ui_goto("message", [hit["chat"], hit["seq"]], task="Open the matching message")
    print("Opened the match" if err == None else err["code"])
else:
    print("No invoice found")
```

A denied call returns `(None, {"code": "denied"})`. The script can choose what to do next.
Write a short task description for each call. Capability replies
carry the device's signatures and current decisions. An `asks` operation can pause until the
person returns to the request.

Script requests are regular searchable content. Core matches the request's
title only, as chosen by the author. A platform registers its built-in
capability inventory when it creates the client so first sync can answer
discovery. The archive search built-in uses the same core matcher and page
size as user search, with a separate cursor and a structured page of
matching snippets. UI navigation uses `keryx.ui_goto` and is delegated to the
platform, as chosen by the author.

The author chose a required `task` keyword of at least three words on every host function. It describes
what the agent wants to do and is shown alongside the exact operation and
arguments. A missing, non-text or short task ends the run with `bad_script_task` before the call proposes an action. `ui_goto("chat", [chat_id], task=…)`,
`ui_goto("message", [chat_id, message_seq], task=…)` and
`ui_goto("search", [query], task=…)` share one navigation permission. The
search destination accepts an empty argument list. Navigation starts enabled,
can be disabled per agent in saved policy, and uses the normal approval rules.

## The client

**Offline-ready agent creation, chosen by the author.** Every client calls core's `CreateAgent`
command. Core makes the recovery words, account and device IDs, public account keys and device
stamp, then generates the device's MLS packages with the existing 84-day lifetime. The bootstrap
contains the exported device state encrypted under a separate key derived from the agent's words,
bound to the account and device IDs. Its initial last-resort package covers an exhausted one-use
pool until the agent enrolls. The server sees the ciphertext and public material. The platform
still displays the token and words after success.

**`src/client.rs` holds a device's whole flow, so web and Android share one implementation, chosen
by the author.** That covers logging in with the device's signed challenge, starting a chat, joining
by external commit, checking wraps, sealing and opening messages, and driving the queue. Android
reuses it unchanged, and it is audited once.

**It does no I/O.** Its functions are plain and synchronous. A command, a server frame, a REST reply
or the time goes in. Frames to send, REST requests to make, events to show and "save this snapshot"
come out. The platform does the fetching, the socket and the storage. So `core/` needs no async
runtime and no networking crate, and behaves the same on every platform.

**One door in and one out, chosen by the author.** One `Client` value with one `step(input, now)`
function. The input is one enum: a command from the person, a server frame, a REST reply or a timer.
The output is a list of frames to send, REST requests, each with an id its reply comes back with,
events to show, and "save this snapshot". So the WASM and Android glue each wrap one function, and a
test can feed it anything.

**The first step covers the whole first slice, chosen by the author:** setting the account keys,
registering a device, topping up key packages, logging in with the device's signed challenge,
starting a chat, joining by Welcome or external commit, checking wraps, send, edit and delete, `seen`
and `received`, history pages, acting on `revoked`, logout and terminate.

**Its commands and events are what the page and the web worker exchange**, chosen by the author, and
Android uses the same list. The first list, which grows as the code needs:

- Commands, from the person: sign up, log in, a new captcha, `/setup` with its token, generate words (12 or 24), set
  words, restore, the chat list, open a chat, load older, start a chat, search the directory, send
  text, edit, delete, seen, typing, the device list, terminate (with the words), log out, and "the
  network is back".
- Events, to show: the words (shown once), words needed, signed in, the chats, a message, an edit, a
  delete, pending, sent with its sequence id, marks, typing, search results, the device list, online,
  offline, what `GET /api/v1/public/features` said, a captcha image, and an error with its code and text. The features
  read goes out when the person is asked to log in, and again after a logout, and sign up is offered
  only when `registration` is set.
- The platform's own, in: a server frame, a REST reply with its id, connected, closed, the timer,
  saved, save failed, the two loaded snapshot slots, and the slots opened for a login's account. Out: a
  frame to send, a REST request with an id, connect, disconnect, save to a slot, open an account's
  slots, and wake at a time.

**How it logs in is set when the `Client` is made, chosen by the author:** cookie or token. With a
token, it keeps it in memory and puts it on its requests as `Bearer`. With a cookie, it never sees
one, so a browser can never be sent down the token route by accident. **Loading a snapshot takes
`resume`.** A reload resumes, and a cookie client connects at once. A login for one username loads
that username's snapshot with `resume` false, so the socket stays down until that login and another
account's device is not sent with the password. **Every login asks `POST /api/v1/challenge` first,
chosen by the author**, whose answer names the account. With a device loaded it signs the challenge,
as before. With none, it says `Open {account}`, and the platform answers `Opened {first, second}` with
that account's slots, or none, since a phone keeps them by account id: a username can change. A
device that does not load, or belongs to another account, is reported as an error, and the login goes
on as a new device. A username nobody has comes back from the challenge as `no_such_account`, which
core says as the login's own `bad_login`, so asking first shows the same as before.

**It keeps no timeline, chosen by the author.** It holds only what it needs to work: the chat list's
state, each chat's last sequence id, the queue and the MLS state. Each opened message, edit or delete
goes out as an event, and the platform keeps the timeline, so the text sits in memory once.

**It drives files, chosen by the author.** The platform holds the file's bytes, and core runs the
loop: it asks for chunk n as an output, the platform reads those bytes and feeds them in, core seals
them and asks for the PUT, and after a drop it resumes from the server's count. Downloads go the same
way outward, each chunk opened and handed to the platform to write. So resuming and ordering are written
once for every client. **It reports progress as events**, chunks done of the total for each upload and
download, so every client can show it.
Tagged file sends wait across chunk reads, checkpoints and retries. They report the message's
sequence after the server accepts it, or report the transfer's failure.

**The legacy retained-transfer commands use encrypted, device-bound checkpoints.** Core seals
transfer state with the account's profile key under the `keryx v1 attachment checkpoint` label,
binding the account, device, transfer direction and platform handle. Android now uses
[the durable file queues](#durable-file-queues) for its attachment jobs.

**Chunk bytes cross beside the JSON, chosen by the author.** On Android, `step` takes an optional
`byte[]` for a chunk, and an output carrying one hands its bytes back the same way, so a 1 MiB chunk is
not 3.5 MB of JSON numbers. The web needs nothing new, since a `Uint8Array` already crosses as it is.

**It asks to be woken, chosen by the author.** One of its outputs is "call me again at time T", and
the platform keeps one timer and calls `step` with a timer input when it fires. So the `ping` frame,
topping up key packages and retrying a rejected commit are timed the same way on every platform.

**A commit waits for its snapshot to be saved, chosen by the author.** `client.rs` outputs "save
this snapshot", with the bytes and the slot, and holds the commit until the platform calls `step` with
"saved" or "save failed". On failure the commit is dropped and an error event goes out, so the rule
stays inside `client.rs` for every platform.

**REST bodies are typed, chosen by the author.** Each route's body and reply get a struct in
`protocol.rs`, beside the frames, and the server reads them with the same structs, so a renamed field
breaks both sides at compile time.

**`serde_json` is a real dependency, chosen by the author**, for the plaintext and REST bodies.

**`emojis` gives every client the same emoji, chosen by the author**, so web, desktop and Android show
one set in the reaction picker, and a reaction's emoji is checked against it. `Command::Emoji` is
answered by `Event::Emoji` with `group_list: [{group, emoji_list: [{emoji, name, shortcode_list,
tone_list}]}]`, in Unicode's order, `tone_list` empty for an emoji with no skin tones. `group` is the
crate's group in snake case, `smileys_and_emotion` through `flags`, and `tone_list` leaves out the emoji
itself. **It is a command answered by an event, chosen by the author**, like everything else core does,
and a platform asks once per run. **`Command::SendReaction {chat, emoji, on}`** seals `{"emoji", "on"}`,
waiting in the queue like a reply while its target has no sequence id, and an unknown emoji is refused
with `bad_emoji` before it is queued. The emoji goes, and is shown, as the crate writes it, so `❤` typed
without its variation selector is `❤️`, and one emoji is always one chip. `Event::Pending` carries the
`emoji`, its target being `target`, and `Shown` carries `emoji` and `on`, both left out when the emoji is
unknown.

**It searches the archive's messages, chosen by the author**, so every client matches the same way.
`Command::SearchMessages {text}` starts a search, replacing any running one, and an empty or blank text
stops it; `Command::SearchOlder` goes on past the last page of hits. Core asks the platform for archive
rows with `Output::ScanRows {id, before?, limit}`, newest first by server time, chat and sequence id,
`before` being the last row it read, `{saved_at, chat, seq}`, and `limit` 200. The platform answers
`Input::RowsScanned {id, message_list, total}`, the rows as the server sent them and how many the archive
holds, and an answer to an older id is dropped. Each row's signature is checked, it is opened with the
epoch keys the snapshot holds, and its text, caption, file names, descriptions and music's title and
artist are matched; a voice note is not. A newer edit's text is matched in place of the message's, and a
deleted message is skipped. After each read, `Event::MessageHits {text, hit_list, scanned, total, done,
more}` hands over what was found, each hit `{chat, seq, account, mine, saved_at, before, matched,
after}`, the text around the match split in three, so a client can draw the ring and the hits as they
come. **It stops at 20 hits, chosen by the author**, and `more` says whether older rows are left.
**Case and Persian forms are folded, chosen by the author:** lower case, Arabic ي and ى read as Persian
ی, ك as ک, Arabic and Persian digits as ASCII ones, and ZWNJ and the short vowel marks left out, so "10"
finds "۱۰" and "علي" finds "علی".
**Activity text is searchable, chosen by the author,** so someone can return to a specific step. Each
matching activity returns a hit with its own sequence id.
**Graph titles and descriptions will be searchable, chosen by the author.** Match the decrypted
`graph.title` and the message's `text` caption with the existing archive scan and text folding.
Either field can provide the matching snippet.

**It accepts and declines suggestions, chosen by the author**, so every client does it the same way: see
Suggestions in the root [AGENTS.md](../AGENTS.md). `Command::SendSuggestion {chat, text?, suggestion}`
is for agents and `drive.rs`, refused with `bad_suggestion` unless its action is a known one that holds
together. `Command::AcceptSuggestion {chat, seq, suggestion}` takes the suggestion as shown, finds its
folder by its name folded as search folds, or asks for a new id and puts the folder last, builds the
arrangement as `Command::Folders` does and keeps the ack until the server answers that arrangement with
`done`; a refusal drops the ack with an `Event::Error`, and an arrangement replaced before it went carries
its ack to the new one. Nothing to change sends the ack at once. `Command::DeclineSuggestion {chat, seq}`
sends the ack alone. Waiting acks are memory only, like the queue. `Shown` carries `suggestion`, the
action or `Unknown` for one from a newer keryx, and `ack`, each left out when it does not hold together,
and `Event::Pending` carries a pending `ack`, so the platform shows its suggestion handled at once.
**`client::fold_name` is public, chosen by the author for Android's question before a move:** a name
trimmed and folded as accepting matches it, so a client knows which folder accepting will choose.

**A delete wipes its target in the same save, chosen by the author**, as soon as the server confirms
it, by its `sent` reply or by the delete arriving from another device, not at the next `sync`. Core adds
a wiped row for each delete's target to the page it hands the platform to save, and the platform wipes
that row's edits with it. A device that is offline wipes it once the delete reaches it.

**`serde_bytes` marks the snapshot slots as bytes, chosen by the author**, on `Loaded`, `Opened` and
`Save`, so they reach JavaScript as a `Uint8Array` rather than an array of numbers. It was already in
`Cargo.lock`, and JSON comes out the same.

**History pages are gone, chosen by the author.** `sync` reads pages of the server's
`history_page` rows, `message_range` repairs chat sequence gaps, and scrolling reads the
platform's archive. See the root AGENTS.md.

**The self chat is started like any other chat, chosen by the author:** the client claims its own
account's key packages, which uses up one of this device's, and the next connect's top-up replaces
it. No special case in the client or the server.

**The snapshot carries a shelf, so a start with no network still shows the chats, chosen by the author.**
Beside the keys, `Device` holds one opaque blob, written last so an older slot without it still loads: the
last chat list with its previews, the accounts' names and keys, this account's username and every device
whose stamp was checked. Core saves it whenever those change, and on loading emits `SignedIn`, `Account`,
the `Chats` list and its previews from it, before any connection, so the archive's messages open with no
server. The server's own list replaces it when it answers, and everything in it is checked again then.
A shelf that cannot be read is ignored. It is cached ciphertext and names, in the snapshot the platform
already keeps locked. `OpenChat` and `LoadOlder` already read the platform's archive, so they work offline.

**Key packages are topped up on each connect, chosen by the author:** an empty post learns the count,
then enough are uploaded to reach 10. No server change.

**A dead connection is retried after a growing wait, chosen by the author:** 1 s, then 2, 4 and 8, up
to 30 s, each with a little randomness so clients do not retry together. It resets once a connection
works, and the platform can say "the network is back" to retry at once. The numbers are fixed here,
so every platform behaves the same. **When the network comes back while the socket is still up, core
sends `Online` again and runs one `sync`, chosen by the author** after the phone test: a socket can
outlive the network's loss, as one through `adb reverse` does, and a platform that left its connected
title on that loss would otherwise wait for a new connection that never comes. The `sync` brings the
list that tells a platform the server answered, as after any connect, and anything the flap cost.

**It sends `received` after durable processing, chosen by the author.** The archive confirms that
it saved the raw rows before core processes them. Core keeps the contiguous processed position in
the existing snapshot shelf and sends it once the snapshot save succeeds. Rows waiting for their
device or epoch key hold this position back. A chat list's latest sequence can signal a gap.

### Durable event storage

The author chose an opt-in `Client::with_storage` constructor bound to a hostname and account id.
The platform owns one such worker at a time and sends `StartStorage` to open it. The legacy
constructor serves platforms that still use the existing callbacks.

- `Output::EventStore` carries a request id and a typed request for the worker's store. The platform
  answers with `Input::EventStoreResult` for that id. A load brings both snapshot slots, the latest
  submission order and the outstanding inbox. Reads and scans use the existing archive keys and
  page order. An unreadable account pauses before connecting or draining its queue.
- Transaction requests are serialized by core. A transaction can insert or advance inbox records,
  apply archive effects and save a snapshot slot. The platform encrypts the slot and commits all
  effects together. The platform returns a duplicate's existing sealed record without changing
  other data. Core compares the opened data because separate encryptions have different nonces.
  Temporary busy or I/O failures retry with backoff. Storage space and permission failures keep
  the transaction paused for `RetryStorage`.
- A raw message, sync or range page, archived call row or chat-history row is sealed by core under
  the account's profile key, bound to its hostname, account, device and local ULID. The store
  can index its chat, priority and submission order. Core resumes these records after a restart.
  It applies ready key-change batches, exact local-send results and other updates in that order,
  subject to the same-chat sequence checks and sync boundaries.
- When rows are processed, their archive effects, the remaining inbox rows and the snapshot with the
  contiguous receive position commit together. A partially processed batch retains only its remaining
  rows in the inbox. Core waits for that transaction before reporting the receive position or
  finishing archive sync. The restored chat list opens previews only through the durable receive
  position, so a preview beyond a gap waits for repair after restart. Writes to the old archive
  path still use `SaveRows` and `Saved`.

- **Durable server frames, chosen by the author.** Store a whole WebSocket sync page before
  applying its chat list, account updates or archive rows. After a restart or a socket change,
  finish its archived rows and get current list and settings from a new sync. The old request
  id cannot advance paging on the new socket. Welcome, profile keys, signed revocations and
  live account and chat updates also go through the inbox. Presence, typing, ping replies and
  interactive call replies retain their direct path.
- **Write results, chosen by the author.** A WebSocket write result is durable before it is
  applied to its live request. The outbox will add result correlation across process restarts
  and handle REST write results when it stores the corresponding attempts.
- **Revocations, chosen by the author.** The inbox keeps a verified statement until the ended
  device is out of every affected local MLS group. Completion is saved with that state. An
  invalid statement finishes after the account check with the signature error.
- **Offline chat state, chosen by the author.** Live draft, profile, options, discoverability,
  topic and mark updates also change an existing cached chat entry. It is shown after reopen.
  A visibility change keeps a full scoped archive refresh pending until sync completes. The
  refresh resumes after restart and the next sync refreshes chats without a saved entry.
- **Permanent unreadable results, chosen by the author.** The transaction stores a typed
  problem with the raw row at `(chat, seq)` and only then advances receipt across it. Missing
  keys and device verification that can still be recovered hold receipt. Archive reads supply
  the stored problem. Hidden and deleted replacements clear it. A later authorized sync that
  opens a previously missing-key row also clears its problem. A delete produces a local
  tombstone once core verifies it or matches its own exact attempt.

### Durable outbox

The author chose to build the signed, MLS, account and chat-management writes in one core
checkpoint. A storage worker takes a submission with a caller-generated ULID and explicit
dependencies and reports status using that id. Its transaction resolves waiting dependents when
the parent succeeds, including the server sequence that a queued message points at. Successful
actions leave a sealed local duplicate receipt. The account's outbox lists unresolved work.
If an external action's first insert fails, core reports Unsaved and awaits an explicit retry
with the same id, chosen by the author. Retrying storage resumes writes for existing jobs and
core-generated MLS plans.

Save the exact signed frame before sending. For a commit, save the pending MLS state in that
transaction. An unknown MLS outcome holds key-dependent work only in its chat. Another verified
commit for that next epoch proves it lost and lets core rebuild. A saved username intent asks for
the current password at execution without persisting it. A new folder or topic starts with a
local editor id. Ask for the server id when its job is ready and save the mapping. The creation
action reports its allocated id on success and passes it to dependent writes for that chat,
including those submitted after it completed. A new topic adds its allocated id to the current
synced topic list. Cache the default settings for a topic added live so offline reopen keeps it
visible. Prepare agent termination from the known device and token state and keep only the
signed statement and target.
For revoke or disable, the request carries the expected issue time and live device. The server
checks both in its token write transaction.

### Offline chat previews and confirmed rules saves

The author chose a batched `read_previews` event-store request and a `previews` result.
Read the archive for the saved chat list, verify and open the rows in core, and expose the
result as `chat_previews` without replaying timeline events. Include saved edits and
fall back after deletion or hiding. Follow existing preview eligibility and ordering rules
for pins, calls, thread replies and acknowledgments. Return a stored permanent failure
for the newest visible unreadable row at its original time.

The rules step of a queued group or topic profile write can mark its place as read when
the reply confirms this device's attempt or sync finds its saved signature. Matching rules
text signed by another device can still resolve the profile write under the existing
recovery rules. The read marker requires evidence of this device's attempt. Persist the
marker in the same event-store transaction as outbox completion.

### Durable file queues

The author chose to keep each upload's stable file job id, key, digests and checkpoint in its
sealed outbox action. Each download has its own sealed event-store record. Profile photos keep
their dedicated durable management path.

- Submit a chat attachment with `SendAttachments` through `Input::Submit`. Separate messages
  from the same selection can share a batch id. Every member of an album shares one send action.
  Start staging a small source once its intent is durable, even if the message depends on an
  unresolved target. Wait for the dependency before uploading. `RetryFile` retries a paused file
  job, and `DiscardUpload` drops a paused attachment send and fails dependent actions. Keep a
  sealed discard receipt so resubmitting that action's id cannot send it later.
- Record the original chunk digests of a retained large source during preparation, even when
  offline or waiting on a dependency. Send a chunk only after its digest matches the bytes being
  sealed. Query the server's count for existing uploads. Verify the source and use a fresh key
  before recreating an expired upload. An unanswered signed send holds the exact attempt and all
  file ids for sync recovery. A definitive refusal for missing or incomplete files lets core
  check them again.
- A tap or export names the original archive row and the server file id with `DownloadAttachment`.
  Core asks the event store for that row and its edits, verifies and opens the current row, and
  reuses an existing authorized job for that attachment. Repeated taps use its stable job id.
  The platform writes authenticated bytes at the requested offset before acknowledging the
  chunk. Core stores individual completed chunk numbers and publishes the cache file after
  the platform confirms finalization.
- `Output::FileStore` and `Input::FileStoreResult` correlate byte requests. Stage, write, finalize
  and remove are idempotent. A read checks the expected source size and returns exact requested
  bytes. The worker's per-account limits come from `with_storage_and_limits`; the existing
  `with_storage` applies the agreed defaults. Platform input and output use job ids for file
  progress, completion, retries and private cache lookups.
- Persist access-loss cancellations with the affected archive and snapshot state. Clear pending
  and completed private files on hidden placeholders, verified deletion, attachment removal,
  or removal from the chat. File removal is retried from a durable cleanup list. End-of-device
  clearing waits for byte operations to settle, clears private bytes and then clears the event
  store.

The file queue test checkpoint passed `make all`. Ten scripted integration tests cover staging
before dependencies, a lost chunk and final send, expired upload rekeying, the 50 MiB cutoff and
source verification, batch and album failures, the 10 MiB cutoff and download limits, restart with
out-of-order chunks, full storage and repeated finalization, access loss and cache cleanup, signed
edits and deletes, and device-end clearing. The tests use a scripted byte store. Android adapter
and phone verification follow in their own checkpoints.

### Messaging flows and failures, chosen by the author

**Missed messages and call rows are fetched by server time, chosen by the author.** On every
reconnect core sends one `sync` with `since`, the server time of the last row it saved, and the server
answers from 1 second before it, in pages. **Core hands each page to the platform to save, and asks for
the next only once the platform confirms**, and only then moves `since`, which lives in the snapshot.
No `since` syncs everything from 0. Core holds saved messages above a gap until their predecessors
are available. A live frame or the chat list can expose a gap. Core uses the chat's inclusive
`message_range` request to fill it. The next range page waits for the previous page's archive save.
Range pages leave the reconnect timestamp unchanged. The unread count is the content messages
after this member's seen position in the archive.

**Core and the archive talk through outputs, chosen by the author.** Core outputs `SaveRows {id,
message_list, call_list}` for each sync page and each live row, and the platform writes them in one
transaction, then answers `RowsSaved {id}` or `RowsSaveFailed {id}`. The archive replaces rows with
tombstones or hidden placeholders as appropriate. It can replace a hidden placeholder with an
authorized row at the same sequence. A topic's access changing triggers a full sync of that chat.
`OpenChat` and `LoadOlder` stay commands: core outputs `ReadRows {id, chat, before_seq, limit}`, the
platform answers `RowsRead {id, message_list, call_list}`, and core opens them into the same `Message`
and `PageLoaded` events, so screens do not change. **`since` moves with saved sync pages and live
rows, chosen by the author.** A live row from one chat
can arrive before an older one from another, and the 1 second step back covers that, unless the socket
also drops in that gap. **The platform counts unread, by SQL, chosen by the author:** core hands it this
account's device ids and each chat's seen position, and it counts content after that position, not
reactions and not this account's own, with a call counting only if its `end` row says missed. A reaction does not count, and neither does a message
from this account, sent from any of its devices: core marks it `mine`, chosen by the author, so every
client counts the same way. The device is still there
and the name is not, so the page hears `signed_in`
when this account's name comes back.

**Unanswered sends are matched by their exact signature** in those same pages, and resent only when
absent. The old check looked at the newest 50 by send time and kind, and could duplicate or
mismatch.

**Requests the client makes by itself retry; those the person starts do not.** On no answer
(status 0), a 5xx or a 429, background requests retry with the connection's backoff, 1, 2, 4, 8, 16,
then every 30 seconds with jitter, for as long as the device runs: account keys, the device id and
registration, key packages, account info, chat devices, group info, wraps, claims and the chat start.
Sign up, log in, setup, search, the device list, terminate and log out fail at once with an error
event, code `offline` when nothing answered, and the person retries. **The words' keys are dropped
only once every chat really restored**, so a network error cannot cost history.

**What needs the socket is held while it is down.** Seen and received keep the highest per chat, and
go again on connect until answered with `done`. Open chat and load older are remembered per chat and
run on connect. The chat list folds into the sync connect already does. Group info and wrap repairs
are kept and resent on connect. Typing while offline is dropped, since it would be stale.

**A message that cannot be shown properly still appears**, with no text and a `problem`:
`bad_signature`, `unknown_device` or `malformed`, so the timeline has no hole. An unknown device is
decided after one fresh device list, never in a loop. If the server refuses that list, what waited
for it shows as `unknown_device` rather than staying held.

**Any commit or Welcome that fails to process makes the device rejoin that chat** by external commit
from the server's group info, after dropping the chat's group but keeping every epoch key it holds, so
old messages stay readable. openmls removes the device's old leaf in the same commit. This covers a
device that fell back to the older slot.

**A commit or Welcome refused for what it brings in does not rejoin.** Those are an outsider joining,
a stamp that does not verify, a changed master key, or a credential that cannot be read. Rejoining
would take the server's group info, which already includes that commit, so the device would accept
what it just refused. It shows `bad_commit` or `bad_welcome` and stays where it is. Chosen by the
author.

**A commit that removes this device keeps what it could read and stops, chosen by the author.** keryx
only ever removes an ended device, or a whole person from a group, so a running device sees this when
its person was removed, or when a broken or hostile member removed it alone. The device drops the
group and keeps every epoch key, so a later rejoin shows what it had before, and emits `ChatLeft`. It
does not rejoin by itself. If its account is still in the chat, the next chat list joins it again, as
for any chat it holds no group for. Hiding the chat and rejoining a group are decided with groups.

**A send waits rather than fails** while its chat is being joined or rejoined, or a key change for it
is pending, including a rotation falling due while it waits. It goes under the new key, and fails
only if the join or the change finally fails. At most one rotation is planned per chat at a time.

**A start whose group info is refused fails, and starting again begins anew:** the device drops the
group it made, since none of it reached the server, so a second start does not find a group and call
the chat ready with nobody added. **A start whose first wraps are refused goes on** to add the other
devices, with an error event: that commit makes a new key and wraps it again, and nothing was sealed
under the first. Failing there would leave the server a group the other person could never join.

**The new-device notice is checked** once its device is in the self chat's device list: its signature
is the device's stamp, which must verify against this account's pinned master key. One that fails
gets `problem` `bad_signature`.

**The same message can be emitted more than once**, as a page and a live frame can overlap. Events
for one chat and sequence id replace each other, so the platform keys its timeline by sequence id.
The client keeps no timeline, so it cannot know what the platform shows.

**A failing state save is retried with the connection's backoff**, with one error event when it starts
failing and nothing more until it succeeds. Commits stay blocked meanwhile.

**Refusals that mean the session is gone are acted on:** a REST 401 asks to log in again,
`device_ended` wipes the device, `device_limit` stops it until the person terminates a device, after
which it reconnects. A `no_device` on the key-package count sent as the socket opens returns to the
login screen and is not shown: that request goes out before the server has closed a session that
has no device, and the person did not do it. Set words after a half-finished set-up skips putting the keys when the server already holds
these exact ones.

**The server's tests drive it against a real `keryx serve`,** replacing their own client code built
from `keryx-core`'s pieces, so one client is proven end to end. Every test that acts as a person uses
it, and the refusal tests keep their hand-made frames. `tests/` also feeds it hand-made
frames for the error cases, so this crate's coverage table counts it.

**A text message's plaintext is `{"text": "..."}`, and an edit carries the same object with its new
text.** Later features add optional fields, such as a reply's target, so older clients still read
newer messages. Unknown fields are ignored. This is permanent once messages exist.

## Graph messages

**Core owns graph validation and rendering, chosen by the author** so all clients interpret
and draw the same graph. It checks the CSV on send and after decryption. It requires headers,
complete rows of the declared width and finite numeric values. Pie values must be nonnegative
and at least one must be positive. The server's sealed body limit bounds the data, with no
separate row, series or slice caps. See [the graph message design](../AGENTS.md#graph-messages).
The author chose `src/graph.rs` and `csv` 1.4 to share the preview's parser across validation and
rendering. `SendGraph` takes typed chart data and the optional `text` caption. When the body opens
and its graph is invalid, core shows the caption with a `bad_graph` problem, chosen by the author.

**Render on first display, chosen by the author.** The platform passes the requested light or dark
theme to core as a rendering input. Core looks for the sealed PNG for that theme before drawing.
On a cache miss it produces a PNG in the requested theme and seals the copy for storage. The
platform owns disk I/O and persists both variants on demand, chosen by the author, so theme changes
and later app launches can reuse the requested variant. The theme is a local rendering input.
The renderer must build for WASM as well as native clients.
**Use the account's profile key for the sealed PNG cache, chosen by the author.** The platform
provides the saved bytes on later display. Core binds them to the account, chat, message sequence,
theme and renderer version, so a missing or invalid entry can be redrawn.
`Device::graph_image` gives the platform the PNG and returns replacement sealed bytes only when
it renders a new image.

**The same graph and theme render alike across platforms, chosen by the author.** Core renders
all graphs at 1440 × 960 px (3:2), giving desktop displays a 720 CSS px image at 2× pixel density.
Clients scale the cached PNG to fit the chat bubble or the viewer. The renderer version changes so
a previously sealed square pie or old X/Y image is redrawn.

**The author approved the revised gallery with type at 75% of the first draft, two-line
long labels and grouped bars.** The pie distributes the largest slices outward from the top so the small slices meet at
six o’clock. Labels are fitted by size, and their colored lines leave the upper half upward and
the lower half downward. A label counts toward the overflow if it has no slice or cannot fit.
X/Y keeps its plot and legend placement and wraps long series names. Bars share the legend and
keep their zero baseline. When requested, the optional value labels use compact suffixes or
scientific notation to save room, and drop a label when it would overlap another.

**Visual approval comes before integration, chosen by the author.** The first image creator is a
standalone Rust and `resvg` prototype in `tmp/design/graph-renderer/`. It reads the graph JSON and
the requested theme, then produces a PNG. Its drafts use a subtle X/Y grid, distinct colors and
legends below the charts. Review English and Persian samples in both themes at 25% scale and
compare native and WASM output. The author approves the images before graph work starts in the app.

**Use the approved renderer, chosen by the author.** Core lays out the SVG and renders it with
`resvg` 0.50 with text support, `unicode-segmentation` for label fitting, and the prototype's four
Noto Sans and Noto Sans Arabic fonts under `fonts/graph/`. The author approved using the already
locked `unicode-bidi` and `unicode-script` directly for paragraph direction and font selection,
so mixed Persian and English do not depend on automatic font fallback. In the standalone
comparison both builds were about 1.62 MB gzipped. The approved renderer drew the same English and Persian PNGs natively
and under Node WASM. Plotters with `resvg` shaped Persian on native but accessed the browser
document under WASM, so it could not render in Node.

## Android redesign colours

**Chosen by the author, and locked.** The home icon and the light and dark colours for the Android
redesign are recorded in [REDESIGN.md](../REDESIGN.md), and the chosen icon and screens are drawn in
[redesign.html](../redesign.html). **Do not change these colours or this icon until the Android client
has been implemented completely from that file.** Later screens use them. They are not a reason to
open the palette again.

**The home icon is a white wing on `#2A436B`.** The wing is `#FFFFFF`, the approved six-feather mark,
drawn at 58% of the tile, the padding the adaptive icon already uses, so a circular mask keeps the
whole mark. The phone supplies the circle or the rounded square. Every committed logo file is this
same tile, and it is not recoloured per theme.

**The theme is Clear.** One accent, `#4576C4`, for the send button, the badges, the day checks and the
compose button, with `#FFFFFF` on it. The night page is blue-charcoal. Your bubble is a pale tint by
day and the icon's own tile by night. Checks, online and an unread time at night use `#C5D4E8`.

| Role | Light | Dark |
|------|-------|------|
| Page | `#FFFFFF` | `#141B24` |
| Text | `#121212` | `#F4F6F8` |
| Muted | `#5E6A78` | `#93A0B0` |
| Accent | `#4576C4` | `#4576C4` |
| Accent text | `#4576C4` | `#C5D4E8` |
| Line | `#E4E8F0` | `#243041` |
| Incoming bubble | `#FFFFFF` | `#1E2833` |
| Outgoing bubble | `#D6E2F4` | `#2A436B` |
| Canvas | `#EEEFF2` | `#10161D` |
| Composer field | `#FFFFFF` | `#1E2833` |
| On accent | `#FFFFFF` | `#FFFFFF` |

## Testing

**No unit tests. Integration tests only, in `tests/`.** See
[tests/AGENTS.md](tests/AGENTS.md), including its rule about the coverage table.


## Group and channel ownership offers

Core sends ownership offers through the durable signed-message queue. Kind 20
holds the exact chat IDs, types, usernames and sealed invitations. The server
keeps the existing signed invitation format for the chats a successor joins.
An accepted invitation arrives live or in sync. Core opens it with the account
invitation key, installs the chat profile key, and joins MLS using the same
invitation commit as usual. The original card receives WebSocket status events.
Core retries the confirmed exact-pair removal through the management outbox
and treats a synchronized absence of all reviewed chats as complete.
