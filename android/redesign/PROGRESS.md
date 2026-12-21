# Android redesign progress

## Current review · Chat window

**2026-12-20.** Capture the existing Android chat before proposing changes
to mixed LTR and RTL text, links, numbers, bubble sizes, the Message times
window and delivery marks. The [HTML reference](chat/index.html) recreates the
Galaxy A54 layout with the phone's 384 dp width and 0.9 font scale. The fixture
selector switches between mixed text and other message types. Tap a timestamp
to open the current timing window. The adjacent 25% capture follows the
language, theme and selected reference state.

The isolated QA accounts exchanged short and long English and Persian text,
mixed-script sentences, a URL with query digits, bare and inline numbers in
both scripts, a reacted message, a sticker, a question card and a chart. The
captures record the difference in message sides and wrapping between English
and Persian. They also show a single server check, two received checks and
the blue seen checks. An outbound message queued with the isolated server
disconnected captured the [pending clock](reference/chat-qa/en-dark-clock.png).
Android's current chat uses the platform's Persian
fallback font. The baseline uses the matching font files already in the
repository for comparison.

| Galaxy A54 captures at 25% | English | Persian |
| --- | --- | --- |
| Mixed text, dark | [Chat](reference/chat-qa/en-dark.png) · [Times](reference/chat-qa/en-dark-times.png) · [Seen](reference/chat-qa/en-dark-seen.png) | [Chat](reference/chat-qa/fa-dark.png) · [Times](reference/chat-qa/fa-dark-times.png) · [Seen](reference/chat-qa/fa-dark-seen.png) |
| Mixed text, light | [Chat](reference/chat-qa/en-light.png) · [Times](reference/chat-qa/en-light-times.png) | [Chat](reference/chat-qa/fa-light.png) · [Times](reference/chat-qa/fa-light-times.png) |
| Other message types, dark | [Latest](reference/chat-qa/media-en-dark.png) | [Latest](reference/chat-qa/media-fa-dark.png) · [Scrolled to earlier](reference/chat-qa/media-fa-dark-earlier.png) |
| Other message types, light | [Latest](reference/chat-qa/media-en-light.png) | [Latest](reference/chat-qa/media-fa-light.png) |

The native layout is in [ChatScreen.kt](../app/src/main/kotlin/io/github/pouriya/keryx/ChatScreen.kt#L1538).
`MessageRow`, `CopyText`, `floatTime`, `Ticks` and `TimesModal` cover bubble
geometry, wrapped text, timestamps, checkmarks and the timing window.
[Talk.kt](../app/src/main/kotlin/io/github/pouriya/keryx/Talk.kt#L649) identifies
links and copyable numbers. [Chats.kt](../app/src/main/kotlin/io/github/pouriya/keryx/Chats.kt#L2576)
draws the checkmarks and clock.

Chromium verified both fixtures in all four language and theme combinations,
the timestamp dialog, the controls and a 320 px viewport. The HTML follows
the measured A54 bubble positions. Font rasterization and graph text remain
slightly different in Chromium.

**2026-12-20 · Chat redesign draft.** The author chose incoming messages on
the left and outgoing on the right in English and Persian, compact rounded
bubbles with a smaller corner on the sender's side, and a dedicated footer so
the timestamp and delivery marks keep their position. The [redesign review](chat/index.html)
opens on the draft. The Layout selector returns to the measured Android
baseline and the nearby capture shows the original phone screen.

Each paragraph now takes its reading direction from its own text. The preview
isolates URLs and number expressions, keeps authored digits and punctuation,
and wraps long links inside a content-sized bubble. The Bidi edge cases
fixture includes adjacent punctuation, dates, times, a signed amount, a
phone number, mixed-script paragraphs and a long query string. The draft
uses bundled Vazir for Persian, keeps time and marks in the lower-right
footer, and preserves a fixed-width space for the outgoing delivery mark.
[W3C guidance on inline bidi markup](https://www.w3.org/International/articles/inline-bidi-markup/)

Chromium verified the draft at 320 px, 384 px and desktop widths in English
and Persian in both themes. Bubble widths and message sides matched across
language changes. Timestamps stayed below the content at the same insets,
and the outgoing footer kept its width for the clock, one check and two
checks. The original Android layout also passed its comparison checks. The
draft is ready for HTML review before Android implementation.

**2026-12-20 · Light-mode seen marks.** The author found that the seen and
delivered checks looked too similar and chose color alone to distinguish them.
The author then asked for a brighter blue. Seen checks use `#1261C5` in light
mode and delivered checks use muted gray. Both use the same stroke and spacing.
The opening sample shows both states together.

**2026-12-20 · Android chat redesign.** The author approved applying the
HTML to Android. [ChatScreen.kt](../app/src/main/kotlin/io/github/pouriya/keryx/ChatScreen.kt)
uses the preview’s sender corners and lower-right time and receipt footer.
Text, stickers, questions, graphs, attachments, and suggestions use the
same time control. The time dialog shows a scrollable excerpt and retains
the server-saved, received, and seen times.

The message renderer uses Vazir for Persian in either interface language.
It isolates links and numbers from surrounding text, keeps punctuation
outside link taps where appropriate, and copies the original digits and
separators. The reference font sizes match the Galaxy A54’s 0.9 font-scale
setting, and Android still respects the system font scale.

On the Galaxy A54, the text and timestamp bounds for eight messages matched
to the pixel across English, Persian, light and dark. The sampled outgoing
bubble heights differed from Chromium by up to 2.2 dp because of font
metrics, and very long URLs can wrap at different points. The light checks
sampled at `#1261C5` for seen and `#556578` for delivered, with identical stroke
geometry and the same outgoing bubble fill behind both.

| Galaxy A54 redesign at 25% | English | Persian |
| --- | --- | --- |
| Light | [Chat](reference/chat-android/en-light.png) · [Times](reference/chat-android/en-light-times.png) · [Mixed text](reference/chat-android/bidi-en-light.png) · [Media](reference/chat-android/media-en-light.png) | [Chat](reference/chat-android/fa-light.png) · [Times](reference/chat-android/fa-light-times.png) · [Mixed text](reference/chat-android/bidi-fa-light.png) · [Media](reference/chat-android/media-fa-light.png) |
| Dark | [Chat](reference/chat-android/en-dark.png) · [Times](reference/chat-android/en-dark-times.png) · [Mixed text](reference/chat-android/bidi-en-dark.png) · [Media](reference/chat-android/media-en-dark.png) | [Chat](reference/chat-android/fa-dark.png) · [Times](reference/chat-android/fa-dark-times.png) · [Mixed text](reference/chat-android/bidi-fa-dark.png) · [Media](reference/chat-android/media-fa-dark.png) |

On the isolated `http://127.0.0.1:5995` server, the QA app signed in as
`qa_phone` and exchanged messages with `qa_chat_layout`. A send made while
disconnected occupied the same 56 × 68 physical-pixel receipt slot as the
server-saved and seen states. [Pending capture](reference/chat-android/en-dark-pending.png)
The phone copied and pasted Persian digits unchanged and handed the full
example URL, including its query string, to Android's link handler.
The phone sent a QA document to `qa_chat_bidi`, the peer received it, and
its time stayed below the document at the physical right in both languages.
[English attachment](reference/chat-android/attachment-en-dark.png) · [Persian attachment](reference/chat-android/attachment-fa-dark.png)
`make -C android all` passed, and the APK contains arm64-v8a and x86_64.
Chromium passed the reference checks at 320 px, 384 px, and desktop width.

**2026-12-20 · Chat typography and mixed-script names.** The author asked
to restore the previous chat text sizes and to fix reading direction in
the composer and in names. Android uses 15 sp text with a 20 sp line height
and 11 sp timestamps again. The HTML preview uses the corresponding size
at the QA phone’s 0.9 font scale.

[Bidi.kt](../app/src/main/kotlin/io/github/pouriya/keryx/Bidi.kt) applies
Vazir to Persian runs and keeps links, numbers and handles readable while
typing or editing. The editor keeps the original text for sending, saving,
copying and searching. Name labels use content direction for glyph order
and screen direction to stay beside their avatar. The conversation HTML uses
the same avatar-facing alignment.

On the Galaxy A54, a pasted Persian paragraph and a typed English paragraph
kept their reading directions and blank line. The sent message contained
the original text. The phone verified English, Persian and mixed names
beside their avatars in the conversation list and chat headers. The name
glyphs started within four physical pixels of the avatar-facing text edge
in all 16 checks.
[English list](reference/bidi-fields/list-en.png) · [Persian list](reference/bidi-fields/list-fa.png) · [English header](reference/bidi-fields/header-1-en.png) · [Persian header](reference/bidi-fields/header-1-fa.png)

[English composer](reference/bidi-fields/composer-en-light.png) · [Persian composer](reference/bidi-fields/composer-fa-dark.png)
A mixed-script name pasted into the profile editor saved and appeared in
both languages. [Profile editor](reference/bidi-fields/profile-editor-fa.png) · [English profile](reference/bidi-fields/profile-en.png) · [Persian profile](reference/bidi-fields/profile-fa.png)

`make -C android all` passed. Chromium kept the prototype’s name spacing
consistent for both UI languages and all three name directions, and its chat
layout passed the 320 px, 384 px, and desktop checks.

**2026-12-20 · Sent attachments and voice notes.** The short outgoing voice
note on the Galaxy A54 had a 58 dp playback row and a separate timestamp
footer. The gap was from those two rows. Reaction chips are measured only
when the message has reactions.

The upload queue used to remove the staged original on successful send.
Core now records that original under the confirmed attachment in the same
save as the outgoing message. The file store publishes it in the existing
ready cache for playback, opening, and export. The same path runs when
sync recovers a lost acknowledgement. Files with no staged original or
whose local copy was removed can still be fetched on demand.

The [voice-note HTML review](chat/voice.html) compares the current layout
with a 59 px proposal. The proposal keeps the circular control at 44 px,
puts the duration and message time on one line beneath the waveform, and
adds room for reactions only when the reaction checkbox is on. The
playback control simulates progress. Chromium checked English and Persian
in both themes at 320 px and desktop width.

The Galaxy A54 showed Play and the photo thumbnail immediately after
sending. After a force-stop and removal of the QA server connection, the
voice played and the full photo opened even after the original picker file
was deleted. [Offline chat](reference/voice-cache/sent-media-offline-25.png) ·
[Offline photo](reference/voice-cache/sent-image-offline-25.png)
The core gate passed with 214 tests, including lost-acknowledgement recovery
and re-download after local cache eviction. The agent gate passed 87 tests.

The author approved the compact voice layout. The
[attachment controls](../app/src/main/kotlin/io/github/pouriya/keryx/Attachments.kt)
use the approved 44 dp control, waveform, and shared duration and timestamp
row. The [chat bubble](../app/src/main/kotlin/io/github/pouriya/keryx/ChatScreen.kt)
keeps the time and delivery marks at the physical right. Incoming voice notes
still offer Download until their local copy is ready.

The Galaxy A54 matched the 59 dp height for sent and received notes,
kept their physical sides when switching languages, and showed the brighter
seen checks in both themes. Playback, seeking, pause, timestamp details,
incoming download and the reaction row all passed on the phone.
[English light](reference/voice-cache/compact-en-light-25.png) ·
[English dark](reference/voice-cache/compact-en-dark-25.png) ·
[Persian light](reference/voice-cache/compact-fa-light-25.png) ·
[Persian dark](reference/voice-cache/compact-fa-dark-25.png) ·
[Reaction and received playback](reference/voice-cache/compact-reaction-25.png)
The Galaxy A54 QA APK, Kotlin lint and Android lint passed. The full two-ABI
Android build stopped when the build disk filled.

### Reaction layout review

**2026-12-20.** The author wants reaction chips to straddle the lower edge
of the bubble, starting at the physical left. Each message supports five
distinct reactions in one row. Adding and removing reactions keeps all
bubble sizes, timestamps and gaps in place.

The [HTML review](chat/reactions.html) shows text and voice together. Use
the 0–5 controls to compare the same chat with different reaction counts.
The proposal uses a 264 px minimum bubble width at phone size and 26 px
chips. The author moved 60% of each chip inside the bubble, leaving 40%
outside. Reactions show as plain 15.6 px emoji, with counts from 2 through +99
at the lower right. The gap is 14.4 px, with 4 px between the reaction area
and the next bubble. The author moved the time and checks into a reserved
bottom-right corner and kept all five reactions to their left.
Chromium verified unchanged bubble, timestamp and playback bounds for every
count at 320 px, 384 px and desktop width in English and Persian in both
themes. Android uses the same fixed reaction area and refuses a sixth
distinct reaction from the picker.

**Priority bug found in the phone test.** Reopening the QA conversation
after the high-count reaction test showed an empty chat. The phone archive
still held all three texts and the voice note. Its newest 50 rows held 49
reactions and a commit, with the newest text on page three. The reaction
preview can render from those recent rows, while the chat's pagination
currently requires a visible bubble before requesting another page. The
phone and its archive were left in place for investigation.

**Fixed on Android.** Every completed archive page now wakes the chat and
search paging logic even if the page added no visible bubble. On the
Galaxy A54, the same archive reopened across two reaction-only pages and
displayed all three texts and the playable voice note. A second chat with
55 delete records reopened to its older text and sticker. The test kept the
existing phone archive. Android assembly, Kotlin lint, and Android lint passed.
[Restored chat](reference/reactions-qa/pagination-original-restored-25.png) ·
[Text and sticker behind deletes](reference/reactions-qa/pagination-after-deletes-25.png)

The Galaxy A54 also checked the multiline message with zero, one, and five
reactions. The text, time, and pixels outside the reaction area stayed
fixed. The Android picker refused a sixth distinct reaction. The final
build has no selection dots, and the `+99` badge sat about 1 dp to the right
of its emoji. Assembly, Kotlin lint, and Android lint passed for the QA APK.
[English light](reference/reactions-qa/plain-reactions-en-light-25.png) ·
[English dark](reference/reactions-qa/plain-reactions-en-dark-25.png) ·
[Persian light](reference/reactions-qa/plain-reactions-fa-light-25.png) ·
[Persian dark](reference/reactions-qa/plain-reactions-fa-dark-25.png)

**Timestamp spacing.** The author chose to put the time and marks on the
last line of a message, caption, or voice duration when there is room at
the physical right. A full line keeps a compact footer. Standalone photos
and stickers keep their corner layout. The author also chose 20% larger
reaction emoji, with the same reaction slots and count placement.

The Galaxy A54 verified the shared line for short text, a photo caption,
and a voice duration. A full-width line used the compact footer in English
light and Persian dark. Chromium verified the larger emoji and stable
reaction slots in both languages and themes. Android assembly, Kotlin lint,
and Android lint passed for the QA APK.
[English light](reference/reactions-qa/inline-timestamp-en-light-25.png) ·
[Persian dark](reference/reactions-qa/inline-timestamp-fa-dark-25.png) ·
[Photo caption](reference/reactions-qa/inline-timestamp-caption-25.png)

## Conversations

**2026-12-19.** The author wants the server name and folder tabs at the top,
with a bottom navigation bar in place of the hamburger. The phone review
needs an empty list and a scrollable list with direct chats, groups, channels
and agent conversations.

The current [Conversations screen](../app/src/main/kotlin/io/github/pouriya/keryx/Chats.kt)
keeps the title and folders above the scrolling list. The hamburger opens
Profile. Search and New sit beside the server name. All stays at the start
of the folder row while named folders scroll. Search, folder selection and
the pending invitations use the same screen.

Telegram's Android redesign uses its bottom bar for quick access to primary
destinations. Android's guidance puts related content in tabs under the app
bar and recommends a bottom bar for three to five primary destinations.
[Telegram's Android redesign](https://telegram.org/blog/crafting-android-design-and-more) ·
[Android tabs](https://developer.android.com/develop/ui/compose/components/tabs) ·
[Android navigation bar](https://developer.android.com/develop/ui/compose/components/navigation-bar).

The author chose **Chats, People, Calls, Profile and Settings** for the
bottom bar. The server name and Search move out with the list while the
folder tabs stay visible. The plus beside Search opens **New group** and
**New channel** in a centered dialog at 80% of the screen width. Profile
shows identity. Settings holds
preferences, devices, accounts, agents and Log out. All keeps Saved messages
on a fresh account, and empty folders show the empty state. The Conversations
accounts use a fresh isolated QA server, leaving the earlier setup server available.

### Conversations redesign to do

- Restore group and channel names on the list after sign-in on a new device.
  The Galaxy A54 showed both agent names and all direct account names, but
  all six groups and four channels from the QA seed had blank names. Opening
  a blank channel left its name blank. Verify the names after first sync and
  after an offline restart.
- Restore group and channel avatars. The affected rows showed blank circles.
  Verify a chat with an uploaded photo, a chat without one and a row whose
  metadata is still loading. Android currently derives initials from the same
  missing name. The author chose initials when there is no uploaded photo.

**Sorting check.** The current order follows the existing rule of pinned chats
first and newest activity next. In the populated fixture, all four channels
had newer activity than the nine unread direct chats. The unread count does
not affect position. Keep the existing order in the preview.

**QA and HTML review.** The QA app on the Galaxy A54 can switch between
`qa_empty` and `qa_chats` through Profile → Accounts. Both are on the
loopback server at `http://127.0.0.1:5993` over USB. The fresh account shows
Saved messages. The populated account holds 16 direct chats, six groups,
four channels and two provisioned agent chats, plus Saved messages. Its
Empty folder showed “No chats.” Switching between both accounts passed on the
phone, which was left on the populated list for review.
[Fresh account](reference/conversations-qa/fresh-en-dark.png) ·
[Populated list](reference/conversations-qa/populated-en-dark.png) ·
[Scrolled list](reference/conversations-qa/scrolled-en-dark.png) ·
[Empty folder](reference/conversations-qa/empty-folder-en-dark.png).

The [HTML review](conversations/index.html) includes the observed Android
layout and the redesign. Use the List selector for the fresh account, an
empty folder or the populated list. Chromium checked both layouts in
English and Persian and both themes, including search, the plus menu and
the header and folder positions while scrolling. At 320 CSS pixels wide,
the Persian destination labels and plus menu fit. The proposal shows the
expected group and channel names and initials for review.
[English light](reference/conversations-qa/preview-en-light.png) ·
[Persian dark](reference/conversations-qa/preview-fa-dark.png).

**2026-12-19.** The author asked for both navigation bars to curve at both
ends and for “No chats” to be centered. The HTML now uses an inset, rounded
folder strip and a floating, rounded bottom bar. The latter follows the
floating placement of [Telegram for Android's bottom bar](https://9to5google.com/2026/02/07/telegram-for-android-redesign-goes-all-in-on-liquid-glass-rolling-out-now/)
and uses the five approved Keryx destinations. The empty message is centered
between the folder strip and the bottom bar. Chromium verified centering,
scrolling and the plus menu in English and Persian in both themes.
[English empty](reference/conversations-qa/preview-empty-en-light.png) ·
[Persian empty](reference/conversations-qa/preview-empty-fa-dark.png).

**2026-12-19.** The author moved the plus back beside Search and requested a
centered, wider window. Chromium verified that the dialog is 80% of the phone
width and centered in both languages and both themes. The close button,
outside tap and Escape dismiss it and return focus to the plus.
[English dialog](reference/conversations-qa/preview-create-en-light.png) ·
[Persian dialog](reference/conversations-qa/preview-create-fa-dark.png).

**2026-12-19.** The author chose icons only for the bottom bar, with the
account photo for Profile. The HTML retains localized screen-reader names
for all five controls. Chromium verified both languages and both themes,
including 44 CSS pixel touch targets at a width of 320 CSS pixels.

The preview's [sample photo](conversations/profile-photo.webp) was made with
the built-in image generator using this prompt.

> Square sample profile photo for the Keryx Conversations preview. Natural,
> close-up headshot of a fictional adult against a plain warm sand-colored
> wall, with soft daylight and a relaxed expression. Center the face and keep
> it large enough to read in a 30-pixel circular crop. No text, logo, or border.

**2026-12-19.** The author fixed the profile photo at the far right in both
languages. Chromium verified that position in both themes. The preview
still follows each language's reading direction for the other four icons.
Suggested order, left to right in both languages: Chats, People, Calls,
Settings, Profile. This keeps People next to Chats and Settings next to
Profile. An alternative is to mirror just the three communication icons
in Persian while keeping Settings and Profile on the right. The author
will choose the order for the other icons.

**2026-12-19.** The author asked to include unread numbers, mentions, and the
edge hint on the rounded folder strip. The HTML adds sample unread and mention
states. The count is the number of unread chats in the folder, with `@` in
the same badge when there is a mention. The blue dot indicates an unread folder
outside the visible strip; the start and end follow English and Persian layout.
Chromium verified both scrolling directions, the fixed All tab, and the empty
state in both themes.
[Scrolled English folders](reference/conversations-qa/preview-folders-scrolled-en-light.png) ·
[Persian folders](reference/conversations-qa/preview-fa-dark.png).

**2026-12-19.** The folder strip gives each edge hint its own space. It hides
an unread badge if any part is clipped while leaving the folder name visible
where it fits. Selecting a folder brings the entire tab into view. Chromium
verified those behaviors in English and Persian in both themes.

**2026-12-19.** The HTML uses a rounded loudspeaker beside channel names and
in the New channel action. The agent chip now sits beside the name, so the
agent avatar has no overlaid badge. Chromium checked placement and the
loudspeaker in English and Persian in both themes.
[English light](reference/conversations-qa/preview-en-light.png) ·
[Persian dark](reference/conversations-qa/preview-fa-dark.png).

### Native Conversations implementation

**2026-12-19.** The author approved applying the HTML on Android. Compose
now draws the sticky rounded folder strip, floating icon dock, centered
empty state and 80% creation dialog. Profile shows identity, while Settings
opens the existing preferences, devices, accounts, agents, pending actions
and logout. People shows known conversation contacts. Calls currently shows
chats whose current preview is a call. Profile stays at the right in both
layouts and the remaining icons follow the reviewed order. Conversation
sorting and pins are unchanged. Channel rows and the creation dialog use the
rounded loudspeaker. Agent rows draw the chip beside the name. Group and
channel rows use the uploaded photo or up to two initials when the name is
available. While profile metadata is unavailable they show a localized type
and its glyph.

The Android APK build, Kotlin style check, and Android lint passed. The
isolated APK installed over `io.github.pouriya.keryx.welcomeqa` on the
Galaxy A54. The live test used the restored populated account and empty
folder on port 5993 and the fresh account on the same server. Account
switching and the Settings split passed. The registration-closed setup
server on port 5992 was retained with its existing data.

At 1080 × 2340, the Chromium comparison used the phone's 2.8125 pixel ratio
and system-bar insets. The first run exposed a centered-dialog offset.
After the correction, the English light dialog's interior edges were
within one physical pixel of the HTML on each measured side, and the folder
rail's background edges and dock border were within two pixels vertically.
The final build passed on the phone in English light, English dark, Persian
light and Persian dark. Checks covered the Profile position, agent icon,
centered empty folder, creation dialog, sticky tabs and fixed dock. The
screenshots still differ in live fixture content, native text rasterization,
shadows and system chrome. Each pair shows Chromium on the left and the
phone on the right.
[English light](reference/conversations-qa/compare-list-en-light.png) ·
[English dark](reference/conversations-qa/compare-list-en-dark.png) ·
[Persian light](reference/conversations-qa/compare-list-fa-light.png) ·
[Persian dark](reference/conversations-qa/compare-list-fa-dark.png) ·
[Empty folder](reference/conversations-qa/native-empty-fa-dark.png) ·
[Create dialog](reference/conversations-qa/native-create-en-light.png).

The previous room metadata issue also reproduced in the older restored
Android fixture. An independent QA client received all ten room profiles
after a full sync. The Android list shows the type fallback where the
restored phone has yet to receive a usable profile. Keep the offline
restart and uploaded room-photo checks open for this fixture.

The phone also showed one-character and 64-character room names created
on the device, with ellipsis for the long name in both languages and both
names retained across restart. The 320 dp test passed and the phone's
display size was restored.
[Short and long names in English](reference/conversations-qa/native-names-en-dark.png) ·
[Short and long names in Persian](reference/conversations-qa/native-names-fa-dark.png).

### Compact Conversations controls

**2026-12-19.** The author removed the heading and close button from the
centered plus dialog. It shows New group and New channel, and tapping
anywhere else dismisses it. After reducing both rails by 25% from 39.5 dp, the author increased
both by 20%, to 35.55 dp in Android and the same number of CSS pixels in
the preview. The author then chose a half-width dock, centered horizontally
and centered at 85% of the screen height, in the ninth of ten equal bands.
Empty-state centering and scroll clearance follow the dock position.

The author approved the half-width placement and asked for a further 20%
increase to the dock and its icons. The dock is now 42.66 dp tall, the
glyphs are 21.6 dp and the profile photo is 26.4 dp. The folder strip is
35.55 dp tall. The author then widened the dock to 60% of the screen.

The final APK passed Android lint and Kotlin style checks. Chromium passed
at 320 and 384 CSS pixels in both languages and themes. On the Galaxy A54,
the final layout passed in all four combinations, including outside-tap
dismissal and the centered empty folder. The dock measured 648 × 120
physical pixels in both Chromium and Android, centered at (540, 1989)
on the 1080 × 2340 screen. The resized pairs show the HTML on the left
and the native QA build on the right.
[English light](reference/conversations-qa/compact-compare-en-light.png) ·
[English dark](reference/conversations-qa/compact-compare-en-dark.png) ·
[Persian light](reference/conversations-qa/compact-compare-fa-light.png) ·
[Persian dark](reference/conversations-qa/compact-compare-fa-dark.png) ·
[Options-only menu](reference/conversations-qa/compact-create-fa-dark.png).

### Persistent Conversations dock

**2026-12-19.** The author asked to keep the dock visible while switching
among all five destinations. Profile and Settings now use the same dock
as Chats, People and Calls, with the active icon highlighted at every
destination. The dock holds its position and returning to Chats restores
the list's scroll position. The preview now lets the reviewer switch
destinations too. Chromium verified direct switches, dock bounds and
selection in both languages and themes at 320 and 384 CSS pixels.

After the laptop restarted, the Android build, Kotlin style check and
Android lint passed again. The Galaxy A54 passed direct switching among
all five destinations in English and Persian, light and dark, with matching
dock bounds and the correct selected tab. The populated cached account
also kept its scroll position across the switch. The dock exposes one
accessible Profile tab whether the avatar uses a photo or initials. The
separate loopback fixture on port 5994 handled the language and theme
checks after the earlier temporary server stopped.
[Populated account, English dark](reference/conversations-qa/persistent-dock-en-dark.png) ·
[Fresh account, Persian dark](reference/conversations-qa/persistent-dock-fa-dark.png).

### People search and address-book icon

**2026-12-19.** The author asked to see a People icon distinct from the group
glyph, then chose the rounded address book with two binding tabs and one
person for Android. The [HTML preview](conversations/index.html) uses the
same icon. The group glyph stays on group conversations and group creation.

People opens account search. An empty query shows a scrollable list of
direct-chat partners, including agents, sorted by the latest message.
Typing searches the existing account directory, and clearing the query
restores the recent list. This view uses the chat list and the existing
account search endpoint. The server has no separate contacts store or API.

The Android list uses the same message previews as Chats. Some messages
in the populated QA account could not be opened on the phone. A live row
previously showed its delivery checkmark beside a blank preview in that case.
It now shows the existing localized “Can’t open message” preview when
the message has a reported problem and no preview text.

The five affected messages were sent from the QA account's desktop
device during the first key period of five newly created direct chats.
In each chat, the Galaxy A54 joined in the next key period after the
message was already saved. The phone already had a registered device
on the account. Its local archive recorded `missing_key` for the earlier
messages. The server's QA records contain wrapped history entries for
the account for those messages. A new send from the phone in an affected
chat displayed normally and reached the server as an encrypted row. A
new encrypted message from another QA account opened on the phone and
showed its text in People. History access on the already enrolled phone
still needs investigation.

Chromium verified recency, scrolling, query clearing and the fresh
account state in English and Persian, light and dark, at 320 and 384 CSS
pixels. On the Galaxy A54, the People tab showed the 12 seeded
direct-chat partners in order, scrolled to the oldest partner, filtered
existing partners, found an account with no chat and restored the list
on clear in both languages and themes. The unreadable preview appeared
in Persian after restarting the QA app. Existing cached labels kept
their previous language during a live switch.
[Android People, English light](reference/conversations-qa/people-recent-en-light.png) ·
[Android People, Persian dark](reference/conversations-qa/people-recent-fa-dark.png).

## Completed review · Log in and Sign up

**2026-12-19.** The author approved the setup changes for commit.

**2026-12-19.** The author chose **ثبت نام در این سرور مجاز نیست** for the
Persian registration-closed message in the [HTML](login/index.html) and Android.
Chromium verified it in both themes. The updated QA build on the Galaxy A54
showed it after tapping Sign up against the isolated closed server and was
left on that screen for review. [Phone and HTML comparison](reference/setup-review/compare-registration-message-fa-light.png).

**2026-12-19.** The author corrected the Persian server label to **لینک سرور**.
The [HTML](login/index.html) and Android form use it in the field and the
validation message. The English label is **Server link**.

Installed the signed QA build on the Galaxy A54. Log in and Sign up with
CAPTCHA passed in English and Persian in both themes. Refresh replaced the
CAPTCHA image. The closed-registration server kept Log in visible and showed
the message. Submitting the blank Persian form showed the corrected server
label in the validation message. The outlined Sign up touch target ended
45 physical pixels above the navigation bar, and the press highlight stayed
inside the outline.
Android Kotlin lint and Android lint passed for the QA build. The phone was
left on blank Persian light Log in for review.

Adjusted the HTML heading and fields to match the phone. The field edges
are within one pixel at 25% scale and the two Log in button outlines align
vertically. The comparisons show Android on the left and HTML on the right.
[English light Log in](reference/setup-review/compare-placeholders-login-en-light.png) ·
[Persian dark Log in](reference/setup-review/compare-placeholders-login-fa-dark.png) ·
[Persian dark Sign up](reference/setup-review/compare-placeholders-signup-fa-dark.png).
[Sign up idle and pressed](reference/setup-review/compare-outlined-signup-press-en-light.png).

**2026-12-08.** The author approved the HTML layout for Android.

The [setup preview](login/index.html)
puts the visible field labels inside the inputs, including the CAPTCHA
code, in English and Persian. Each field retains an accessible label.
On Log in, the Sign up action matches the blue button's width, height,
and rounded corners, with a blue outline and the screen color inside.
Chromium verified the placeholders and outline in both languages and
themes, including CAPTCHA and closed registration.

**2026-12-08.** The author approved the setup design for Android and
removed “I have a setup link” from these two states. The [updated HTML](login/index.html)
and [Android form](../app/src/main/kotlin/io/github/pouriya/keryx/Setup.kt#L135)
use a start-aligned title, no logo, and the bundled Vazir family for Persian.
New setup starts with a blank server address. Reauthentication for an
existing account still uses that account's server. The separate
setup-link form is retained in Android. CAPTCHA and closed-registration
messages follow the current server configuration.

`make -C android all` passed, and the signed APK contains the bundled
Vazir font and both native ABIs. Installed the updated Keryx Welcome QA
build in place on the Galaxy A54. The four blank Log in variants opened
with empty fields and the expected heading direction. The phone was left
on English light Log in. Chromium passed Standard, CAPTCHA and closed
registration in English and Persian in both themes.

The phone and HTML captures below place Android on the left at 25% scale.
Field tops differ by at most 3 physical pixels in English and 7 in Persian.
The primary button top differs by 1 pixel in each theme and language.
[English light](reference/setup-review/compare-installed-login-en-light.png) ·
[Persian dark](reference/setup-review/compare-installed-login-fa-dark.png) ·
[English dark phone](reference/setup-review/installed-login-en-dark.png) ·
[Persian light phone](reference/setup-review/installed-login-fa-light.png).

**Sign up press check, 2026-12-08.** On the Galaxy A54 in English light
mode with three-button navigation, the gray press highlight on the
secondary Sign up action ended 45 physical pixels (16 dp) above the
navigation bar. The blue Sign up button's highlight ended 140 physical
pixels above the navigation bar with the keyboard hidden and 140 above
the keyboard with it visible. The navigation bar's pixels stayed the
same in the held frames. The gray highlight covers the full width of
the text action and has square corners. The phone was returned to blank
Log in. Each comparison shows idle on the left and held on the right.
[Secondary action](reference/setup-review/compare-signup-switch-press.png) ·
[Blue button](reference/setup-review/compare-signup-primary-press.png) ·
[Keyboard open](reference/setup-review/compare-signup-keyboard-press.png).

**2026-12-08.** The author's [setup HTML proposal](login/index.html)
removes the logo and starts with an empty server address on **Log in**
and **Sign up**. Both titles align with the fields on the left in English
and on the right in Persian. The author limited the preview to the two
states of this screen.

The Galaxy A54's isolated QA app confirmed the centered title, logo and
prefilled address on the current form. The comparisons show current Android
on the left and the HTML proposal on the right, both at 25% scale.
[English light](reference/setup-review/login-en-light.png) ·
[Persian dark](reference/setup-review/login-fa-dark.png) ·
[Sign up proposal](reference/setup-review/signup-en-light.png).
Sign up can be opened locally in the preview. On the phone, it depends on
the server's registration settings. The **Server** selector above the
preview lets the reviewer choose **Standard**, **CAPTCHA required**, or
**Registration closed**. CAPTCHA adds the picture, refresh control and code
field to the same form. In the closed state, tapping **Sign up** shows the
existing message above **Log in** and keeps the login form open. Preview
CAPTCHA refresh alternates two local challenge images from the dev server
and clears the code field. The preview keeps the server field blank on
initial load and runs offline.

The Galaxy A54 used two isolated, loopback-only dev instances over USB.
Port `5991` allowed registration and required CAPTCHA. Port `5992`
disabled registration. On the phone, the challenge appeared on Log in
and Sign up, Refresh drew a different image, and tapping Sign up on the
closed server showed the message above Log in. Captured English light and
Persian dark. Chromium verified all three server states in both languages
and themes, along with refresh, blank-code feedback and narrow layout.
[CAPTCHA comparison](reference/setup-review/compare-captcha-signup-en-light.png) ·
[Closed-registration comparison](reference/setup-review/compare-registration-closed-fa-dark.png).

### Login baseline

**2026-12-06.** Welcome was committed as `4eb25c0`. The Galaxy A54 is
open on the **Log in** screen in the isolated QA app.
The first HTML baseline reproduced the current
[Android form](../app/src/main/kotlin/io/github/pouriya/keryx/Setup.kt#L135).
The Welcome preview's **Connect to a server** opens it and preserves the
language and theme. The original preview included local login, open signup and
setup-link form states, with a working password display switch and
empty-field feedback.

The [phone references](reference/login-qa) include the blank login and
setup-link forms in both languages and both themes. In all eight Chromium
captures, the field tops matched the phone at its native resolution and the
primary button aligned within two pixels. The
[English light](reference/login-qa/compare-login-en-light.png) and
[Persian dark](reference/login-qa/compare-login-fa-dark.png) comparisons
show the phone on the left and HTML on the right, each at 25% scale.
Persian uses Vazir in the HTML, so glyphs differ from the stock Android
baseline. Authentication and CAPTCHA are server-driven branches for later
review.

## Completed review · Keryx logo

**2026-12-06.** The author approved the rounded renders shown in chat.
The [logo review](welcome/brand/index.html) loads the four original
transparent 1254 px PNGs from [root assets](../../assets), committed in
`d6aeb97` together with exact resizes at 128, 256, 512 and 1024 px.
Android packages the rounded tiles and the standalone wings from those
files. The source renders have small differences in feather spacing.

The author asked for larger artwork and lower placement. The opening
wing and vault share a horizontal center and account for their images'
transparent margins. The vault's visible height targets 60% of the
available page area. The wing targets 68%, and its center is 20% farther
down the page than the vault's. The English encryption paragraph ends
after explaining who can decrypt and read messages. The mobile chat
preview has a fixed frame and space for three caption lines, so its
position and size hold through language changes. Every page centers
its copy vertically between the artwork and the indicators.

The alternate theme label stays on the left and the alternate language
label stays on the right. The Latin labels use semibold Roboto and the
Persian theme labels use semibold Vazir. In dark mode, links and text
actions use the button blue `#4576C4`.

The restarted Galaxy A54 QA build passed all 12 Welcome states. The
captions were centered, the top controls held their positions and the
full chat fit in the same frame in both languages and both themes.
[Opening and encryption](reference/welcome-qa/rounded-layout-en-light.png) ·
[AI chat in both languages](reference/welcome-qa/rounded-chat-stable-light.png).
Chromium verified the same layout through the short landscape and desktop
sizes. The full Android build and lint checks passed.

## Resume here · Android Welcome

The author approved implementing the first three pages in Android.
[Welcome.kt](../app/src/main/kotlin/io/github/pouriya/keryx/Welcome.kt)
implements the approved layout in Compose with a swipeable pager, page
dots, native status and navigation bars, and the existing account setup
action. Light and Dark sit opposite EN and FA in the top row. The session
retains the page and theme during account setup. Android uses the approved
vault, avatar, and four sample chart images, and bundles the same Vazir
font as the HTML. The desktop size belongs to the HTML review.

The 34 localized strings and all six images match the HTML sources.
The [signed debug APK](../app/build/outputs/apk/debug/app-debug.apk) includes
both native ABIs and the bundled Vazir font.

The [Welcome HTML](welcome/index.html) opens on page one in light mode.
Tap a page dot or swipe between Opening, Encryption, and AI chat. The
Light and Dark buttons switch the theme across all three pages, and EN
and FA switch the language. The three positions sit just above Connect.
They stay anchored as the active blue line follows the swipe. The mobile
pages fit vertically with no scrolling.
The installed Welcome is still available in the
[comparison view](welcome/index.html?compare=1).

On page three, the approved [introduction](#page-3-introductory-copy) sits
below the **Sales agent** conversation and uses the opening sentence's gray
type. Only “agents” and “skills” in English and the Latin “Agent” and “Skill”
in Persian are bold and blue. The Mobile preview uses the existing
384 px phone frame. The [Desktop preview](welcome/index.html?page=3&size=desktop)
shows the same chat at up to 480 px for later use. Both sizes have a visible
outline around the chat in light and dark. The author asked for Keryx's own
chat layout, a sales-themed avatar, and outgoing messages on the right and
incoming messages on the left in both languages. In light mode the sample
and Android chat use white incoming bubbles with a `#C5D4E8` outline on the
`#EEEFF2` canvas. The header, avatar badge,
bubbles, timestamps, delivery marks,
and composer follow [ChatScreen.kt](../app/src/main/kotlin/io/github/pouriya/keryx/ChatScreen.kt)
and the [saved Android chat reference](../../tmp/design/attachments-v2/assets/current-android.png).
The chart uses the Android client's [core graph renderer](../../core/src/graph.rs)
with sample counts of 12, 16, 13, 19, 17, 24 and 21 from Saturday to Friday.
The [bilingual conversation](#page-3-draft) keeps the 10:01 chart, the two
activities grouped into a single preview bubble, and the 13:02 reminder.
The activity bubble uses Keryx's lightning badge and static count footer.
Timestamps sit at the trailing edge of each bubble, right in English and
left in Persian. They align with the message's last line when they share it
and sit just below the content when they need a separate line.

Chromium verified both swipe directions and the caption's colors and weights
in English and Persian in light and dark. All three pages fit with no
vertical scrolling at 384 × 832, 320 × 568, 280 × 480 and 740 × 320.

**2026-12-06 — Galaxy A54 review.** An isolated APK verified all three pages
in both languages and themes. During the swipe, the active line moved toward
the next position while its vertical position and the Connect button held
steady. A vertical swipe on the Persian AI page caused no movement.
Connect and Back kept page three and its theme. The final phone captures
verified the gray caption and blue terms in both languages and themes.
The [phone and HTML comparisons](reference/welcome-qa) show Android on the
left and HTML on the right, each at 25% of the original size. The Connect
button aligns across all 12 captures. The encryption block and some
chat text wrapping and spacing still differ. The incoming bubble outline
was checked in the Welcome chat example.

## Page 2 approved

**2026-12-05.** The author approved the [encryption and security page](welcome/index.html?page=2)
after changing «رمزگذاری» to «رمزنگاری» in the Persian body. The page pairs the
approved [English and Persian copy](#page-2-copy)
with the author's **A. Front-facing** selection from the
[vault comparison](welcome/encryption-art/index.html#vault-variants). The
vault uses the same 152 × 152 CSS pixel canvas as the opening logo. The page
puts the encryption explanation and open-source statement under the title,
followed by the second position marker. It shares the opening's language
controls and server action.

Chromium verified both languages in light and dark at 320 px and 1240 px,
including Vazir, direction-aware swipes, and the login reference.

- [Original PNG](welcome/encryption-art/front-facing/quantum-vault-original.png)
  preserves the 1254 × 1254 source byte for byte.
- [Android drawable](../app/src/main/res/drawable-nodpi/welcome_quantum_vault.webp)
  is the same 456 × 456 lossless WebP used in the approved 152 CSS pixel preview.
- Web and desktop exports use the original square framing and transparency.
  [152 px](welcome/encryption-art/front-facing/quantum-vault-152.webp) ·
  [304 px](welcome/encryption-art/front-facing/quantum-vault-304.webp) ·
  [608 px](welcome/encryption-art/front-facing/quantum-vault-608.webp).

The installed Welcome stays available for comparison alongside the proposed
pages. The device comparison for the redesigned onboarding follows Android
implementation. The post-quantum upgrade is planned, and the approved
page-two wording is launch copy for that upgrade.

## 01 · Welcome

**2026-12-05 — Opening page approved.** The author chose
“Secure messaging with AI integration” and requested a composition
inspired by Telegram Android's opening. The [opening review](welcome/index.html?page=1)
places the approved Keryx wing in a larger tile above the name, the chosen
sentence on one line, and the three-position indicator above the server action.
EN, FA, and the theme selector update the proposed and current previews
together. The author chose “کِریکس” and
“پیام‌رسانیِ امن با یکپارچگیِ هوش‌مصنوعی” for Persian.
Chromium verified the layout and login preview in both languages and
themes. The author approved the opening and asked to move on to page 2.

| Page | Author's direction |
|---|---|
| 1 · Opening | Approved HTML layout and wording |
| 2 · Encryption and security | [HTML layout](welcome/index.html?page=2), English and Persian copy, and front-facing vault approved |
| 3 · AI in a chat | Sales agent, fixed sender sides, daily-sales chart, two activities, and three-hour reminder. [Mobile HTML](welcome/index.html?page=3) and [desktop preview](welcome/index.html?page=3&size=desktop) ready for review |
| 4 · Calls | Show call features |
| 5 · Channels and groups | Show channels and groups |

Carry the existing open-source and direct-chat points into the later page
reviews. The agent already has graph messages and one-time schedules.
[Graph messages](../../agent/AGENTS.md#graph-messages) · [Schedules](../../agent/AGENTS.md#schedules)

### Page 3 introductory copy

The author asked for a short sentence above a smaller chat preview.

**English, approved**

Set up one or more Keryx agents and give them skills to help you in chats.

**فارسی، متنِ نویسنده**

پس از راه‌اندازیِ یک یا چند عاملِ کِریکس (Agent) و ایجاد مهارت‌های (Skill) مورد نیازتان، آن‌ها در گفتگوها به شما کمک چشمگیری خواهند کرد.

### Page 3 draft

The author chose the daily-sales topic, asked for a direct chart request,
and supplied the English reminder request below. The author also asked for
two agent activities with one visible and a reply the next minute. Use
Android's collapsed activity card with the latest step and a count of two.
The author asked for the activity badge and a static collapsed preview.
The visible step shows database retrieval. The first step in the example
is “Connecting to the sales database” / «در حال اتصال به پایگاه دادهٔ فروش».
The bar chart appears inside the agent's 10:01 reply. The author approved
this dialogue for the HTML preview and named the agent **Sales agent**.

**English**

| Time | Sender | Message |
|---|---|---|
| 10:00 | You | Chart our daily sales this week. |
| 10:00 | Sales agent | *Fetching this week’s sales from the database* · 2 activities ▾ |
| 10:01 | Sales agent | *Bar chart titled “Daily sales this week”* |
| 10:02 | You | Remind me in three hours to review this chart again |
| 10:02 | Sales agent | Sure. I’ll remind you at 13:02. |
| 13:02 | Sales agent | Time to review this week’s sales chart. |

**فارسی**

| زمان | فرستنده | پیام |
|---|---|---|
| ۱۰:۰۰ | شما | فروش روزانهٔ این هفته رو توی نمودار نشون بده. |
| ۱۰:۰۰ | Sales agent | *در حال دریافت داده‌های فروش این هفته از پایگاه داده* · ۲ فعالیت ▾ |
| ۱۰:۰۱ | Sales agent | *نمودار میله‌ای با عنوان «فروش روزانهٔ این هفته»* |
| ۱۰:۰۲ | شما | سه ساعت دیگه یادم بنداز دوباره این نمودار رو بررسی کنم. |
| ۱۰:۰۲ | Sales agent | حتماً. ساعت ۱۳:۰۲ بهت یادآوری می‌کنم. |
| ۱۳:۰۲ | Sales agent | وقتشه نمودار فروش این هفته رو بررسی کنی. |

#### Sales agent avatar

The author chose a non-human avatar related to sales. The
[176 × 176 WebP avatar](welcome/ai-chat/sales-agent.webp) shows a rising
sales chart in Keryx blue. It was generated with the built-in image tool
and displays at 44 px.

> Create one square non-human avatar for the Sales agent account in the Keryx messenger. The subject is a bold, immediately readable rising sales chart: three simple rounded vertical bars increasing left to right with a single short upward arrow over them. Use a restrained matte dimensional style, front-facing and geometric, with ample negative space. Use only Keryx colors: deep tide blue #2A436B for the square backdrop, saturated blue #4576C4 and pale blue #D6E2F4 for the bars, and white #FFFFFF for the clear arrow. The avatar will be clipped into a circle and displayed at 44 pixels, so place the entire graphic centrally within the middle 65% of the square and make the strokes thick and silhouettes crisp. Fill the full square with the plain tide-blue background. The visual should read as a sales dashboard symbol, with no person, face, robot, letters, currency symbols, numbers, watermark, extra decoration, or drawn circular border.

### Page 2 copy

**Approved 2026-12-05.**

**English**

**End-to-end encryption for the quantum era**

Before sending a message, your device encrypts it in a way that only devices
belonging to members of that chat can decrypt and read it. That protection is
designed to resist attacks from quantum computers.

The Keryx server, agent, and clients are open source.

**Persian**

**رمزنگاریِ انتهابه‌انتها برای عصر کوانتوم**

دستگاه شما پیش از ارسال، پیام‌ها را به شکلی رمزنگاری می‌کند که فقط دستگاه‌های اعضای همان گفت‌وگو بتوانند آن‌ها را رمزگشایی کنند و بخوانند.

سرور، عاملِ هوش‌مصنوعی (Agent) و برنامه‌های کِریکس (Clients) متن‌بازند.

**2026-12-05 — Telegram Android reference.** The author rejected the two
new directions and asked to look at Telegram's Welcome. A large animated
mark is the focal point, with the name and a short message directly under
it. The artwork and message change across six swipeable pages. The
**Start Messaging** button sits below the introduction and opens sign-in
from the first page. [Telegram Android source](https://github.com/TelegramMessenger/Telegram-Android/blob/master/TMessagesProj/src/main/java/org/telegram/ui/IntroActivity.java)

**2026-12-05 — Three Welcome views reviewed.** The author asked to
see both new directions with the current screen in the same HTML. Open
[Welcome comparison](welcome/index.html). EN and FA on any phone update
all three, and the theme selector updates them together.

1. **Feature grid** gives secure messaging and built-in AI the most space.
   Direct chats, groups, channels, and calls appear in a two-column grid.
2. **Product preview** shows the same copy with an example of talking to an
   AI agent in a Keryx chat. The four capabilities sit below the example.
3. **Current Welcome** reproduces the installed screen and links to the
   matching Galaxy A54 capture.

Both drafts keep open source, privacy and end-to-end encryption visible,
and use Vazir for Persian. Chromium verified all three in EN and FA in
both themes, including the language controls and captured login previews.
Android implementation and on-device comparison follow approval.

**2026-12-05 — Welcome priorities.** The author identified security and
easy-to-use, built-in AI integration as Keryx's main strengths. Give both
prominence in the next draft and carry forward the full content below.

**2026-12-05 — Research for the next draft.** The author rejected the shorter
draft and asked to preserve the full Welcome content. The existing screen
introduces keryx as an open-source, private and secure messenger with
end-to-end encryption, direct chats, groups, channels, calls and AI
integration. It also shows the wing, English and Persian controls, and
**Connect to a server**. Persian uses Vazir in the redesign, with both light
and dark layouts.

The Galaxy A54 references show a single muted paragraph carrying all that
meaning. Each language wraps the list differently. The space between the
paragraph and the action gives room to improve the reading order. [Phone references](welcome/phone)

- **Show what people can do before setup.** Google's mobile app study makes
  early utility a first-run concern. Apple's onboarding guidance recommends
  a brief prerequisite flow with little to memorize. For Keryx, the first
  screen needs readable product information and a readily identifiable next
  action. [Google mobile app study](https://business.google.com/in/think/marketing-strategies/chapter-1-app-navigation-and-exploration/) · [Apple onboarding guidance](https://developer.apple.com/design/human-interface-guidelines/onboarding)
- **Make individual capabilities easy to find.** In structured visual-search
  experiments, people found targets sooner in less dense groups. NN/g's web
  eye tracking found that informative headings and proximity helped readers
  find the relevant content. For this screen, typography and spacing can
  give the full message structure. If a draft uses feature icons, the
  written labels still carry the meaning. NN/g found that recognition of
  unlabelled icons varied even when people saw them in context.
  [Visual-search study](https://escholarship.org/content/qt8ng845ks/qt8ng845ks.pdf) · [NN/g scanning research](https://www.nngroup.com/articles/layer-cake-pattern-scanning/) · [NN/g icon research](https://www.nngroup.com/articles/how-to-test-digital-icons/)
- **Separate what the app does from what users can trust.** On its public
  product page, Signal explains encryption in its own section and gives
  messaging, calls and groups individual headings. It's an example of how
  a messenger can retain both kinds of information and make each findable.
  [Signal product page](https://signal.org/)
- **Keep the server action specific.** Element's mobile documentation
  describes user-entered server selection as a point of friction in its own
  sign-in process. Keryx already names the upcoming step in the button. A
  useful review check is whether a first-time user can say what tapping it
  will ask them to do. [Element mobile provisioning](https://docs.element.io/latest/element-server-suite-pro/administration/mobile-client-provisioning/)
- **Review Persian in its own reading order.** The W3C Arabic and Persian
  layout note covers RTL direction and wrapping. Android's design guidance
  calls for legible text, adequate contrast and usable touch targets. Review
  Vazir line breaks, the order of the content and the two language controls
  separately in each theme. [W3C Arabic and Persian layout](https://www.w3.org/TR/alreq/) · [Android accessibility guidance](https://developer.android.com/design/ui/mobile/guides/foundations/accessibility)

For the next HTML review, check whether a person can identify Keryx, find
channels and AI integration among the capabilities, recognize open source and
end-to-end encryption, and spot the server action after a short look.

**2026-12-03 — Centered draft reviewed.** The author asked to see the
shorter Welcome copy and its presentation in HTML. The draft brings the logo
and name closer together, with “Private chats and calls” as the headline and
a short supporting sentence. Persian used the equivalent copy in Vazir.
Chromium verified both languages in light and dark.

**2026-12-02 — Baseline captured and measured.**

- Phone reference · Galaxy A54, Android 16, 1080 × 2340, 450 dpi and 0.9 font scale.
- Source · [Welcome](../app/src/main/kotlin/io/github/pouriya/keryx/Welcome.kt#L58),
  [language change](../app/src/main/kotlin/io/github/pouriya/keryx/MainActivity.kt#L972),
  [English](../app/src/main/res/values/strings.xml#L3),
  [Persian](../app/src/main/res/values-fa/strings.xml#L3) and
  [the current rounded wing](../../assets/wing-navy-1254.png).
- Saved · all four real-phone references in [welcome/phone](welcome/phone).
  The HTML renders app content. Its phone frame uses captured Android status
  and navigation bars and the Samsung edge handle. The installed fonts for
  comparison and the open-source Vazir 30.1.0 preview font are local.
  [Vazir release](https://github.com/rastikerdar/vazirmatn/releases/tag/v30.1.0)
- Verified · Chromium rendered all four stock-phone variants and both Vazir
  variants. The selected language chip, mark, description and connect-button
  boxes match the phone coordinates in the stock variants. Approximately
  98.1% of English and 98.7% of Persian app-area pixels are exactly equal.
  Glyph rasterization and rounded edges differ. Vazir reflows the description
  to three lines at this width. Language, RTL, theme, font and reference
  navigation controls passed.

## Source map to the signed-in chat list

| Screen or branch | Android entry point | Phone reference |
|---|---|---|
| Welcome, English or Persian | [Welcome](../app/src/main/kotlin/io/github/pouriya/keryx/Welcome.kt#L116) | Original and redesigned Welcome captured in English and Persian in both themes. [Three-page comparison](reference/welcome-qa) |
| Login, server reachability, missing fields, server and credential errors | [Setup](../app/src/main/kotlin/io/github/pouriya/keryx/Setup.kt#L130), [submit](../app/src/main/kotlin/io/github/pouriya/keryx/MainActivity.kt#L1670) | Empty form captured in all four variants. Error states pending |
| Open signup or registration closed | [Signup selection and server check](../app/src/main/kotlin/io/github/pouriya/keryx/MainActivity.kt#L1595) | English dark signup with and without CAPTCHA and the closed-registration notice captured. Successful signup returned to Login |
| Login, signup or invitation with CAPTCHA | [Captcha](../app/src/main/kotlin/io/github/pouriya/keryx/Setup.kt#L328) | Blank login and signup with CAPTCHA captured. Invitation with CAPTCHA and validation states pending |
| Setup link, valid token or validation error | [Link form](../app/src/main/kotlin/io/github/pouriya/keryx/Setup.kt#L130), [link parsing and submit](../app/src/main/kotlin/io/github/pouriya/keryx/MainActivity.kt#L1799) | Empty form captured in all four variants. A valid disposable link went directly to new-word setup. Error states pending |
| New words, 12 or 24, copy warning and confirmation | [Phrase](../app/src/main/kotlin/io/github/pouriya/keryx/Words.kt#L218), [CopyWarning](../app/src/main/kotlin/io/github/pouriya/keryx/Words.kt#L465), [Check](../app/src/main/kotlin/io/github/pouriya/keryx/Words.kt#L250) | New words and confirmation traversed. Blank confirmation captured. Phrase and copy warning need a display-only words fixture |
| Restore words or start fresh after losing them | [Enter](../app/src/main/kotlin/io/github/pouriya/keryx/Words.kt#L339), [Lost](../app/src/main/kotlin/io/github/pouriya/keryx/Words.kt#L446) | Both captured in English dark after signing in on the disposable account with its local device removed |
| Resume a saved account, switch account or return to login | [Saved start](../app/src/main/kotlin/io/github/pouriya/keryx/MainActivity.kt#L1028), [open account](../app/src/main/kotlin/io/github/pouriya/keryx/MainActivity.kt#L1164), [return to login](../app/src/main/kotlin/io/github/pouriya/keryx/MainActivity.kt#L1369) | Saved start and Add account traversed. Switch sheet capture awaits a fixture that avoids saved usernames |
| Signed-in chat list | [SignedIn](../app/src/main/kotlin/io/github/pouriya/keryx/MainActivity.kt#L1910), [Chats](../app/src/main/kotlin/io/github/pouriya/keryx/Chats.kt#L642) | Reached after signup, login and confirmation. Empty QA chat list captured in English dark |

Later screenshots are in [reference/phone](reference/phone). Add any missing
language and theme variants when their screen enters review. Capture forms
with credentials cleared and keep setup tokens, passwords and recovery words
out of the evidence, following [Android QA](../QA.md).

The phone is back on the original saved account in English and dark mode.

## Agent direct chat · client scripts

**Design review.** The [interactive review](chat/scripts.html) shows the same
chat state in English and Persian, light and dark. Choose a state for all four
phones or walk through Run, action decisions and result sharing on any one.
The geometry, palette, time footer and message alignment follow the approved
chat redesign. Each request shows the agent's title and preview. The bottom
sheet separates the agent's reason from Keryx's action, destination and exact
text. Closing it returns to the chat, where the pending action stays on its
original card even after later messages. The link to the earlier run is visible
on the Auto follow-up. The AI badge is on the outgoing message in Ali's chat.
The original request card shows the result in place, including the Declined
state and any approved output. The conversation keeps the original message's
position and time.

Chromium checked all 14 states at 320, 384, 1150 and 1680 px. The checks
covered Run through result, continuing the conversation with an approval
pending, closing and reopening the source and decision views, the owner and
non-owner mode choices, declined output sharing, and opening the exact
message and jumping back to the earlier request in the Auto example.

The author moved the mode control to the end of the agent chat header and
chose status plus request title for the
[Conversations preview](conversations/index.html?list=scripts). The fixture
shows a new request, approval needed, completed, declined and a newer ordinary
message taking over the row. The original request keeps its timestamp and
unread count when the status changes.

Android decodes script requests and results and renders the list preview and
AI badge. Script results and capability messages stay out of Android's
preview and unread counts. Server and core tests verify that the request's
preview and timestamp survive result delivery and an offline reopen. The
full core, server and agent gates passed with 232, 155 and 88 integration
tests. Android's check passed for both native ABIs with active Kotlin and
Android lint. The script worker, claim controls and action sheet still need
the Android integration decisions before the first phone run.

### Android implementation checkpoint

The `client-starlark-android` feature worktree lives in the project's
`.claude/worktrees/client-starlark-android` directory. The recovered core,
protocol and agent work is commit `35f8594`. Verified Android groundwork,
coverage tables and the current design are in `f0a43e4`.

The next checkpoint enables the core `script` feature for Android FFI and
adds `Core.scriptStep`. It translates the worker's JSON input into one
runner transition without holding the chat client's lock. This bridge has
been saved but has not been built or tested. No app, phone or server state
was changed during this checkpoint.

The author approved `ScriptChat.kt` for the request card, source viewer,
approval sheet and header mode control, plus `ScriptRuns.kt` for per-account
coordination. Neither Kotlin file has been started. A failed offline claim
requires a fresh tap when connected, and an approved navigation step waits
until Keryx is visible. The questions about registering Android's capability
inventory at client creation and keeping script searches separate from
ordinary user searches are still open.

### Android worker, cards and search checkpoint

The account engine now coordinates claims, protected checkpoints and durable
outbox receipts. The interpreter runs on a separate worker. Android folds
result updates into the original request card and uses the existing bubble
shape, timestamp and reaction frame around script cards. The source viewer,
approval sheet and the mode control opposite the agent name are implemented.

Core advertises the host inventory at first sync. The author chose title-only
search for script requests and a separate archive search for running scripts.
`keryx.ui_goto` covers chat, message and Search destinations. Its per-agent
permission lives in the protected policy and starts enabled, with no switch
in the Android UI. The author chose a required `task` description for every
host call, with at least three words. Failing that check produces
`bad_script_task` before an action is proposed. The original card explains the
error, and the result preserves earlier action receipts without sharing
partial prints.

Core's full gate passed 240 integration tests and WASM compilation. New tests
cover default first-sync capabilities, independent offline archive cursors,
title-only matching, deleting a saved run, navigation validation and policy,
and invalid tasks before and after a completed write. Agent lint and the
HTML fixture's JavaScript syntax check passed.

The phone was detected and authorized, then became unavailable during the
author's meeting. This checkpoint has not installed an APK or changed the
phone's data. The fresh local QA server uses port 5991 and disposable data.
The [phone scenarios](../QA.md#client-scripts-in-agent-direct-chats) cover
restart, the folded result, the AI badge, navigation, and the existing
bubble and reaction layout in both languages and themes.
