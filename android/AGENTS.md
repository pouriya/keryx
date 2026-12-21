# android

The Android client. The root [AGENTS.md](../AGENTS.md) binds here too, including its loud rule:
**ask the author before deciding anything.** This file holds what the author has decided for the
Android client, and what is still open.

**It follows the web client's design decisions, chosen by the author.** What a screen shows and how
it behaves is decided once, in [web/AGENTS.md](../web/AGENTS.md), and both clients build it. Only
what is Android's own is decided here.

**It is loose for now, like the web client, by the author's choice.** Kotlin in one package, one file
per screen, settled after the first slice works. ktlint, Android lint and clippy are the only fixed
rules. **A call's code is one file, `Call.kt`, chosen by the author:** the call screen and
everything it drives, capture, codecs, playback and their threads, as `Engine.kt` holds the engine,
since a call's media lives and dies with its screen. **Groups and channels share one file, `Groups.kt`, chosen by the author:** the create sheet, the group's or channel's page with its members or subscribers, Requests, History and the member sheet, while the chat itself stays in `ChatScreen.kt` and the list's changes in `Chats.kt`. **`ffi/` is not loose:** it follows core's strict Rust rules in [core/AGENTS.md](../core/AGENTS.md).

**Nothing moves in from `/p/test/android`, chosen by the author.** It starts clean here. Its MoQ call
code is looked at again when calls are built.

## ⚠️ ANDROID QA

**Follow [QA.md](QA.md) for all Android QA, including screenshot handling.**

## Atomic topic creation

The author chose a single Create submission with the topic name, bio, rules,
links, visibility and options. Add a photo in Edit topic after creation.
The Topics sheet saves against the order it opened with and prompts for a
fresh review if another device changes the list before saving.

## Group and channel ownership offers

The author chose the existing People search for selecting a successor, with agents
excluded. Confirming lists the exact `@usernames` affected. When the encrypted offer
sends, Android opens the direct chat. The recipient sees the pair on the original
message with equal-width Accept and Decline buttons. The card updates to the server's
answer and asks for fresh status when it opens or reconnects. Remove and leave shows
the exact handles being removed. An out-of-date confirmation is refused with a
request to review the current chats.

## Android redesign review

The author chose to review the Android redesign one screen at a time, starting
with every path from Welcome to the signed-in chat list. Save the phone
references, corresponding source and progress in the repository. Reproduce
each current screen in HTML and CSS first, then make the author's changes in
HTML. Apply them to Android after the author confirms the HTML, and compare
the result on the phone in English and Persian in both light and dark.
Persian uses bundled Vazir in the HTML and in the approved Android screens.
The [redesign progress log](redesign/PROGRESS.md) links to the current review.

For the [Chat window HTML review](redesign/chat/index.html), the author chose
outgoing messages on the right and incoming messages on the left in both
languages, so changing the interface language leaves the conversation in place.
The author chose a dedicated footer for time and delivery marks in every
bubble so the metadata stays in the same corner. They chose compact rounded
bubbles with a tighter corner on the sender's side for the first draft.
The author approved the draft for Android on 2026-12-20. Each paragraph
keeps its own reading direction, with Vazir for Persian and isolated runs
for URLs and numeric expressions. Time stays at the physical lower right.
The author chose brighter blue (`#1261C5`) for seen checks in light mode,
with both delivered and seen checks keeping the same shape and spacing.
The author asked to restore the previous chat text sizes. Editing follows
each paragraph's content direction in the composer and in name fields.
Names beside avatars stay on the avatar's side of the row in chats and
Conversations, in either interface language. The name's own text controls
its reading order. Keep the entered name and message intact when saving.

The author approved the [compact voice-note layout](redesign/chat/voice.html)
on 2026-12-20. To remove the gap below the waveform, the duration and message
time share one line, with delivery marks at the physical right. Keep the
44 dp circular control and the waveform in the same positions across both
languages. For the [reaction redesign](redesign/chat/reactions.html), the
author chose up to five distinct reactions in a single row, starting at
the physical left, with 60% of each chip inside the bubble and 40% outside
to reduce the gap between messages. The author chose plain emoji and a
count from 2 through +99 tucked just below and to the right of each emoji,
with no count for a single reaction. Your reactions have no dot under the
emoji.
They chose a 4 dp gap from the reaction area to the next
message. The timestamp and checks sit in the
physical bottom-right corner. The reaction row ends before that corner.
The bubble, timestamp, and gap stay fixed as reactions come and go. The
Android message layout uses the same fixed reaction area as the HTML.

When a chat opens or a user seeks an older message, a completed archive
page can advance the cursor without producing a visible bubble. Keep
paging from that cursor when the current view needs more rows, including
when only reactions, deletes, or other message actions were loaded.

The author chose 20% larger inline reaction emoji at 15.6 sp. Time and
delivery marks share the final line of message text, a caption, or a
voice-note duration when they fit at the physical right. A full line
gets a compact footer. Photos without captions and stickers keep their
corner layout.

For the [Log in and Sign up review](redesign/login/index.html), the author
chose to remove the logo, align the title to the left in English and the
right in Persian, and start with a blank server address. The author limited
this review to those two states of the same screen, including CAPTCHA and
closed registration. The preview uses the existing Android layout for the
challenge and shows the current registration message above Log in after
tapping Sign up. The author approved applying the design to Android with
the bundled Vazir font for Persian, and asked to hide “I have a setup
link” on this screen while retaining the separate setup-link form.
The author chose placeholders inside the fields and a blue outline for
the secondary Sign up action, with the same size and rounded corners as
Log in. They chose “Server link” and «لینک سرور» for the server field and
approved applying this design to Android. The author chose
«ثبت نام در این سرور مجاز نیست» for the Persian registration-closed message.

For Conversations, the author chose the server name and Search at the top,
with the folder tabs immediately below. The server header scrolls out of
view while the folder tabs stay visible. The bottom destinations are Chats,
People, Calls, Profile and Settings. The bar uses icons without visible labels,
and Profile shows the account photo at the far right in English and Persian.
The plus beside Search
opens New group and New channel in a centered dialog about 80% of the screen width. Profile
shows identity. Settings contains
preferences, devices, accounts, agents and Log out. All keeps Saved messages
on a fresh account, and empty folders show the empty state. Channels use a
rounded loudspeaker. Agents have a chip icon beside the conversation name,
in the same position as the group and channel icons. A group or
channel without a photo uses initials from its name. Use a fresh
isolated QA server for the empty and populated accounts and keep the earlier
setup QA server available.

For the HTML review, the author asked for a floating bottom bar and for the
bottom bar and folder strip to be rounded at both ends. Center the empty
message between the folder strip and bottom bar.
Each folder shows the number of unread chats, with an `@` in the same badge
when an unread chat has a mention. Keep the blue hint on the side where an
unread folder has scrolled out of view, and keep All fixed at the start.
Give the blue hint its own space. Show an unread badge only when the whole
badge fits in the scroll area, and scroll a selected folder fully into view.

The author approved implementing the Conversations HTML on 2026-12-19 and
asked to check English, Persian, light and dark on the attached Galaxy A54.
[Chats.kt](app/src/main/kotlin/io/github/pouriya/keryx/Chats.kt) implements
the approved layout. The dock uses the approved preview's order, with
Profile at the physical right in both languages and the other items
mirrored in Persian. The settings controls formerly under Profile now
live under Settings. Existing chat and pin ordering carries over.

After a 25% reduction from 39.5 dp, the author raised the folder strip
and dock by 20% to 35.55 dp. The author then raised the dock, its icons
and its profile photo by another 20%. The dock is 42.66 dp tall and spans
60% of the screen width. It is centered horizontally and centered in the
ninth of ten equal screen bands, at 85% of the full screen height. The
centered plus dialog has the two creation actions, and a tap elsewhere
dismisses it.

The author chose to keep the dock visible at the same position while
switching among all five primary destinations. The current destination
is highlighted, and its content scrolls above and behind the dock.

The author chose the rounded address-book icon for the People tab so it
is distinct from the group glyph. People opens the existing search layout
with the Accounts filter selected. With an empty query, it shows a
scrollable list of direct-chat partners by latest message, newest first.
Typing searches accounts on the server, and clearing the field restores
the recent list. Keryx uses the existing chat list and account directory
for this view, with no separate contacts store.

For Welcome, the author wants the full existing message and its controls.
The redesign is about how that content is presented. Research mobile
onboarding and visual hierarchy before proposing the next draft.
Give security and easy-to-use, built-in AI integration the most prominence.
The author identified those as Keryx's main strengths.
The author chose a swipeable introduction, reviewed one page at a time.
The author chose Telegram Android's artwork-led opening as a visual
reference. Use Keryx's own wing and the chosen line “Secure messaging
with AI integration”. In Persian, the author chose “کِریکس” and
“پیام‌رسانیِ امن با یکپارچگیِ هوش‌مصنوعی”. Keep the sentence on one line.
The author approved the opening HTML and asked to move on to encryption.
Follow it with encryption and security, an AI chat, calls, and finally
channels and groups. The author chose “End-to-end encryption for the
quantum era” for the second page. Draft it as launch copy for the
post-quantum upgrade. Explain how messages are protected in everyday
language and end by saying that the server, agent, and clients are open source.
The author approved the English and Persian [page-two copy](redesign/PROGRESS.md#page-2-copy).
The author asked to see page-two encryption and quantum-era illustrations in
the Keryx palette at the same size as the opening logo. The author supplied
the round blue vault with a padlock and orbiting nodes as the reference for
three variations in the [152 × 152 px gallery](redesign/welcome/encryption-art/index.html#vault-variants).
The author chose **A. Front-facing** and asked for the same artwork in several
sizes. The Android drawable uses the exact 456 × 456 approved preview file.
The original and web and desktop exports are linked in the
[redesign progress log](redesign/PROGRESS.md).
The author approved the [page-two HTML layout](redesign/welcome/index.html?page=2)
in both languages and themes after changing «رمزگذاری» to «رمزنگاری» in the
Persian body, then asked to move on to the AI example.
In that example, a person asks for a graph and receives it, then asks for a
reminder in three hours. The agent acknowledges the request and sends the
reminder three hours later. The message timestamps show the elapsed time.
The author chose this example to show how AI works inside a Keryx chat.
The author chose the direct request “Chart our daily sales this week.” and supplied
“Remind me in three hours to review this chart again” for the sample chat.
Show two consecutive agent activities in the existing collapsed card, with
only the latest activity visible, and send the chart reply the next minute,
as the author requested. The visible activity shows the agent fetching
this week's sales data from the database. The approved preview direction
includes the activity's lightning badge and a static count and chevron.
The author approved the [bilingual dialogue](redesign/PROGRESS.md#page-3-draft)
for the [page-three HTML preview](redesign/welcome/index.html). The author
asked to match Keryx's chat screen, change the name to **Sales agent** and use
a generated, sales-themed avatar. In this preview, the author's messages are on the right and
the agent's on the left in both languages. The revised layout is in review.
The author asked for a short introduction with a smaller chat preview and
chose “Set up one or more Keryx agents and give them skills to help you in chats.”
The author's [Persian introduction](redesign/PROGRESS.md#page-3-introductory-copy)
uses «مورد نیازتان» with a space. The author moved the introduction below
the chat and chose the opening sentence's regular gray typography. Only
the Latin terms “agents” and “skills” in English and “Agent” and “Skill” in
Persian are bold and use the palette's accent text color in each theme.
The author asked for a single preview that opens on
page one and supports tapping page dots or swiping. Light and Dark use
buttons styled like EN and FA. The AI chat has mobile and desktop preview
sizes and an outline that identifies its edges in both themes.

The author approved implementing the first three pages in Android on
2026-12-05. [Welcome.kt](app/src/main/kotlin/io/github/pouriya/keryx/Welcome.kt)
uses a native pager and the approved local copy and artwork, including
Vazir in Persian. The theme pills sit opposite EN and FA in the native top
row. Welcome starts in light mode, and its theme and page carry through
account setup and back. The author chose exactly three positions, fixed
above Connect across all pages. The active blue line follows the horizontal
swipe between those positions in either reading direction. The pages fit
the available height without vertical scrolling.
The Sales agent example is a static local conversation with the approved
chart and avatar. The desktop size stays in the HTML review.
The author asked for clearer contrast for incoming light-mode chat bubbles.
Regular incoming bubbles in the example and the Android chat use the
palette's white fill and a 1 dp `#C5D4E8` outline over the `#EEEFF2` canvas.

The author wants one plain-text control per setting, labeled with the
other theme or language. Latin labels use semibold Roboto, and the
Persian theme controls use semibold Vazir. The theme stays on the left
and the language stays on the right in both reading directions.
Dark-mode links and text actions use the button blue `#4576C4`.
The first page shows the standalone rounded wing, white in dark mode
and navy in light mode. The author wants the wing larger than the vault,
with its vertical center 20% farther down from the top of the swipe area.
The visible height targets 68% for the wing and 60% for the vault before
limiting for width. The third page reserves three caption lines and uses
the same chat frame in both languages. Each page centers its copy in
the vertical gap between the artwork and the indicators. The approved
[rounded PNGs and sizes](redesign/welcome/brand/index.html) are shared
from [root assets](../assets).

## What has been decided

| Part | Decision |
|------|----------|
| Stack | **Kotlin and Jetpack Compose**, chosen by the author: state in, screen out, as the web's React, and right-to-left for Persian built in |
| Oldest Android | **Android 10, API 29**, chosen by the author for calls: Android's MediaCodec encodes Opus only from there, so no codec library is bundled. It was Android 8, API 26 |
| Package id | **`io.github.pouriya.keryx`**, chosen by the author: tied to the repository, so it cannot clash. It can never change once installed |
| Binding | **Hand-written JNI, chosen by the author**, in `ffi/`, a workspace crate beside `web/wasm/` holding only the glue around `keryx-core`'s `client.rs` and, for calls, `keryx-moq`'s MoQ client. No UniFFI or other generator. It uses the `jni` crate's safe wrappers, not raw `jni-sys` |
| What crosses JNI | **JSON text, chosen by the author.** One `Client` with `step(input, now)`, as on the web: the input goes in as JSON text and the outputs come back as JSON text, in core's own serde shapes, the same the web sees. Kotlin keeps its own data classes for them, read with kotlinx.serialization, and they are kept in step with core by hand |
| Call keys | **`ffi/` catches the call's key in Rust, chosen by the author.** Its `step()` takes core's `JoinCall` and rekey outputs, which hold the SFrame base secret and the Bearer token, and hands them straight to `keryx-moq`, kept beside the `Client`. Kotlin gets only `{chat, call_seq}`, to start capture and show the call. A JVM string cannot be zeroed and the GC may copy it, so keys never cross JNI. Core stays as it is |
| Media across JNI | **Raw bytes for media, JSON for the rest, chosen by the author.** Kotlin calls `audio(ts, ByteArray)` and `video(ts, ByteArray, keyframe)`, and its receive thread gets device, timestamp, kind and bytes from a blocking `next()`. State, text, call events and `Closed` stay JSON in core's shapes. At about 50 audio and 15 video frames a second each way, base64 and a JSON parse per frame would cost a third more bytes and CPU on every phone |
| Call connect | **On the call's own thread, chosen by the author.** `step()` keeps `JoinCall`'s path, token, key and indexes in Rust and hands Kotlin only `{chat, call_seq}`. Kotlin's call thread then calls `Core.callConnect(handle, server)`, which blocks there for up to 10 seconds, so the chat's WebSocket on the engine thread never waits on a call. `CallKey` and `CallText` never reach Kotlin: the ffi hands them to the joined call. A `LeaveCall` drops the call on a thread of its own, since a clean close may wait, and still reaches Kotlin so capture stops |
| Call frames across JNI | **One `ByteArray` per frame, chosen by the author.** `Core.callNext(handle, timeout)` returns null on a timeout, or byte 0 as the kind: 0 audio and 1 video, then the sender's 16-byte device id, its 8-byte big-endian timestamp and the codec bytes; 2 state, 3 call event and 4 closed, then core's JSON: `{device, state}`, the call event as it came on `events`, which Kotlin feeds back into `step()` as `call_event`, and `{code, reason}`. One allocation per frame and about 20 lines of Kotlin to read it |
| Live audio | **Opus, mono, 48 kHz, 24 kbps, 20 ms frames, chosen by the author**, the same as recordings, through MediaCodec's encoder from API 29. Each frame is its own MoQ group, so a late one is just dropped. Capture is `AudioRecord` with `VOICE_COMMUNICATION` and the platform's echo canceller and noise suppressor, and playback is `AudioTrack` in communication mode. Fixed in the client for now |
| Camera | **Camera2, drawing straight into MediaCodec's `createInputSurface()`, chosen by the author**, with a second Surface for the local preview. No copies or YUV conversion in Kotlin and exact control of size and frame rate, so the lowest CPU on low-end phones, for about 150 lines of setup. CameraX would need a custom SurfaceProvider, close to Camera2 anyway, or frames copied and converted by hand |
| Call in the background | **No foreground service in the first build, chosen by the author:** the screen is kept on during a call instead. Since Android 14 the microphone and camera stop in the background without one, so leaving the app mid-call mutes it. The service, of type microphone and camera with an ongoing notification and a hang-up action, comes with the redesign |
| Ring | **A card on the bare screen with Answer and Decline, and no ringtone or vibration, chosen by the author** for the first build: who calls, and video or voice from the call's body. It goes away on a join from another device, an end or a decline. No notification, since the app does nothing while closed |
| Playback | **A small audio buffer, and video on arrival with no lip sync, chosen by the author** for the first build. Audio goes through a jitter buffer that starts at 60 ms and grows to at most 200 ms when gaps appear, then `AudioTrack`, since voice crackles on a real network without one. Video is decoded by MediaCodec into a `SurfaceView` as each frame arrives, never held back for audio, so lip sync can be off by up to 0.2 s. Holding video behind the same sender's audio by their sealed timestamps comes with the redesign |
| Audio route | **Always the speaker in the first build, chosen by the author**, with no speaker button and no headset routing. The redesign includes a route control and wired and Bluetooth headsets. Its default route needs review for the single call flow |
| Permissions | **Asked when first needed, chosen by the author:** `RECORD_AUDIO` at the first call started or answered, and `CAMERA` when video is on or turned on. A refused one keeps that sense off, and the person still watches, listens and types, which a call allows anyway, with the `state` track saying so. This is Android's own guidance |
| Call screen | **The initial call screen, chosen by the author:** a Video call and a Voice call button beside Send, chosen by the author, starting with the camera on or off, the ring card, the other person's video full screen with the local preview in a corner, mute, video on or off, using the `state` track, a text field with the call's text below it, and hang up. No name, no time in the call, no camera switch and no speaker button. Material 3 only |
| File chunks across JNI | **Raw `ByteArray`s, like call media, chosen by the author.** Core's chunk bytes are `serde_bytes`, which in JSON is a list of numbers: a 1 MiB chunk would be about 4 MB of text, built and parsed on both sides. So the ffi keeps a `put_chunk`'s or `write_chunk`'s bytes in Rust, and its JSON carries only `chunk`, a number Kotlin passes to `Core.chunk(handle, chunk)` to take them. `chunk_read` and `fetched` go in through `Core.stepBytes(handle, input, bytes, now)`, with their JSON holding everything but the bytes |
| File keys | **Kept in Rust, chosen by the author, by the rule for call keys.** The ffi takes `key` out of each file of a shown `message` or `edited`, keeps it by file id, and puts it back into `download` and `edit` commands. Kotlin never sees a file's key. One key opens only its own file, whose opened bytes still reach Kotlin, so this protects files not yet downloaded |
| Chat attachments | See [Chat attachments](#chat-attachments) for sending, recording, opening, saving and resuming transfers |
| Threads | **One background thread holds core's `Client`, the WebSocket and the timer**, like the web's worker. Sockets and timers stay on the platform side, as the root AGENTS.md says |
| Lifetime | **The connection lives while the app is open, for now, chosen by the author.** When the app is closed nothing runs yet. Checking for messages while it is closed is open below |
| Rotation | **The activity is kept through rotation, chosen by the author:** `android:configChanges` covers orientation, screen size and layout, and the keyboard, so Compose only lays the screen out again and the engine and a call carry on. **`onDestroy` closes the call and the engine**, so an activity that really goes leaves nothing running. A call's video rotation is still read once at join, so turning the phone mid-call does not update it yet. Dark mode still recreates the activity, which is now clean but ends a call. **The language changes in place, chosen by the author**, since recreating the activity closed the engine and the app reconnected: the activity swaps its resources for the new language and the screen reads them again, so the engine, its connection and a call carry on |
| Network | **OkHttp** for the WebSocket and REST, chosen by the author |
| Session | **A Bearer token, chosen by the author.** The app logs in with `/api/v1/login/token`, as root AGENTS.md says non-browser clients do. Core hands the token out once with `Token`, and takes it back in `Loaded`, so a closed app comes back logged in. It is kept with the snapshot and never logged |
| Device state | **Two snapshot slots in the app's private files, encrypted with an AES key in the Android Keystore, chosen by the author.** The key never leaves the phone's secure hardware, so a copied backup or a file dump cannot be read. The web cannot do this, which the root AGENTS.md lists as a cost. The token is kept the same way. **Everything is kept apart by server address and account id, chosen by the author**, so one phone can hold accounts on several servers: the snapshot, the token and the archive. It was the username, until the username could change. **A login finds its folder by asking the server first, chosen by the author:** core's challenge names the account, core says `Open`, and the engine hands back that folder's slots. The plain note `last` holds the last account id. The one left behind is kept |
| Archive | **Every message and call row as the server sent it, in its own SQLite file in the app's private files, one per server address and account id, chosen by the author**, opened with Android's built-in `android.database.sqlite`, with no library. Core hands each `sync` page to save; the engine writes it in one transaction and confirms, and only then does core ask for the next. Rows stay ciphertext, opened when shown, so the file needs no encryption of its own |
| Server | **After the welcome screen, the server address is asked for, chosen by the author**, such as `https://chat.example.com`, checked with `GET /api/v1/public/features`, and remembered. The web never asks, since the server serves it. |
| Build | **`android/Makefile`, wrapping a committed Gradle wrapper and `cargo-ndk`, chosen by the author.** `ffi/` is built for `arm64-v8a`, almost every phone in use, and `x86_64`, so it also runs in an emulator. Everything goes through `make`, as elsewhere |
| Toolchain | **What the moq experiment in `/p/test/android` already built with on this machine, as the author pointed to:** Gradle 8.9 from its cache, the Android Gradle plugin 8.7.3, Kotlin 2.0.21 and Android 15 (API 35). The NDK is r30. `dl.google.com` refuses this network, so Google's Maven and the SDK come through `redirector.gvt1.com`, as the experiment found. **That cache is gone, so the toolchain was installed again by hand:** `platform-35_r02`, `build-tools_r35`, `platform-tools_r37.0.2` and `android-ndk-r30` unzipped from `redirector.gvt1.com/edgedl/android/repository/` into `/p/Android/Sdk` as `platforms/android-35`, `build-tools/35.0.0`, `platform-tools` and `ndk/30.0.16248370`, with `~/Android` linked to `/p/Android` for room on disk, Gradle 8.9's zip placed in the wrapper's cache, and `cargo-ndk` 4.1.2 with the `aarch64-linux-android` and `x86_64-linux-android` targets |
| Look | **The redesign's colours and home icon are locked, chosen by the author,** in [REDESIGN.md](../REDESIGN.md) and [redesign.html](../redesign.html). Do not change them until the Android client has been implemented completely from that file. The welcome screen, the account setup screen, the words screen and the chat list use them. The bare screen stays on Material 3 and is no longer on the path. What screens show and how they behave still follow [web/AGENTS.md](../web/AGENTS.md) |
| Welcome | **The first screen, chosen by the author.** A swipeable introduction with Opening, Encryption, and AI chat, implementing the approved [Welcome review](redesign/welcome/index.html). EN and FA use the existing `lang` note. Persian mirrors the introduction and uses the bundled Vazir font. The sample keeps the sender on the right in both languages. Light and Dark take effect on Welcome and during account setup. **Connect to a server** (`اتصال به سرور`) stays above the navigation bar and opens the existing account setup screen. Back returns to the same introduction page. **A saved account skips Welcome**, and logout opens Setup as before |
| Server screen | **One setup page, chosen by the author.** The address stays a field, with username and password on the same page. Leaving the address field checks the server with `GET /api/v1/public/features`. An address that is not one says “This needs a server link, like https://chat.example.com.” One that does not answer says “Can’t reach that server.” One that answers and is not keryx says “That server is not a keryx server.” Each sits under the address, and the box turns red. While the check runs, a circle turns at the end of the box: the right in English and the left in Persian. A server that answers turns the box green, `#1B7F4A` by day and `#6FCF97` at night. **Sign up** is always shown. When the server does not allow registration, tapping it shows “This server does not allow registration.” above the button. The captcha is shown only when the server requires it. Another picture is a refresh icon on the right of the picture, in the same row, named **New CAPTCHA**. The address, username and password boxes are the same height. The password box has an eye at its end, inside the box, the right in English and the left in Persian. Tapping it shows the password, and tapping the crossed eye hides it again. The password box stays above the keyboard when that eye is tapped. When a box shows an error, the form scrolls until that sentence is clear of the buttons. Clicking **Log in**, **Sign up**, or **Set password** puts the cursor in the first empty box. The box says “You should set a username.”, “You should set a password.”, “You should set the code.”, or, for the setup link, “You should set the setup link.” An empty address keeps its own sentence. An account that still needs its words opens the words screen. One that already has a device opens the chat list |
| Setup link | **Pasted, chosen by the author.** The separate form takes the server and token from `https://server/setup#token`. The author hid its “I have a setup link” entry on Log in and Sign up for the redesign. Nothing has to be hosted for it, and it works over plain HTTP. Opening such a link straight into the app is not built |
| Words | **Pills, built.** **The phrase shows as pills, each its number and word, chosen by the author: twelve words are the same size as twenty-four and sit in the middle of the page**, since the square boxes read badly; designs in `tmp/design/words-pills.html`. **Its style B, chosen by the author:** an outlined pill with the number in a small accent circle before the word, which makes the order easy to keep when copying by hand. No logo. The sentence is “Write these down. If you lose them, you may lose this account, and nobody can open your old messages.” Twelve words is the default and twenty-four is the other choice; either length fits on the screen with no scrolling, three words a row, and the words stay left to right in Persian. **The three-word check and the restore screen use the same B pill, empty, chosen by the author**, with the typed word filling it: tapping a pill types that word on the one line under them, and a word not on the list turns its pill red and says “Not one of the words.”, on the check too. Pills shrink below their size only when the keyboard leaves too little room for them. **I wrote them down** is the first button and **Copy** the second, an outlined button. Copy opens a bordered window whose only buttons are a red **Copy** and **Back**, and either one closes it. The red one copies the server address, the username, and then each word on its own line, numbered from 1. The warning is “Copying these words is a poor way to keep them. They stay on the clipboard, and anything that can read it can read them.” The check asks for three of the words, as three pills numbered with their places. A list of at most five matching words appears after two letters. A wrong three says “Those are not the three words.” and **Continue** stays quiet until they match. Back returns to the same phrase, and choosing 12 or 24 makes a new one. A phone that already has words shows the same pills, empty, and one line under them. Tapping a pill types that word. An empty pill is the same size as a filled one, and the pills do not scroll. After two letters, at most five matches sit under the line. When the keyboard is up, **Continue** and **I don't have the words** leave, and the line sits on the keyboard. **Continue** stays quiet until every pill is a real word. A phrase that does not check says “Those words do not check.” **I don't have the words** warns that the old messages stay but this phone cannot open them, nobody can make the old words again, and it cannot be undone, then shows a new phrase. The server still refuses to replace keys, and that comes back as “This account already has its keys.” |
| Texts | **Android string resources, chosen by the author:** `values/` for English and `values-fa/` for Persian, with Android's plurals, and lint catches one missing. They are copied from the web's `en.json` and `fa.json` by hand. The welcome sentence is this screen's own, because the web has none yet |
| Navigation | **Our own state switch, chosen by the author:** one value says which screen shows, and the system back button pops it. No library, as the web has its own router. **The activity is `singleTask`, chosen by the author.** Opening the app again returns to the screen already open and clears any copy stacked on it, so one login keeps one connection |
| Icon | **The approved rounded tile, chosen by the author.** The launcher uses the white tile by day, navy at night and the standalone wing for themed icons. Android packages these from [root assets](../assets) through `res/mipmap-anydpi/ic_launcher.xml` |
| `make check` | **ktlint, Android lint with warnings as errors, and clippy with `-D warnings` and `cargo fmt --check` on `ffi/` and `../moq/`**, chosen by the author. **Lint's newer-version check, `GradleDependency`, is off in lint's config, chosen by the author** so `make check` passes while upgrades wait on the Open list; the strings it flagged are fixed, unused ones removed and counts made plurals |
| Chat list | **The name row, chosen by the author.** A search icon sits at the end of the server's name. Tapping it turns that row into the field, with back on the left. A circle turns at the end of the field for 300 milliseconds while the list is filtered by name, from the first letter, then a clear takes its place and the matches replace the list. Back or clear brings the name back. It looks through messages too: see Search. **A chat already here matches anywhere in its name, as the directory does, asked for by the author** when "ima" did not find nima. The same field also asks `GET /api/v1/accounts?search=`, which the server already has, and a person who is not already a chat is shown too: letter, name, and @username. Tapping that person starts the chat. Tapping a chat still does nothing until the chat screen. The time stays on the name line. The unread count stays at the end of the last line. One check means the server has the message. Two checks mean the other person's device has it. Those two turn blue once seen, `#4576C4` by day and `#C5D4E8` at night. The clock, the one check and the two received checks stay the muted colour. A group keeps one check, and that one turns blue at the first seen. The title is the server's name from `GET /api/v1/public/features`, and only while connected. With no name it is the host with no port. Waiting for network, Connecting… and Updating… replace that title. The list stays, and the app keeps trying. There is no Retry button and no error on this screen. While the title is Connecting, the features address is asked again, and a failure to answer tries again after 2 seconds. The list closes only when that answer is not a keryx server, or when the server says this login cannot stay online. Both open Log in with the address kept, the username and password empty, and no error. The menu button opens your profile, where Devices and Log out moved: see Profile. Devices does nothing until that screen exists. A row does nothing until the chat screen exists. A ringing call is a bar on this list, and a joined call still takes the whole screen. A call is that chat's preview, as its status: Missed voice call, Missed video call, Voice call or Video call. It does not add to the unread count, and it does not move the chat's time. **A row is a little larger than the first build's, chosen by the author:** a 54 dp photo, the name 17 sp, the preview 15 sp, the time 13 sp and the unread count 22 dp high at 13 sp. **So is a chat's header:** 64 dp high, a 44 dp photo, the name 17 sp and the status 13 sp. **The back arrow is one path with rounded joins, 26 dp in a 48 dp tap area, on every screen that has one, chosen by the author**, so it reads as one arrow, with no seam where its lines meet |
| Folders and pins | **Chosen by the author; what they are is in the root [AGENTS.md](../AGENTS.md), under Conversations.** **Selecting is an edit session, chosen by the author:** a check at the top right saves; pin, unpin, drag order, create folder and move or copy to a folder all show at once and go out only on the check, as one change, and Back throws the whole session away. With folders, as the root AGENTS.md says, the session saves the whole arrangement. **A long press on a row, not its photo, starts selecting, as messages do:** a tap then selects or unselects, the selected rows are tinted with a check on the photo, and Back or the X ends it. The photo still opens the profile. **How it looks, chosen by the author from `tmp/design/folders.html`, its B designs:** while selecting, the bar holds X, the count and the check, which fills once something changed. The actions sit in a strip at the bottom, with short names: in All, Pin, Copy and New; inside a folder, Pin, Move, Copy, Remove and New. **Pin and Unpin are one button, chosen by the author:** it says Unpin when every selected chat is pinned, and Pin otherwise. **Remove takes the chats out of this folder only, chosen by the author**, and they stay in All. Move and Copy open one sheet listing the folders, each with its own Move and Copy (Copy only in All, which holds every chat) or "Already in", then Remove from the folder, inside one, and New folder with these. **The sheet's heading names what is selected, chosen by the author:** one name, two names, or two names and how many others, each name cut short on its own so the count always shows, and a long folder name ends in an ellipsis. The New folder box says who goes in it the same way. **A long press on any folder tab opens the Folders sheet, chosen by the author:** drag to reorder, a star for the default, a pencil to rename, a bin to remove, New folder, and a check to save; All has no pencil or bin, **and no handle, since All is always first, chosen by the author with the tabs moving to the top under the title row, All fixed at the row's start and the rest scrolling, not built yet.** Removing asks once, names the folder in at most two lines, says its chats stay in All, and says when All becomes the default. **Each tab's unread count is drawn like a chat's**, white on the accent. **A tab is at least 64 dp wide, its name in the middle, chosen by the author**, so a short name such as All is easy to tap. Pin pins every selected chat, leaving those already pinned where they are, and **new pins go under the ones already pinned**, in the list's order; Unpin unpins every selected one. **Every pinned row gets a drag handle at its right while selecting, once two or more are pinned**, which moves it among the pinned only, inside the session. Pinned rows sit on top in their order, the rest newest first under them, and **a pinned row shows a small pin where the unread count would be**, with the count winning when there is one. The check hands the whole arrangement to core as `Folders`, which shows it at once and keeps it until the server takes it. **The tabs always show, All alone too, chosen by the author**, so a long press on All finds the Folders sheet; tapping one changes the list, and swiping does not, chosen by the author. The app opens on the default folder. **The tab row scrolls to the open tab whenever it changes, chosen by the author**, so the open folder is always in sight, also after Back from search opened one. **The rename box starts with the cursor after the name, chosen by the author.** **A toast may cover the strip while selecting, accepted by the author for now.** **New asks core for an id at once and saves nothing, chosen by the author:** the folder lives in the session and goes with the check, and Back leaves only an unused id. So New needs a connection, and offline it says “A new folder needs a connection.” **At 20 folders, not counting All, New says “You can have at most 20 folders.” from the phone's own count, with no request, chosen by the author.** **Another device changing the folders ends a session, chosen by the author:** it is thrown away, that arrangement shows, and a toast says “Your folders changed on another device.” **A refused save goes back to the server's folders with a toast, chosen by the author:** “Couldn’t save: you can have at most 20 folders. Nothing was changed.” for `too_many_folders`, “Couldn’t save: this server doesn’t let you change that. Nothing was changed.” for `no_permission`, “Couldn’t save: a folder was removed on another device. Nothing was changed.” for `unknown_folder`, and “Couldn’t save the folders. Nothing was changed.” for anything else. **No “Not saved yet” line under the bar, chosen by the author**: the filled check says it. **Search looks through every chat, whatever tab is open, chosen by the author.** **Back from a chat opened through search lands on the list, search closed, on the first folder holding that chat, by name A to Z, and on All only when no other holds it, chosen by the author.** |
| Search | **Chosen by the author; what it finds is in the root [AGENTS.md](../AGENTS.md), under Conversations, and core runs the scan.** While search is open, the tabs All, Accounts and Messages take the folder tabs' place, **at the top once the folder tabs move there, chosen by the author, not built yet**, each with its count, and sit above the keyboard. All shows the matching chats and people, then the messages. Messages read the archive newest first, while the field's circle is a ring with the percent inside; a hit is its chat's name and time over two lines of text around the match, the match tinted. **Tapping a hit opens its chat at that message and flashes it, loading older pages until it is there.** Show older goes on past a page of 20 |
| Saved messages | **The new-device notice shows, chosen by the author:** Saved messages' preview is "New device:" and the device's name, as Android 16, and the notice is a line in the chat with its time, in place of No messages yet. Device names come from the device list. **It stays after a later commit there, chosen by the author**: the server names the notice as the chat's last content, as the root AGENTS.md says |
| Down button | **It counts the other person's messages below the furthest one ever on screen**. A message that was on screen once is never counted again |
| Speed | **Debug builds must be fast enough to use, and slowness is fixed in the code, never with compiler, Cargo or Android flags or a release build, chosen by the author.** So the reaction picker draws each row of 8 emoji as one item on one canvas, each emoji laid out once while it is open, after one item per emoji stuttered on the author's phone |
| Offline | **A start with no network shows what the device kept, chosen by the author.** The chat list, its previews, the names and every message in the archive show at once, under the title Connecting… or Waiting for network, and the server's list replaces them when it answers. Messages sent meanwhile wait in the queue with the clock mark. The title says Connected only once the server answered: a list from the device's own copy never counts. A call kept from the last run is never rung, since only one that arrives live rings. Core keeps the copy: see [core/AGENTS.md](../core/AGENTS.md) **Connecting… loses its dots for half a second as each connection try starts, chosen by the author**, so someone watching sees it retry. |
| Chat screen | **Ink, chosen by the author, drawn in `tmp/design/chat-screen.html` (not committed) and not built yet.** Your messages use `#2A436B` with white text in dark mode and the approved pale blue `#D6E2F4` with dark text in light mode, corrected during the author's call review. This applies to the call archive and its live and saved text too. The other person's messages use the quiet grey. Every bubble is fully round with a visible gap between consecutive ones: bubbles are never joined. In dark mode the seen ticks are `#6CB0FF` and the earlier ones 66% white. In light mode stamps, ticks, and links use the sketch's stronger blue `#315E9C`. The text box is a pill with the send button inside its end. **A tap opens the options modal, and a long press starts selecting, chosen by the author.** **Then, for every chat: a tap on the bubble no longer opens the modal, only a tap on the empty part of the message's row does, and the bubble's own parts keep their taps, a link, a reaction chip, a file, a reply's quote, a name or the thread count, chosen by the author, not built yet.** The modal is centred in the space above the keyboard, the same place for every message, and quotes the message in one line cut with an ellipsis. It has Reply for every message, Copy for text messages only, and for your own Edit and Delete, which asks first. **Selecting:** after the first long press a tap selects or unselects, and the header counts them. While every selected message is yours, a red remove badge with the count replaces the send button and asks first. One that is someone else's brings the send button back. **Reply:** from the modal, or by swiping the message toward the start of the screen. The text box shows a Replying to bar with an X, and the reply carries a quote strip with the sender's name and a line of the original. Tapping it scrolls to the original and flashes it. A deleted original says Deleted message, and one this device cannot open says Message unavailable. **A link opens when tapped, chosen by the author, and a number of 5 or more digits copies** and shows Copied. **A mention, `@username` of an account the message mentions, opens that person's profile when tapped, chosen by the author.** **Links and mentions are the seen ticks' blue, `#6CB0FF`, underlined, chosen by the author**; a number is only underlined. **Tapping the time opens the times modal:** server saved, received and seen, with Not yet where it has not happened. **A message this device cannot open** is a grey bubble, a lock and Can't open this message with Tap to see why, which opens a modal explaining it. No coloured bar sits beside any quote or bar. **In a group or channel the times modal is one row per member, chosen by the author** over a Seen by and Received by list or tapping a member for theirs: the saved time on top, then each member the server's `times` answer lists, with their photo and name and their Received and Seen times side by side under it, Not yet where missing. The next page of 50 is asked when the list is scrolled near its end, under a Loading line. Edit on a non-text message is not decided: see Open |
| Stickers | **Drawn in `tmp/design/stickers-questions.html` (not committed), chosen by the author.** **The picker is like Telegram's, chosen by the author:** a sticker button at the start of the text box opens a panel in the keyboard's place, and becomes a keyboard button that brings the keyboard back, as tapping the text box does. On top, a strip of pack icons, each its pack's first sticker; under it every pack in one scrolling grid under its name. An icon jumps to its pack, and the strip follows the scroll. **A tap sends at once, chosen by the author**, as a reply when the Replying to bar is up, and the panel stays open. **Recent stickers come first, in a Recent section with a clock icon first in the strip, chosen by the author**, hidden while there are none: `kv`'s `recent.stickers`, at most 20, newest first, and a sticker sent goes to its front. Reply from a message's menu brings the keyboard back, as it focuses the text box. **In the chat a sticker is 160 dp with no bubble, and an animated one loops, chosen by the author**, its time and ticks in a small pill on its corner. One removed from the server shows Sticker unavailable and leaves the picker. Its menu has Reply, and Delete on your own: no Edit, which the server refuses, and no Copy. **Its WebP is kept in the app's cache folder, chosen by the author**, as `cache/stickers/<id>.webp`, read from there and never fetched again, since a sticker's bytes never change, unless Android clears the cache. Static and animated WebP both decode through Android's `ImageDecoder`, with no library. There are no management screens: stickers come from `keryx sticker` |
| Questions | **Drawn in the same file, chosen by the author.** A question shows its intro, or its first question without one. **The Answer button shows only on questions another account sent, and goes once this account has answered, chosen by the author**, so a question an agent sent as you has none. Answering again means deleting the answer first, after which the button comes back. **Answer opens a bottom sheet, chosen by the author**, up to about 90% of the screen, one question at a time: radios for a single choice, checkboxes for a multi, a number field with its range and unit checked against the range and step before Next works. **Write your own is the last option and opens a box, chosen by the author:** on a single choice it replaces the pick, on a multi choice it adds to the picks, and **on a number it empties and dims the field, so the answer holds a number or text, never both, chosen by the author.** **Skip all is on every step, chosen by the author**, beside Back, Skip and Next, and goes to the summary as Skipped all. Back keeps what was chosen. The last step is a summary with Send. The X or the dimmed chat closes the sheet without sending. **An answer shows a line naming its question, which jumps to it, then each question in bold with its answer, Skipped in italics, or one Skipped all line, chosen by the author.** A deleted question's answer says Message unavailable and shows the answers with the question and option ids it cannot name; one whose question is further up says so, and a tap loads up to it. The question's menu has Show answer once answered, by anyone, which scrolls to the answer and flashes it. Your answer's menu has Edit, which reopens the sheet filled in and sends an edit, and Delete. Android has no screen to send or edit a question |
| Suggestions | **Drawn in `tmp/design/suggestions.html` and approved by the author**, as the root [AGENTS.md](../AGENTS.md) says under Suggestions. An ack is never a bubble: `Talk` keeps the open chat's acks beside its reactions and folds this account's newest into its suggestion's bubble, a clock while it waits for its sequence id. **Accept turns while it saves, and a refusal shows under the buttons**: core answers a refused accept with a bare `Event::Error`, so `Talk` keeps the suggestion being accepted and gives it the next error, until Accept or Decline is tapped again or the chat closes. **Whether a move would take the chat out of other folders is asked of `Core.fold`**, core's own `client::fold_name` over JNI, against the folders the list shows. The unread count leaves acks out, and an ack changes nothing in the chat list. A suggestion with no text previews as "Suggests the folder Apollo" after a folder icon, and one from a newer keryx as "Suggestion". **Your own decline reads "You declined", and the other person's, on a suggestion your account sent, "Babak declined", chosen by the author.** **Once accepted, the folder's pill says Open and its row opens that folder's tab, found by `Core.fold`, the first in tab order, as accepting found it; once declined, the row has no pill, chosen by the author.** Persian Open, «باز کردن», is a draft. Android cannot send a suggestion or delete an ack |
| Profile | **What it shows is in the root [AGENTS.md](../AGENTS.md), under Profiles, drawn in `tmp/design/profile.html`.** **Its code is one new file, `Profile.kt`, chosen by the author:** the profile page, its editors, the photo sheet, the crop screen, others' profiles and the round photo used everywhere. **An opened photo is kept as `cache/photos/<id>.jpg` in the app's cache, chosen by the author**, as stickers are, read from there and never fetched again, since a photo id is never reused, unless Android clears the cache. **The photo's JPEG crosses JNI through `Core.stepBytes`, chosen by the author**, as a file's chunks do, so its bytes never become a JSON list of numbers. **The page is the big photo of `tmp/design/profile-redesign.html`'s B, chosen by the author**, as the root AGENTS.md says; both pages start at the top and scroll, the photo going up with them, and the bar fades in once it has gone. The whole view decodes its one photo at its full 640 pixels, uncached. **Your own page has a Language line and a Theme line above Devices, chosen by the author**, replacing the Dark theme switch: they are `kv`'s `lang` and `theme`, under the root AGENTS.md's Settings kept per account. Language shows English or فارسی, and Theme System, Light or Dark; tapping either opens a small list of its choices, and a tap chooses and closes it. **The phone keeps a copy of the account's whole `kv`, opened, in its folder, and uses it at start and while offline, chosen by the author**, so the list opens in its theme at once. Every `kv` change from core overwrites it. With no `theme`, or System, the app follows the phone, and so do the welcome and login screens, before any account is open. **A `lang` from `kv` that differs from the phone's is applied in place, as under Rotation, and waits while this phone is in a call, chosen by the author**, so another device never changes a call's screen. **A new account sends the welcome screen's language as its first `lang`**, once its words are set, as the root AGENTS.md says. |
| Presence | **What it shows is in the root [AGENTS.md](../AGENTS.md), under Devices, drawn in `tmp/design/presence.html`.** The dot sits on a direct chat's photo in the list, on the header's photo, and not on the profile, where the state's word sits under the name over the big photo and, offline, the Active and Connected lines sit in the Info card. The header's line is the state's word in the dot's colour, or "active" and when, muted, or the @username when nothing may be shown. The app tells core it is on screen in `onStart` and off it in `onStop`, as `InApp`, and the engine hands every new client the last one. |
| Copying | **keryx says "Copied" only below Android 13, chosen by the author**, for a message in a chat and a username on a profile. Android 13 and later shows its own "Copied to clipboard" whenever an app copies, which would show two notices |
| Groups and channels | **Drawn in `tmp/design/groups.html` and approved as drawn by the author, not built yet. From its first sketch, chosen by the author:** a + beside search in the chat list's title row opens New group and New channel, **as a small menu, chosen by the author** over a sheet explaining each kind, **centred in the screen's height, chosen by the author** over hanging under the +, **and in its width too, chosen by the author** so it stays centered on screens wider than the drawing, with the + on a tinted circle while it is open; making one is two steps, **the name, photo, bio, links and options first, then adding people as an optional step, chosen by the author** over people first, so a group or channel can be made with its creator alone and people added later; **More options folds open in place under the switches, chosen by the author** over a page of its own; a group's chat tells people apart by names in their own colours, with no photos; topics are a row of chips under the header; a thread opens as a sheet over the chat; a group's page is like a person's profile, the big photo and cards; an invitation is a card in the middle of the empty chat it is for, with Decline and Join. **From its second round, chosen by the author:** step 1 says Next in its bar and step 2 Create, there even with nobody picked, both faint until there is a name; after Create the list shows with the new chat on top, nothing opened; a name shows on the first message of a run only; a thread's count sits inside the bubble at its foot; membership lines are small centred pills, and act as messages, as the root AGENTS.md says; a message mentioning you is a tinted bubble; a channel's posts are bubbles. **Topics are a list, like Telegram's, chosen by the author** over the row of tabs under the header, a side column of topics, or both with a switch: opening a group or channel with topics shows its topics as rows like chats, General first, and tapping one opens it as its own chat. **Each topic has an icon, a circle in a colour taken from its id with the name's first letter, and General a #, chosen by the author** over a colour and emoji the maker picks, so nothing changes on the wire. **Drawn first in `tmp/design/groups.html` before it is built, chosen by the author.** **A topic has its own page, opened from its header, chosen by the author:** like the group's, its big photo, about, an Options card, a Moderators card, Close and Hide, and Remove topic in red. **Rules show as a card under About on the group's and the topic's page, cut after a few lines with a tap to read all, and once in a sheet with OK when someone joins the group or first opens the topic, chosen by the author.** **Section 4 of that drawing is approved as drawn by the author, replacing the topic tabs:** the list's header is the group's and opens its page; **every group's or channel's header, inside a topic too, and every topic's row show the chat list's two people, or a channel's horn, before the name, chosen by the author**. **A pencil at its end, for those who may manage topics, opens the Topics sheet, and a long press on a row does nothing, chosen by the author** over a + and a long press; the chat list's row is unchanged and opens the list; a thread works as before inside a topic; a hidden topic shows to moderators faded with a crossed eye, a closed one with a lock beside its name and, for members, a line in place of the text box; a moderators-only topic says so in place of the box; the topic's page has its photo, About, Rules, Options, Moderators (2), Close topic and Hide topic switches and Remove topic; its options are their own page, starting from the group's, with Who may write as a dialog and the four times permissions as "Members see" switches; its Moderators page lists its own, with Add a moderator for group owners and Remove as moderator on a tap, then the group's owners and moderators; Edit topic has the photo, name (32), labelled Bio (140) and Rules (2,000) and links; **creating a topic is a page like New group's first step, with no people step, chosen by the author:** a tinted box at its top with the group's photo says "A new topic in Apollo" and that everyone in it will see it unless hidden, then the photo and name, Bio, Rules, Add a link, Hide until ready, and More options folding open its own options; Create is faint until there is a name and opens the new topic. The rules show once, in a sheet with OK. **That they were shown is kept on the device only, chosen by the author**, in the app's own settings, so a new device shows them once more and the server learns nothing. The group's page gains a Rules card under About. What follows about topic tabs no longer holds. **Topics were drawn again after the folders**: their row under the header keeps General fixed at its start and the rest scrolling, as the chat list's All, with no All chip. A thread's new replies show as its count and a badge; a channel post with no comments has Comment at its foot; the thread sheet covers most of the screen. **The group's page:** tapping a member opens a sheet of actions, and a profile opened from it goes back to that sheet; members can be searched; they sit under tabs All (the default), Moderators (owners and moderators) and Members, each online first; a role is a line under the name. **From its third round, chosen by the author:** a membership line's reactions are chips centred under its pill and its thread count a small link under them; a reply's quote of a line shows only the line's words, with no sender; a chat with topics opens on the topic you left; a long press on a topic tab by someone who can't manage topics shows the toast "Only owners and moderators manage topics."; topics are turned on and off only in the group's Options; a topic tab where someone mentioned you shows the @ inside its unread count, one pill such as "@3", drawn as an icon rather than a letter, chosen by the author over the @ on the count's corner, beside it, in place of it, or before the name. **Numbers, chosen by the author:** every unread count, on a chat's row, a folder or topic tab and a thread's new replies, stops at +99, and its pill grows to hold "+99" and "@+99" without leaving the screen; member counts are always exact, such as "1,204 subscribers"; a thread's total stays exact words, such as "128 replies"; a reaction chip's count is exact in groups and channels too, such as "👍 1,204"; **a row of folder or topic tabs with an unread tab out of sight shows a small blue dot at that edge, chosen by the author** over an arrow, the hidden count or a blue edge, at the end or, once scrolled, at the start after All or General, and the tabs never run under it; **topic tabs have the end's dot only, chosen by the author**, and their scrolled row fades into the page at either edge where more of it is hidden, so a cut tab never looks like part of General; **the chat list's @ moves inside the row's count too, as "@4", chosen by the author**, matching the topic tabs; **while join requests wait, those who may let people in see an icon, with no number, in the group's or channel's chat header and on its chat list row, chosen by the author**; **the icon is a person with a clock in the accent colour, chosen by the author from five drawn**, since it reads as someone waiting and is not Add people's person with a plus; **in the header it sits at the bar's far end, with the name between the photo and it and a long name cut short before it, and on the list row it sits on the preview's line just before the unread count, or before the @ count, and alone at the row's end when nothing is unread, chosen by the author**; **tapping it opens the Requests page, chosen by the author**; **the member tabs of groups and channels alike are two lines each, the name over its exact count, three equal tabs always in sight, chosen by the author**, since "Subscribers 1,201" does not fit on one line; the line under a member's name says their role, and presence in words only when they are offline, such as "Owner · active 4m ago", since the dot already shows online, away and busy; the member tabs show their counts in a circle of the tab's own colour, grey on the tabs you're not on and dark on the open one, so it never looks like an unread count. **Invitations:** Decline declines at once; Ask to join opens a sheet with the note; a channel's invitation says Subscribe. Their details are being drawn. **Refinements chosen by the author:** saving rules on this phone, in Edit group, Edit topic, New group or New topic, counts as having seen them, so their writer gets no sheet there; the Rules card shows Read all only when its text is cut; History's lines are approved as drafted, "Sara edited the topic", "Sara changed the topic's settings", "Sara made Babak a moderator of the topic", "Sara removed Babak as a moderator of the topic", "Sara edited a message by Babak", "Babak deleted their own message", "Sara created the topic", and Before and After on an edited message, with their Persian; the Moderators tab lists owners too, as drawn, so a new group shows "Moderators 1"; the group screens take the rest of the app's night blue, `#4576C4` for fills and `#C5D4E8` for text, over the drawing's `#7FA6E6`; ownership transfer follows the People search and confirmation above; Findable stays a switch in Options, owners'; after Create the new chat's row is tinted until it is opened or the list is left; the Topics sheet's pencil keeps renaming in place, so the sheet stays one session saved with its check; a topic's slow mode picker starts with "Same as group", showing the group's value, and its Off means off. The topic tabs' code and their strings are removed |
| Order | **Files and calls first, chosen by the author.** The bare screen can log in and send an encrypted message. It stays in the code and is no longer on the path, so sending, files and starting a call from the phone wait for the chat screen. The welcome screen, the account setup screen, the words screen and the chat list are in. The list search asks the directory too. The chat screen is next, then the device list, following [web/AGENTS.md](../web/AGENTS.md) |

## Group and channel creation

The author chose one Create step, with the required username base beside its fixed `_group`
or `_channel` suffix. The display name, bio, rules, links and options are optional. The
base supplies the default display name. Creation runs through the durable outbox and the
form keeps its input if the server refuses the username. Add people and set a photo from
the new chat after creation. Its username appears in the chat's profile and findable
directory results.

## Direct call redesign

- **An incoming call rings on any open keryx screen, chosen by the author.** The first release rings
  inside the app only.
- **The entry point, ring and history are for a Call, chosen by the author.** Microphone and camera
  settings belong to the person joining. **Both sides use a preview with independent microphone
  and camera controls, both off on entry, chosen by the author.** One Join action uses those
  settings. Joining with both off preserves incoming audio and video and lets the person send
  text. The outgoing preview has **Record this call** off until selected. The incoming call shows
  whether recording was requested and asks for explicit consent when joining. **Decline** refuses
  the call. An unrecorded call can be started separately.
- **In-call text has a collapsible panel, closed when joining and opened from Chat, chosen by the
  author**, so people can use the full media view when listening or watching.
  **The text composer and Send sit below the call controls, chosen by the author.** Hang up asks
  for confirmation only while the in-call text panel is open, because the controls are close to
  the composer. **Hanging up ends the direct call on both screens, chosen by the author.** The peer returns to the conversation when the call ends.
- **Declined and recorded calls appear as ordinary message bubbles between messages, chosen by the
  author.** The person who declined sees **You declined** under the missed call. A recorded call
  shows a play control and duration. **Play opens the call detail and starts replay, chosen by the
  author.** Tapping the rest of the bubble opens the same view paused, so someone can read the text
  quietly. The message's normal options and reactions work like the rest of the chat.
  **Either person can choose Remove recording in call detail, chosen by the author.** Confirming
  it opens the same text-only detail and removes Play from the bubble on both accounts.
- **The approved sketch is the Android implementation reference.** The incoming ring uses the
  bottom sheet, the preview puts the device controls over the camera stage, and the live screen
  uses the compact chat panel and lower-corner local video from the sketch. The camera switch
  appears when the phone has both lenses.
- **The audio route starts on a connected headset, otherwise the speaker, chosen by the author.**
  Turning the camera or microphone on or off leaves the route alone. The Audio output sheet
  presents the available routes.
- **Core opens one call's saved events on demand, chosen by the author**, so the transcript stays
  encrypted in Android's existing archive and the opened text lives only while its detail is open.
  The same bubble opens missed and answered details. The saved end event updates the original
  bubble and list preview. The decline status comes from the saved decline in the same archive.
  Android downloads the sealed file on demand and opens its SFrame media in Rust. The replay
  timeline uses the relay and capture clocks, highlights the current text, and seeks when
  someone taps a line.
- **The sketch for review is [tmp/design/calls.html](../tmp/design/calls.html), chosen by the
  author**, alongside the other local Android drawings.

## Session and account errors

The author chose a sign-in explanation above the account fields when a saved
session is missing or rejected, with the current Log in and Switch account
controls. An initial login has no session warning. Actual sign-in, signup,
setup and recovery failures go to the matching form attempt. Server
reachability belongs by the address during setup and in the connection
header while viewing saved chats. Opening an offline profile leaves presence
unknown. Optional presence updates run when connected and deliver no form
error. Error text on these screens is localized in English and Persian.

## Client script chat design review

The author chose to review the agent direct chat in
[one interactive HTML page](redesign/chat/scripts.html) before Android
implementation. It compares English and Persian in light and dark with one
shared state picker. It follows the chat redesign's fixed message sides,
compact bubbles, time footer and bundled Vazir font.

The author chose a persistent **Review action** button on the original
request. A bottom sheet shows the agent's required task description, the operation performed by
Keryx, and its exact arguments or the exact result text. Dismissing it keeps
the action pending so the user can keep chatting and return later. The source
viewer opens full screen, is read-only and shows highlighted Starlark in the
chat's theme. Back returns to the request in its place in the chat. Capability
requests and responses run in the background without chat bubbles, chosen by
the author. Android registers its available script functions when the client
opens, so a first-sync request receives the same capabilities as a request
made after opening the chat. The review also covers an Auto follow-up, a completed run on
another device and a declined run. The author chose to show a run's result
inside the original request card. Declining a request updates the card to
Declined in place. The result remains a separate protocol message for the
agent. The author moved the mode control to the opposite end of the chat
header from the agent's name. It follows the header's direction in Persian.
The author chose equal, full-width halves for Yes and No on the approval
sheet and for Run and Deny on the request card. The source link sits in the
request header so the Run and Deny row has the full card width.
The author chose a neutral mode control with small rounded corners and a
centered mode dialog. The dialog centers within the available space as the
keyboard appears or disappears. The approval and result sheets open expanded
so short actions and results fit on first opening. Secondary script buttons
have a visible outline, chosen by the author. Yes is blue, No amber, Always
green, and Never red so the four choices are visually distinct.

The [Conversations script fixture](redesign/conversations/index.html?list=scripts)
shows the preview chosen by the author. When the request is the latest message,
show the code icon, its current status and its original title on one line.
Use the request's original timestamp and count an incoming request as an
ordinary unread message. Status updates do not add to the unread count or
change the timestamp or sort order. A newer message takes over the preview as
usual, and a pending approval remains in its original request inside the chat.
The author approved moving to Android implementation from this drawing.

The author chose `ScriptChat.kt` for the request, approval, source and mode
UI and `ScriptRuns.kt` for the account worker. The existing JNI layer carries
JSON. Evaluation runs off the UI and chat socket threads. A Run or Deny that
could not reach the server shows a retry message and needs a fresh tap.
An already claimed run can continue its local steps offline. Automatic
navigation waits for Keryx to be visible so a script does not launch the app. The
author chose title-only search for script requests. They remain normal unread
content and appear by their title in message-search results. Script source,
preview text and folded results are outside the search index for requests.
Script archive search runs in the background and returns hits to Starlark
without changing the app’s current search. The author chose one core
navigation function, `keryx.ui_goto`, with platform handlers and a saved
setting per agent. Navigation starts enabled and goes through the usual
approval decisions. Android has no controls for that setting yet. The core
function handles chat, message and Search destinations. The approval sheet shows
the required `task` separately from the actual destination and arguments.


## Agents

- **The author accepted [the Android agent drawing](../tmp/design/agents.html) as the implementation
  reference.** It is a local HTML file under git-ignored `tmp/design/`, in the same place as the
  earlier drawings. It uses the author's phone's 384 × 832 dp canvas and the existing Compose
  layouts. Ask the author through the Q&A tool when an open choice needs a decision.
- **Create and manage agents from Your profile → Agents, chosen by the author.** Creation and owner
  controls are in one place.
- **Permissions follow the existing group Options layout.** Each grant is a full-width switch row.
  The preview puts them in one scrollable card and leaves out category headings.
- **Android reads capabilities from `GET /api/v1/agents` through Core, chosen by the author.** The
  response says whether agents are enabled, whether the owner can create agents or grant admin,
  which server permissions the owner can grant, and the per-owner limit. An assigned grant the
  owner can no longer give appears unavailable. Saving removes it, chosen by the author.
- **The one-time setup screen has separate sections for the server URL, token and 12 recovery words,
  with a copy button for each, chosen by the author.** A link opens the Configuration section of the
  agent's GitHub README for deployment instructions. The screen hands over the values individually.
  Use the permanent `agent/README.md#configuration` URL, chosen by the author, with the README to be
  added separately. Back confirms leaving the one-time view and Done exits directly, as approved.
- **Every activity uses the standard incoming or outgoing message bubble, chosen by the author.** One
  activity shows its text without a count or expand control. For two
  or more consecutive activities that fold together under the root AGENTS.md's rules, the collapsed
  card shows the latest step and a footer with the group total and a chevron. **The footer expands
  the group inline into separate activity rows in chronological order, chosen by the author.** Only
  the first row has the count footer. Tapping that footer collapses the group. Each activity keeps
  its own message options and reply target. The design is in `tmp/design/agent-activity-opening.html`
  for review.
- **A message search hit opens the exact matching activity, chosen by the author.** If its group
  hides that step, Android expands the group inline so the activity can be read and acted on.
- **The agent badge is a circle with a CPU glyph on the avatar, opposite the presence indicator,
  chosen by the author.** It mirrors with the presence indicator in Persian. The account name has
  no badge beside it. Its outer diameter matches the nearby presence indicator, chosen by the author.
  On the full-width profile photo the badge goes at the bottom opposite the
  status line, chosen by the author.
- **The chat-list drawing uses the existing folder strip.** All is fixed at the left in English and
  the right in Persian. Other folders scroll beside it. Activity keeps its text preview and counts
  as unread per message under the root AGENTS.md's rules.
- **Android refreshes a group's or channel's roster for membership events sent to moderators as
  well as those sent to everyone, chosen by the author.** Disabling an enrolled
  agent updates the roster without reopening the app.

## Graph messages

**Android is the first client to display graphs, chosen by the author.** The existing message
bubble shows the optional title in bold above the PNG and the optional caption below it, with
the normal time and delivery marks. The bubble scales the whole PNG to fit. Tapping it opens
the same PNG in Keryx's full-screen viewer with zoom so dense labels can be read, chosen by the
author. Android keeps each sealed PNG in its private cache so it can reuse the render across app
restarts, chosen by the author. Graphs follow Keryx's chat theme, including the OS theme when
Keryx is set to System. Android requests the matching variant and keeps both sealed PNGs once
they have been rendered. Graphs support normal reactions, replies and deletion and contribute to
unread counts like ordinary messages, chosen by the author. The author approved the bubble,
viewer, errors and conversation list in [the HTML5 design](../tmp/design/graph-messages.html).
The title appears once, above the PNG in the bubble, and in the full-screen viewer's header.
Long captions use the same preview and reading sheet as attachments. The viewer places the caption
over the chart so the chart keeps its size and position. Tapping the empty space in the message
row opens Keryx's existing options modal with **Download as CSV** and **Download as Excel**.
Downloads go straight to Android's Downloads, chosen by the author. CSV keeps the graph's original
UTF-8 bytes. Excel saves a real `.xlsx` workbook with numeric data and literal headers and category or pie
labels, built with Android's XML and ZIP APIs in `Attachments.kt` without a new dependency.
The filename has the graph title with spaces replaced by dashes, or `graph` for an untitled
chart, followed by an underscore and local time with its RFC 3339 offset. Colons become dashes
for the filename, as in `Coast-route_2026-11-26T14-30-05+03-30.xlsx`, chosen by the author.
The conversation-list preview uses the title, or **Pie graph**, **XY graph** or **Bar graph**
when the title is empty, with a small icon for its kind. The author approved the same 3:2 bubble
and viewer for all three kinds, following the core PNG size. The approved errors keep the caption when a graph's
data is invalid or the device cannot draw it. A message without a key uses the existing locked
message view.

Android opens a picture when its bubble first needs it. `Core.graphImage` passes the chart JSON to
core and returns the PNG and any replacement sealed bytes as byte arrays. Android keeps the sealed
bytes by server, account, chat, message and theme in the private cache and uses the decoded bitmap
for both the bubble and viewer. See [the graph message design](../AGENTS.md#graph-messages).

## Chat attachments

The author chose the behavior below and approved the redesigned
[chat and viewer](../tmp/design/attachments-v2/chat.html),
[source sheet and send review](../tmp/design/attachments-v2/send.html), and
[voice controls](../tmp/design/attachments-v2/voice.html) as the Android references. The review
prototypes are local under `tmp/design/`. Match their layout, colors and spacing on the phone.

- **Picker and composer.** A paperclip beside the field opens a Keryx sheet with Photos & Videos,
  Files, and Music, following Telegram's separate entry points. Each opens an Android picker so
  Keryx can reuse system browsing. In an empty composer the mic takes the Send button's slot. The
  active reply applies to each outgoing attachment message, including each file sent in a batch.
- **Review.** Before sending, the user can remove selections and edit the caption, prefilled from
  the composer draft. Photos & Videos sends one item as its own message or up to 20 images and
  videos as one album. The album has a shared caption, optional descriptions per item, and
  a scrollable filmstrip with an arrow at each end. Reorder by dragging or with the arrows. Use one full-width field in the
  bottom strip. The description action opens the selected item's description in that field and
  Done restores the album caption. The field grows for multiple lines, then scrolls. Files and
  Music use the short review sheet and allow multiple selections, sent in order as separate messages. The batch caption goes on the first file, as in Telegram's document flow.
  Detect the kind in every picker. Images and videos keep their MIME types, PDF and office
  documents go as doc, and unrecognized types go as file. MP3 goes as music for MIME types
  `audio/mpeg`, `audio/mp3`, and `audio/mpeg3`, or a filename ending in `.mp3`. It goes out as
  `audio/mpeg` with the title, artist, duration and cover BlurHash when available.
  Use `ImageDecoder` for image previews and `MediaMetadataRetriever` for video and MP3 metadata.
- **Where sending works.** Saved Messages, direct chats, groups, channels, topics and threads use
  their existing permissions. Where slow mode applies, the user sends one message at a time and
  the review explains the restriction on separate sends. An album is one message.
- **Recording.** Hold the mic to record, release to send, swipe sideways to discard, or swipe up to
  lock. The locked recorder offers Pause, playback preview, Resume, Send and Discard, with
  accessible controls for the gestures. The recording strip replaces the composer. Paused preview
  and locked recording use the same positions for Delete, waveform, the secondary action and Send.
  Leaving the chat or app discards an unsent recording so
  the microphone and its temporary draft do not stay active. Record mono Opus in Ogg, which Android 10 supports and
  matches Telegram's voice-note container. Show a voice note's duration and waveform before
  download using the encrypted metadata approved under Files in the root instructions.
  Before uploading a single or paused-and-resumed recording, Android rewrites the Ogg pages with
  Opus packet end positions and an end-of-stream marker. The encoded Opus packets are preserved.
  Outgoing voice notes show the same waveform and duration while uploading, with the percentage
  inside the progress circle and delivery status in its usual place.
- **Receiving.** Tap an attachment to download it, with progress and retry. Open images and videos
  in a full-screen viewer, with photo zoom, album navigation and video controls. Voice and music
  play inline with play, pause and seek. Documents and generic files use Android's Open with
  through `ACTION_VIEW` and a `FileProvider`.
  Keep those file controls circular before, during and after download. In Persian, keep the size
  and its unit together, separate from the file format.
  Completed downloads go in an app-private cache per server and account so they can be reused
  after reopening the app until Android evicts them. After a successful send on this phone, put the
  staged originals in the same cache so the sender can open or play them immediately and after
  reopening. This also applies when sync confirms a send whose acknowledgement was lost.
- **Captions and viewers.** Photo captions have no divider above them, chosen by the author.
  Light mode uses the light chat canvas around the image in review and in the viewer, chosen by
  the author. The viewer has no box around its caption. The caption uses dark text in light mode
  with a fade into the viewer canvas where it crosses the content.
  Attachment and graph bubbles show up to three lines with **Read more**
  when needed. The reading sheet scrolls and preserves paragraphs. Put the viewer caption over
  the media so Next, Previous, and different caption lengths leave the stage and the chat behind
  it in place. A media item's description takes precedence over the album caption in the viewer.
  When both exist, Read more opens both.
- **Overlay input.** The picker, review, viewers, caption reader and options modal own touches in
  their visible area, including blank space. Covered controls are hidden from accessibility and
  cannot receive touches. Tapping an exposed scrim dismisses its sheet.
- **Reactions.** Attachment bubbles keep the regular reaction chips and the same inset as text
  bubbles. On a light attachment bubble, use the light chip palette with a dark count.
- **Export.** Tapping outside the bubble in the same row opens the existing Keryx options modal,
  with its existing replies, reactions and permissions. Use **Download** in that modal to save a
  copy straight to Android Downloads. **Save to gallery** writes photos to Pictures/Keryx and
  videos to Movies/Keryx, including every item in an album, chosen by the author. Reuse an
  original or cached copy when available. If the file needs downloading, show progress and keep
  the export request alongside the encrypted local transfer checkpoint so it can finish after a
  reconnect or when Keryx is reopened. Keep the MediaStore destination while writing to recognize
  an already published copy after an interruption.
- **Continuing transfers.** Resume uploads and downloads after reconnecting and after reopening
  the app, with progress saved privately. For uploads the server already exposes the accepted
  chunk count. For downloads it serves chunks by number. If a separate file in a batch fails,
  pause at that item and offer Retry or Skip so the rest remain in order.
  Put the percentage inside the circular progress indicator for every attachment type, including
  while saving an attachment from the options modal. The ring replaces the active action's icon
  in that row, with no change to the modal's size.
  Leave the same row gap between pending, failed and sent attachments and align their edges by kind.
  Leave space below the last message before the composer, as in the approved HTML.
- **Resuming uploads.** Core stores upload checkpoints with the action. It stages a private copy
  below 50 MiB and verifies the original source's chunk digests at 50 MiB and above. If a source
  becomes inaccessible or changes, report the reason and pause the affected batch or album.
  Recover the server's upload progress up to message submission. Once the message has been
  attempted, reconcile its exact signature and file ids before reopening any source.
- **Android layout.** `Attachments.kt` holds the sheets, viewers and recorder, so their lifecycles
  have one home. `ChatScreen.kt` and `Engine.kt` connect them to the chat and transfers.
- **Media APIs.** Use Android's MediaRecorder and built-in audio and video players. The requested
  recording and playback controls fit Android's APIs without a new library.

## Durable queue redesign

See the [shared queue decisions](../AGENTS.md#durable-queue-redesign) and the
[implementation notes](../tmp/notes/message-queue-redesign.md).

### Offline previews and rules after restart

- Use the durable archive for the offline chat-list preview, chosen by the author. A newer
  saved message should appear as soon as the list opens. Use its saved edits and fall back
  to the previous visible message when the newest has been deleted or hidden.
  Update unpinned order from the archive as well. Keep the existing treatment of pins,
  calls, thread replies and acknowledgments. A permanently unreadable newest visible row
  shows “Can’t open message” at its original time, chosen by the author.
  Wait for one batched archive read before opening the offline list. Read only chats from
  the account's saved chat list. Android supplies archived rows and core verifies and
  opens them for the preview. The author chose the batched `read_previews` request, its
  `previews` result and the dedicated `chat_previews` UI event so a restored preview
  avoids replaying timeline messages or call alerts.
- A rule write on this phone counts as read after core confirms that specific save, chosen
  by the author. This applies when the form closed during an app restart. A refusal or an
  uncertain result stays unmarked. Writes from other devices follow the existing rules-sheet
  behavior.
- Store the confirmed writer's rules marker in the per-account SQLite `rules_seen` table
  keyed by chat and topic, in the same transaction as outbox completion. Keep reading existing manual OK
  acknowledgments from settings. The author chose this to close the restart window
  between completing the action and saving its marker.
- Confirm this phone's write by the reply to its attempt or by its matching signature in
  sync, chosen by the author. An identical text saved by another device can resolve the
  profile action through its existing recovery rules. The read marker stays unset in that case.
- Count the specific confirmed rules write even if an optional photo or another form
  action is still pending. Apply this to queued group and topic rule edits, including the
  rules step of a new topic. Group and channel creation keep their interactive behavior.

- The author kept downloads on tap or on export for the first release, so receiving a message keeps
  its attachment metadata and does not fetch the file bytes.
- Tap and export ask core using the archived chat id, original message sequence and file id.
  Resolve the authorized download's private bytes by its core job id. Stage small upload sources
  when the intent is saved, including while it waits for a reply target. Separate messages in a
  selection share a batch id. Skipping a failed send or discarding an album keeps a sealed local
  receipt. Keep the existing durable profile photo path.
- Keystore-encrypted snapshot slots will live in the account's SQLite database with the event queues
  and archive, so queue completion and the state it depends on can land in one transaction.
  `EventStore.kt` and `FileStore.kt` hold the platform adapters.
- While Android is running Keryx, it processes the queues of every signed-in account with one
  worker per hostname and account id. The port belongs to the connection address. After the process
  stops, the queues resume when Keryx reopens. First sign-in waits for the encrypted snapshot and
  durable worker handoff before opening chat actions. A saved account starts its worker directly.
- Your profile has Accounts and Pending actions, chosen by the author. Each account in the switcher
  shows its pending count. An expired account stays at login with a Switch account button so other
  accounts remain reachable. The account's own queue remains saved.
- A storage failure has a specific reason and keeps the existing queued work. If the first save
  fails, the composer or form keeps the unsaved input and the user retries the action explicitly
  with the same id. An identical duplicate resumes the existing
  item successfully, and an id collision with different data is a conflict. The storage contract
  distinguishes full storage, denied permissions, busy storage, corrupt data, conflicts, and
  missing or changed sources. An unreadable queue pauses its account and reports the error.
- Losing access to a topic clears the private copies of its files. Files already exported to
  Downloads or Gallery remain under the user's control.
- Pending work or a failure is visible on the screen that submitted the action and in an account-level
  list, so work from another signed-in account remains findable. Management forms wait for the server
  before closing. A username action prompts for the password when core requests it and the prompt can
  be reopened from Pending actions. The password remains in memory only.
- The author chose to send the new topic's sealed profile and options with its saved client-generated
  ID in one create action. The topic's photo is added afterward. Folder editors use draft-local IDs
  until their actions are ready.
- Explicit logout warns if work remains. A successful logout or other end of this device clears its
  queue and staged files. A device-end marker, chosen by the author, lets the app finish interrupted
  cleanup on reopen before running that account. Session expiry pauses the queue until the same
  device signs back in. The Devices dialog under Your profile can end a different active device
  after recovery words are supplied. The confirmation waits for the result.
## Open: do not decide these, ask

- **Agent follow-ups, chosen by the author.** Put capabilities in the JWT in a future auth change.
  Add the agent README and its Configuration section separately.
- **Checking for messages while the app is closed.** The author wants something like a check every
  5 minutes, or another way that uses less battery than a connection kept open. Android's own
  scheduler, WorkManager, runs periodic work at most every 15 minutes, not 5. The usual low-battery
  way is a push service that wakes the app: Google's FCM, which tells Google when a message arrives,
  or a self-hosted one such as UnifiedPush
- **Plain HTTP and backups, done for now and not decided.** The app allows plain HTTP, so it can
  reach a server without TLS such as the one on this machine, and turns Android's backups off, since
  the locked files could not be opened anywhere else anyway. Whether a release keeps plain HTTP is
  to ask
- **The chat screen's undecided parts:** the no-key modal's wording is a draft; whether Edit shows on a
  non-text message with a caption; the times modal for someone else's message; what the
  header shows during a selection that includes someone else's message beyond the send button
- **Suggestions, built so and not decided:** while accepting waits for the server to take a folder made
  offline, Accept keeps turning until it does, as core sends the ack only after the folders' `done`
- **Stickers and questions, built as the demo shows and not decided:** the picker asks the server for the
  pack list each time it opens; its grid has 5 columns, with no search; the panel is
  280 dp tall until the keyboard has opened once, then the keyboard's height; Write your own stops at 2,000
  characters with no count. The Persian texts for stickers, questions and answers are drafts, and so are the profile's
- **Folders and pins, built so and not decided:** the handles hide while the list is filtered by search;
  the photo opens the profile even while selecting; a long press on a tab while selecting opens no sheet and changes tab as a tap does;
  each action clears the selection and the session stays open, and the strip's buttons dim while nothing
  is selected; tapping another tab while selecting drops the selected chats it does not hold; Move and
  Copy's sheet says "Already in" once every selected chat is in that folder, and lists each folder's chat
  count; the rename box is titled "Rename folder", with the name filled in and Cancel and Save; the name
  box has no hint and allows two folders with the same name; the Folders sheet's check is quiet until
  something changed; a toast stays 3 seconds; a tab's name over 160 dp ends in an ellipsis; a new folder's
  id refused by the server, not offline, shows the refused save's text for its code; until core first
  hands over the folders there are no tabs and no selecting. The Persian texts for folders are drafts
- **Presence, built so and not decided:** while this phone is offline every dot and line goes, since it
  cannot know, and the header shows the @username; under a minute counts as 1m ago; opening a profile of someone with no
  presence yet asks `presence_of` once; Saved messages and your own page have no dot. The Persian texts
  for presence, Language and Theme are drafts
- **Profile's big photo, built so and not decided:** the photo loads the full 640-pixel image, not the
  320 kept for small photos, showing the kept one or the BlurHash meanwhile; a dark shade at its top under
  the status bar and one at its foot under the name; the state's word over the photo in light green, red or
  orange; a name in two lines at most; Voice call and Video call only once a direct chat with them exists,
  while Message starts one; no count of devices on Devices; the foot of your own page reads the server's
  name and host; the page's ground is `#0F151D` at night and `#F2F4F8` by day, its cards `#1A2330` and
  white. The Persian texts for the new lines are drafts
- **Reactions, built so and not decided:** chips stand in the order of their oldest reaction still there,
  so removing one can move a chip; this phone's own reaction shows at once, and one being removed hides at
  once, coming back if the server refuses; a message that failed to send has no emoji row; a tap in the
  picker reacts and closes it; the picker is 60% of the screen, less while the keyboard leaves less room;
  search ignores colons around a shortcode; the strip's jump is animated, as the sticker panel's. The Persian
  texts for the picker are drafts
- **Reactions, built and chosen by the author from `tmp/design/reactions.html`:** a row of emoji
  under the options modal, with no double tap; the row shows the newest of `recent.reactions` first,
  then 👍 ❤️ 😂 😮 😢 🙏 not already there, six in all, then +; a reaction shows as a chip inside the
  bubble under its text, one per emoji with its count, yours tinted; tapping your chip removes it and
  tapping another adds the same. **A person may put several reactions on one message, chosen by the
  author**, each its own reaction message, so tapping one of yours removes only that one. **+ opens a
  picker whose emoji list comes from core, through the `emojis` crate, chosen by the author**, so web
  and desktop show the same set later; each client draws its own grid. **The picker has its groups,
  search and skin tones, chosen by the author:** a strip of group icons that jumps and follows the
  scroll, as the sticker panel's does, a search field, and a long press on an emoji with tones to choose
  one. **Search matches the crate's English names and shortcodes only for now, in Persian too, chosen by
  the author**, its hint saying so. The phone asks core for the list the first time the picker opens.
  A message's chips come from the archive, one per exact emoji, as the root AGENTS.md says. **An emoji
  tapped in the row or the picker always adds a reaction, even one this person already put on the
  message, chosen by the author**, so a chip counts reactions, not people, and tapping your own chip
  removes only your newest with that emoji. **The strip's icons are fixed, one per core group, chosen by
  the author:** 🕘 for Recent, then 😀 👋 🐻 🍔 ✈️ ⚽ 💡 ❤️ 🏳️ in core's group order, as drawn plus one
  for people. **A long press on an emoji with tones opens a small row above it with the emoji and its 5
  tones, and the choice is not remembered, chosen by the author:** the grid keeps the plain emoji, and
  Recent holds the toned one once used. **The app bundles Noto Color Emoji through
  `androidx.emoji2:emoji2-bundled` 1.7.0, about 11 MB, chosen by the author** over hiding what a phone's
  font cannot draw, so the picker is the same everywhere. It draws only what the phone's own font lacks,
  started in `MainActivity` with emoji2's own start, which would fetch Google's downloadable font, removed
  from the manifest. An emoji newer than the bundled font still shows as a box. **A chip shows its whole
  count with no cap, accepted by the author for direct chats**, where two digits only widen the chip a
  little; in groups and channels it stays exact too, chosen by the author with groups
- **Search, built so and not decided:** All shows at most 3 chats, 3 people and 3 messages, each with See
  all opening its tab; a hit keeps up to 48 characters before the match, cut at a word; a person from the
  directory with no chat yet shows New in All; voice notes are never matched, having no text. **The Saved
  notice, built so:** after a restart the engine reads it back from the archive, since the server's list
  never names a notice as its last content, and core does not check its stamp again there. List previews
  stay in the old language after a language change until the chat's next message. The Persian texts for
  search and the notice are drafts
- How a reaction chip shows a large count, such as 1,200, once groups have reactions
- Upgrading the Compose BOM, 2024.12.01 with 2026.09.00 out, and activity-compose, 1.9.3 with 1.13.0 out,
  after groups are committed, chosen by the author to wait
- The folder layout and code style, once the first slice works
- Release signing, the store, and how the app reaches people
