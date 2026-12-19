# Android redesign progress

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
