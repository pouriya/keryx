# Android redesign

**Locked, chosen by the author.** This file is the colour and home icon of the Android client.
[redesign.html](redesign.html) draws the same choice. **Do not change this file, that page, or these
colours until the Android client has been implemented completely from them.** Later screens are still
chosen one at a time, and they use this palette. A new screen is not a reason to open it again.

The record in [core/AGENTS.md](core/AGENTS.md) points here. [android/AGENTS.md](android/AGENTS.md)
points here too. The test screen stays on Material until this replaces it.

## Home icon

The [rounded Keryx artwork](assets) includes a navy wing on a white tile
for light mode and a white wing on a navy tile for dark mode. The Android
launcher applies its adaptive icon mask. For themed launcher icons it
tints the standalone wing.

## Clear

One accent, `#4576C4`. It paints the send button, the badges, the day checks and the compose button.
`#FFFFFF` sits on it. The day page is white. The night page is blue-charcoal, `#141B24`. Your bubble
is `#D6E2F4` by day and the icon's tile, `#2A436B`, by night. An incoming bubble is white by day and
`#1E2833` by night. Checks, online and an unread time at night use `#C5D4E8`.
In dark mode, links and text actions use the button blue `#4576C4`.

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

The phones in [redesign.html](redesign.html) are there so these colours can be seen. They do not
decide the chat list, the type, or the spacing.
