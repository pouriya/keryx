# Android redesign

**Locked, chosen by the author.** This file is the colour and home icon of the Android client.
[redesign.html](redesign.html) draws the same choice. **Do not change this file, that page, or these
colours until the Android client has been implemented completely from them.** Later screens are still
chosen one at a time, and they use this palette. A new screen is not a reason to open it again.

The record in [core/AGENTS.md](core/AGENTS.md) points here. [android/AGENTS.md](android/AGENTS.md)
points here too. The test screen stays on Material until this replaces it.

## Home icon

A white wing on a tide tile. The wing is the approved six-feather mark.

| Part | Colour |
|------|--------|
| Tile | `#2A436B` |
| Wing | `#FFFFFF` |
| Size | 58% of the tile, so a circular mask keeps the whole mark |

The phone cuts the tile into its own circle or rounded square. Every committed logo file is this same
tile, wing `#FFFFFF` on `#2A436B`, and it is not recoloured per theme.

## Clear

One accent, `#4576C4`. It paints the send button, the badges, the day checks and the compose button.
`#FFFFFF` sits on it. The day page is white. The night page is blue-charcoal, `#141B24`. Your bubble
is `#D6E2F4` by day and the icon's tile, `#2A436B`, by night. An incoming bubble is white by day and
`#1E2833` by night. Checks, online and an unread time at night use `#C5D4E8`.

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
