# Android QA setup

Use this before testing a fix or feature on the phone, or before handing the
phone back to the author for testing. Run shell commands from the repository
root. The guide uses USB ADB and a local HTTP server. The setup ends with the
phone signed in and a fresh direct message delivered in each direction.

## ⚠️ Resize screenshots before loading them into context

**Always reduce each screenshot to 25% of its original width and height
before opening it with an image viewer tool or loading it into model context.
Use only the resized copy in context and in QA reports.** This applies to
every capture, including screenshots supplied by the author.

Find an installed image resize tool. For example, with FFmpeg on `PATH`,
resize a PNG saved in the run's private directory.

```bash
ffmpeg -hide_banner -loglevel error -y -i "$QA_DIR/screenshot.png" \
  -vf 'scale=trunc(iw/4):trunc(ih/4)' -frames:v 1 -update 1 \
  "$QA_DIR/screenshot-25.png"
```

**Python fallback when no resize tool is available.** This uses plain
Python 3 with no packages to install. It handles non-interlaced, 8-bit
RGB and RGBA PNGs, as produced by Android's `adb exec-out screencap -p`.

```bash
python3 - "$QA_DIR/screenshot.png" "$QA_DIR/screenshot-25.png" <<'PY'
import struct
import sys
import zlib
from pathlib import Path

def paeth(left, above, corner):
    estimate = left + above - corner
    return min((left, above, corner), key=lambda value: abs(estimate - value))

def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

png = Path(sys.argv[1]).read_bytes()
signature = b"\x89PNG\r\n\x1a\n"
if not png.startswith(signature) or len(png) < 33 or png[12:16] != b"IHDR":
    sys.exit("Expected a PNG screenshot")

width, height, depth, color, compression, filtering, interlace = struct.unpack_from(">IIBBBBB", png, 16)
if depth != 8 or color not in (2, 6) or any((compression, filtering, interlace)):
    sys.exit("Expected a non-interlaced 8-bit RGB or RGBA PNG")

compressed = bytearray()
offset = len(signature)
while offset + 12 <= len(png):
    length, kind = struct.unpack_from(">I4s", png, offset)
    if kind == b"IDAT":
        compressed.extend(png[offset + 8:offset + 8 + length])
    if kind == b"IEND":
        break
    offset += length + 12

channels = 3 if color == 2 else 4
stride = width * channels
pixels = zlib.decompress(compressed)
if len(pixels) != height * (stride + 1):
    sys.exit("Unexpected PNG scanline length")

small_width, small_height = max(1, width // 4), max(1, height // 4)
previous = bytearray(stride)
output = bytearray()
for y in range(height):
    start = y * (stride + 1)
    row_filter = pixels[start]
    row = bytearray(pixels[start + 1:start + 1 + stride])
    if row_filter > 4:
        sys.exit("Unsupported PNG scanline filter")
    if row_filter:
        for i, value in enumerate(row):
            left = row[i - channels] if i >= channels else 0
            above = previous[i]
            corner = previous[i - channels] if i >= channels else 0
            if row_filter == 1:
                predictor = left
            elif row_filter == 2:
                predictor = above
            elif row_filter == 3:
                predictor = (left + above) // 2
            else:
                predictor = paeth(left, above, corner)
            row[i] = (value + predictor) % 256
    if y % 4 == 0 and y // 4 < small_height:
        output.append(0)
        for x in range(small_width):
            column = x * 4 * channels
            output.extend(row[column:column + channels])
    previous = row

header = struct.pack(">IIBBBBB", small_width, small_height, 8, color, 0, 0, 0)
Path(sys.argv[2]).write_bytes(
    signature + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(output)) + chunk(b"IEND", b"")
)
PY
```

Check that the command succeeded before opening `screenshot-25.png`. A
1080 × 2340 screenshot becomes 270 × 585. If resizing is unavailable or
fails, use ADB's UI layout dump and leave the screenshot unopened. Capture
UI evidence away from screens that display credentials or recovery words.

## 1. Connect the phone over USB

Run `adb devices -l`. If `adb` is missing, put the Android SDK's
`platform-tools` on `PATH`. The app needs Android 10 (API 29) or newer. The
SDK, NDK and build dependencies are listed under Toolchain in
[Android's decisions](AGENTS.md#what-has-been-decided).

| What ADB shows | What to do |
|---|---|
| No phone | Ask the author to unlock the phone, use a USB data cable, and enable **USB debugging** in **Developer options**. If Developer options is hidden, tap **Build number** seven times in Settings. Reseat the cable or try a different data cable or USB port, then list devices again. |
| `unauthorized` | Ask the author to accept **Allow USB debugging?** on the unlocked phone for this computer. List devices again after they confirm. |
| `offline` | Unlock the phone, reconnect the cable, and list devices again. If it persists, check whether another SDK installation is supplying `adb`. |
| `no permissions` on Linux | Check the host's Android USB udev rules and account permissions. [Android's hardware setup guide](https://developer.android.com/studio/run/device#set-up-a-device-for-development) |
| More than one device | Identify the intended USB phone by model and serial. Ask the author if it is ambiguous. |

Set `ANDROID_SERIAL` to the phone's serial from the list. This selects the
phone for the install target and subsequent ADB commands in this shell.

```bash
export ANDROID_SERIAL='<phone-serial>'
adb get-state
adb shell getprop ro.product.model
```

Continue when ADB reports `device` and the model matches the intended phone.
For a step that needs a person at the phone, give the author the exact screen
or prompt to act on, wait for their reply, then verify the result with ADB.

## 2. Choose the server

Check the port from the current task, any server from a previous QA run that
may still be up, and the default dev port `5991`. On Linux,
`ss -ltnp` lists listeners. Probe each candidate with
`curl --fail --silent --show-error --max-time 5 http://127.0.0.1:PORT/api/v1/public/features`
using its actual port. Keryx replies with `ok: true`, `data.registration`,
`data.captcha` and, when configured, `data.name`. Verify the running
instance's config and data path. If the HTTP probe fails, check which process
owns the port and whether Keryx is configured to serve HTTPS there.

If a Keryx server is running, ask the author which of these to do and keep the
turn open for the answer. Use the question tool when available, or ask in a
message and wait.

- **Use the running server.** Keep its accounts and fixtures. Set `QA_PORT`
  to its listener port.
- **Start a new server.** Use a free port and a separate QA data directory.
- **Stop and reset the running server.** Confirm the exact instance and data
  paths covered by the reset. Stop that instance, remove the approved data,
  and restart with the confirmed config.

If there is no Keryx server, start a fresh QA instance on port `5991` when
free. If that port is occupied, leave its listener in place and use a free
port. Use the chosen port consistently in the server config, ADB mapping,
phone address and peer command.

### Start a fresh instance

The example below enables open signup for disposable QA accounts. For a test
that needs closed registration, set `allow = false` and add a private
`[operator]` token using the [server config example](../server/server.toml).
Set `QA_PORT` to the chosen port before writing the config.

```bash
QA_PORT=5991
umask 077
QA_DIR="$(mktemp -d /tmp/keryx-qa.XXXXXX)"
mkdir "$QA_DIR/www" "$QA_DIR/files"
cat > "$QA_DIR/server.toml" <<EOF
listen = "127.0.0.1:$QA_PORT"
public_url = "http://127.0.0.1:$QA_PORT"

[database]
type = "sqlite"
path = "$QA_DIR/keryx.db"

[registration]
allow = true
username_min_length = 2
password_min_length = 4

[www]
directory = "$QA_DIR/www"

[files]
directory = "$QA_DIR/files"
EOF
printf 'QA directory %s\n' "$QA_DIR"
make -C server start-dev CONFIG="$QA_DIR/server.toml"
```

Keep the server running in that terminal. In the terminal used for the rest
of QA, set `QA_PORT` and `QA_DIR` to the same values and verify the host
response.

```bash
curl --fail --silent --show-error --max-time 5 \
  "http://127.0.0.1:$QA_PORT/api/v1/public/features"
```

If the test needs a setup link, run the dev binary built by `start-dev` with
the same config. The path below uses the Makefile's default target and
output directory. Paste the resulting link on the phone as described below.

```bash
QA_TARGET="$(rustc -vV | awk '$1 == "host:" {print $2}')"
QA_VERSION="$(make -s -C server version)"
"server/build/keryx-$QA_VERSION-$QA_TARGET-dev" \
  --config "$QA_DIR/server.toml" user add '<username>'
```

## 3. Install and launch Keryx

On port 5991, the install target builds the debug APK, sets the reverse
forwarding, and installs the APK in place.

```bash
make -C android install
```

For a different port, use the build target and forward that same port on the
phone and host.

```bash
make -C android build
adb reverse "tcp:$QA_PORT" "tcp:$QA_PORT"
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
```

Check that the install returned `Success` and that the selected port appears
on both sides of the mapping. Launch the app.

```bash
adb reverse --list
adb shell am start -n io.github.pouriya.keryx/.MainActivity
```

An in-place install keeps the app's data. If Android refuses an update because
its signature differs, find the matching build or ask the author before
uninstalling or clearing app data.

## 4. Sign in on the phone

Choose the account path from the task. Reproducing a bug may need existing chat
history or a saved device. Testing new-account behavior needs a new account. A
handoff needs the account and starting screen the author can continue from. If
the intended path is unclear, ask with the question tool or a message and wait.

1. From the welcome screen, tap **Connect to a server**. If the app resumes a
   saved account, check its username and full URL in **Your profile → Accounts**.
   Select the matching saved account or choose **Add account** to open setup.
2. On the setup screen, enter the chosen `http://127.0.0.1:PORT` address, then
   leave the field to trigger the reachability check. The field turns green
   when the phone reaches Keryx. If it fails, recheck the host's features
   response, the target phone, the reverse mapping and the address in the app.
3. Use **Log in** for an existing account or **Sign up** when registration is
   open. For a closed-registration test, paste the operator's complete
   one-time link into **I have a setup link**, then set the password. Solve a
   CAPTCHA when the server asks for one.
4. For a new account, save the words in order before confirming the words the
   app asks for. For an existing account on a fresh device, restore with that
   account's saved words if prompted. Verify the intended account opens the
   chat list and shows the server name or host in the title after sync.

Keep the server URL, username, password and exact recovery phrase for each
disposable account used in the run, including the peer. Keep them in an
owner-only file such as `$QA_DIR/accounts.txt`, created with `umask 077`.
When reusing a server, create a private directory under `/tmp` the same
way for any new credentials. Record the file path so the author can request
the disposable values during the test. The file follows the host's temporary
file cleanup, so check that it still exists before resuming after a reboot.
On the isolated server above, use two-character usernames and four-character
passwords so they are easy to type. Keep credential values out of the repo
and routine QA reports.

## 5. Verify a text round trip

Build the real client used as the phone's peer. The path below uses the
Makefile's default target and output directory.

```bash
make -C server drive
QA_TARGET="$(rustc -vV | awk '$1 == "host:" {print $2}')"
"target/$QA_TARGET/debug/examples/drive" "http://127.0.0.1:$QA_PORT"
```

At the driver's stdin, enter `signup <peer-username> <password> <words>` for a
new peer on an open server, or `login <peer-username> <password> <words>` for
an existing peer with recovery words already set. Use a valid, space-separated
phrase and a password without spaces. For a fresh isolated peer, the repo
provides a [test phrase](../server/tests/common/person.rs). For closed
registration, set up the peer's account and words first, then use `login`.
The driver's signup and login commands require a server without CAPTCHA. If
the chosen QA server requires one, ask the author how to run the smoke test
before reporting readiness.

1. Enter `find <phone-username>` in the driver. Wait for `chat <id>`.
2. Open that direct chat on the phone and send a fresh identifying text. Enter
   `pump 2000` in the driver to process incoming events. Check for a new
   `msg <chat> <seq> kind=Some(Text) ...` line for the same chat. The driver
   reports delivery metadata. The message body stays private.
3. Enter `say <different fresh text>` in the driver. Check for `sent` and
   verify that exact text appears in the phone's open chat.

Report the phone model, build, server URL, test usernames and the result in
each direction. If a step fails, report where and what you observed. Once the
round trip passes, leave the phone signed in and the chosen server running for
the next test. For a handoff, return the phone to the screen the author will
start from. Set up `keryx-agent` separately if the author requests it.

## Feature QA notes

The author chose manual checks on their physical phone through ADB. Use taps
and typing, the UI layout dump and resized screenshots.

### Calls

For hardware call QA, use the same APK on two physical phones, signed in as
separate accounts in a direct chat. This exercises both devices' cameras,
microphones and networks.

**Galaxy A54 check:** two QA installs in split screen exercised incoming calls, recording
consent, live camera and microphone, text with both off, and hang-up with and without the
text panel. The same message appeared in both chats, and its normal reply, reaction and delete
actions worked. The recording opened paused or playing as selected, its text sought the replay,
and a fresh install restored from the recipient's words opened the same recording and text.
Removing just the recording left the call message and text in both accounts. Audio quality,
A/V timing across two physical phones, and headset routes still need a two-phone check.

In an earlier two-phone test, turning a phone recreated the activity and
built a second engine and call. The old call kept playing unseen, and the
two engines took the device's chat socket from each other several times a
second.

### Agent UI, graphs and reactions

The preview was checked in Chromium in both themes and Persian RTL. Agent
management, activity, exact search, roster refresh and the non-owner view
were tested on the author's Galaxy A54.

For graph checks on the phone, send graphs from agent scripts or `drive.rs`.
Reactions were checked on the author's phone.

### Durable queue phone checks

The Android adapters, JNI and screens passed their build checkpoint. The
debug APK had both native ABIs and passed Kotlin, Android and Rust lint.

For the queue redesign release, the author approved clearing Keryx app
data on the test phone and keeping the existing versions for that release.

Checked on the author's Galaxy A54 after the approved Keryx-only reset, with an isolated
server and two signed-in Android accounts.

- Fresh sign-in opened the list after the encrypted SQLite handoff. Both accounts ran at once.
  The unselected account stored and acknowledged the peer's messages. Switching accounts
  restored the background account's group name immediately.
- Offline text, a display-name change and attachment jobs were visible after force-stop and
  reopen. The name editor stayed open while offline. The queued text and name reached the
  server on reconnect. Session expiry kept a pending send and showed Switch account.
  Reauthentication reused the same mobile device and delivered the saved text.
- A username change prompted for its password when ready. The Devices dialog ended only
  the selected Linux test device and kept the Android device signed in.
- An 11 MiB upload staged bytes equal to the original and sent after its source path was
  removed. Its export survived a stop after chunks 1 and 2 had completed out of order.
  The resumed download skipped those two chunks and the exported bytes matched the original.
  A 51 MiB upload saved its digests offline. After restart it reported a missing source.
  Retrying with changed bytes reported the change and sent zero replacement chunks.
- A queued new topic retained its bio, rules, visibility and photo after restart. The
  topic-list regression kept a live-added topic through an offline reopen and preserved a
  second topic added by another account while the creation was queued.
- The ordinary account stored each hidden row at the owner's sequence with only chat,
  sequence, timestamp and hidden flag. Revealing the topic replaced both placeholders.
  Hiding it again removed the unselected account's private file and restored the placeholders.
  The Downloads export remained byte-identical.
- A disposable unreadable database remained byte-identical, and Android showed a typed
  storage error. A read-only store reported permission denied. The test restored the
  original database and the original file modes.
- Logout warned about pending work. Reopening after a simulated interrupted device end
  cleared the marked account's database and staging files. The other account's database,
  cached download and public exports stayed available.
- The signed APK from the final `make all` installed and used the saved test account.
  A later phone check reproduced a download stuck at 100% after the private file was finalized.
  Android now publishes availability separately from chunk counts so the attachment control
  redraws when the file is ready. A fresh download on the rebuilt APK switched to Open
  without another tap.
  A test send reached the server and appeared in the SQLite archive.

The follow-up passed `make all` for both Android ABIs. On the Galaxy A54, the chat list
restored an archived edit after an offline restart. A topic and its rules were queued
offline. On reconnect both actions completed, and SQLite stored the rules marker under
the server-issued topic ID. A second offline restart opened the topic directly, and the
saved rules were still available in topic details. The app update preserved the test
account's data.

### Attachment phone checks

Checked on the author's Galaxy A54 with an isolated Keryx instance and a separate sending account.

- Sent an album, reordered its scrollable thumbnail strip, and checked that Next kept the viewer
  stage fixed while the caption changed. Checked English and Persian layouts in dark and light
  themes, including the caption and navigation controls above Android's bottom bar.
- Tapped, held and swiped in a video review over a covered document's Download and options
  targets. The document still needed downloading after the review closed. Checked blank space
  and Send in the file review, and added two reactions to a light attachment bubble through its
  options modal to verify the inset and dark count.
- Recorded and played voice notes and played received MP3s. A received voice note showed its
  waveform and duration before download. The sent voice bubble and waveform kept their pixel
  bounds when the upload percentage changed to Play.
- Verified one send at a time under group slow mode. With an injected first-file upload error,
  Retry sent both files in order and Skip sent only the queued file. A separate batch kept the
  reply on both messages and put the caption on the first file.
- Interrupted uploads and downloads and reopened the app. Both resumed from the next chunk, and a
  pending Downloads export finished after reopening. Compared bytes for Downloads and Gallery
  copies and opened a downloaded PDF using Android's chooser. The options modal kept its bounds
  while Download's icon showed the percentage.
- Exported X/Y and pie charts. Compared CSV bytes and checked the `.xlsx` contents for numeric
  cells, literal labels and the phone's local time and UTC offset in the filename.

Android build and lint passed. Chromium passed 76 prototype layout checks across the two
languages and themes, along with the attachment and graph export flows. A full screenshot
comparison for every Android state remains open.

### Session and form errors

- With a signed-in test account on a disposable server, close the app and
  reopen it with the server unreachable. The saved chat list remains visible
  with its connection state. Opening an available cached profile leaves
  presence unknown and adds no login error.
- Restore connectivity, then point the test address at a fresh disposable
  instance. Reopen with the previous test session. Its rejection opens Log in
  with the explanation above the fields and Switch account in the header.
  An unsuccessful presence fetch adds no error to that form.
- Keep one test account signed in. Switch away while its presence or profile
  request is in flight. Its completion leaves the selected account's form,
  error and progress untouched.
- Submit incorrect credentials, an expired setup link and a wrong recovery
  phrase separately. Each failure appears only on its own form and the
  person can correct the information and retry. Repeat in Persian.

### Client scripts in agent direct chats

Use a disposable person, their agent and a second device of the person's account
when checking claim routing. The agent can use the existing Starlark tool to send
`keryx.request_script_capabilities(chat)` and `keryx.send_script(chat, source,
title=…, preview=…)`. The agent's normal observation loop receives the results.
The agent integration tests provide examples of these calls with a local fake
model. Check the first capability exchange before opening the agent chat.

1. In English and Persian, in light and dark, open the agent chat. The script mode
   is at the far end of the header. Check normal message corners, the timestamp,
   reaction placement, swipe to reply, and the composer around a script card.
   Run and Deny should each fill half the card's action row. Yes and No should
   each fill half the approval sheet's decision row, including their visible
   button surfaces. Open the mode dialog with the keyboard open and again with
   it hidden. Check that the dialog fits the available space, shows all three
   modes on a standard phone, and preserves the composer draft when dismissed.
   Open a short action and a short result. Both sheets start expanded with the
   details and decision controls visible.
2. Send a request with distinct words in its title, preview and code. Check the
   Conversations row and its unread count. Search for each word in the app.
   Only the title matches. Open its hit and read the syntax-highlighted source.
3. Run a script that searches the archive, sends a text message and prints its
   result. Dismiss the first action sheet, restart Keryx and reopen the same
   request. Check the saved action's task description and exact arguments.
   Approve the send once, check its AI badge and verify the peer gets one
   message across another restart. Approve sharing and compare the agent's
   received text to the exact text shown in the sheet.
4. Deny a fresh request and check that its card and Conversations status change
   in place. The agent gets one declined result. While a different run waits,
   send a normal message and check it takes over the Conversations preview.
5. Check Yes, No, Always and Never, including a script branching on a denial.
   Check that Read-only blocks sends while permitting approved reads, navigation
   and result sharing. Check a fresh device starts in Restricted.
6. After a successful run, use `previous_request` to link a follow-up. In
   Restricted, tap Run again on the same device. In owner Auto, the linked
   request can start there by itself. A link to an unfinished request is a
   fresh independent request. Try offline Run and Deny, then reconnect and
   verify they need a new tap when the server never received the claim.
7. Test `keryx.ui_goto` with a chat, a saved message and a Search query. An
   approved navigation waits if the app leaves the foreground. In a separate
   run, `keryx.search_messages` returns hits without changing the open Search
   screen.
8. Send requests with a missing task, a two-word task and invalid navigation
   arguments. The original card explains the error, and the agent gets one
   terminal result. A malformed call never performs an action.

Example script for the first run. Replace the chat ID with the disposable
recipient's chat and use a word present in that account's archive.

```python
hits, err = keryx.search_messages("pickup", task="Find the pickup messages")
if err != None:
    print("Search", err["code"])
else:
    sent, err = keryx.send("RECIPIENT_CHAT_ID", "Pickup confirmed.", task="Send the pickup confirmation")
    if err == None:
        print("Sent confirmation", sent["seq"])
        print("Matching messages", len(hits["hit_list"]))
    else:
        print("Send", err["code"])
```
