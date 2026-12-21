# 0002: IDs are plain `u64` snowflakes, and odd permission fields read as empty

Status: accepted, 2026-12-21

## Context

Every ID was a `String` newtype. Each copy allocated, comparisons were bytewise, and an ID read from settings, a mention or a LiveKit identity was never checked. Permission bitfields were strings parsed at each use, and channel overwrites carried a raw `kind: u8`.

[target.md](../target.md) planned `NonZeroU64` IDs and strict permission parsing that errors on a malformed field.

## Decision

- `GuildId`, `ChannelId`, `UserId`, `MessageId` and `RoleId` wrap a plain `u64`. They are `Copy` and `Ord`, and they serialize as decimal strings. They also accept JSON numbers. Different ID types do not convert into each other. The one exception is `RoleId::everyone(guild)`, because Fluxer gives the @everyone role its guild's ID.
- `Permissions` is a `bitflags` `u64` that keeps unknown bits. Parsing a `Permissions` value is strict.
- Where a single unreadable field would discard a larger object, the field reads as its default instead:
  - `Guild.permissions` and `GuildRole.permissions` use `lenient::unreadable_as_default`.
  - `Channel.permission_overwrites` drops overwrites it cannot read, including any with an unknown `type`.
- `PermissionOverwrite` holds an `OverwriteTarget::{Role, Member}` instead of an ID plus a kind number.

## Why not `NonZeroU64`

Its only gain is making `Option<Id>` 8 bytes instead of 16. In exchange, every constructor needs a zero check, and no Fluxer ID is zero anyway. Optional IDs appear in a few per-channel and per-message fields. None of those collections is large enough for the saving to matter, so the simpler type wins. If a profile ever shows otherwise, switching to `NonZeroU64` stays a local change inside `id.rs`.

## Why not fail on malformed permissions

A strict error inside one `Guild` would fail the whole `/users/@me/guilds` response, so one bad field would empty the guild rail. A strict error inside one `GuildRole` would likewise drop every role of that guild. The old code read malformed fields as `0`. Keeping that behavior at the field means the rest of the payload survives, and `Permissions` itself stays strict for any caller that parses it directly.

## Consequences

- Call sites across 50 files dropped `.clone()`, `.to_owned()` and `.as_str()` on IDs. The wave adds 617 lines and removes 745, tests and docs included.
- `settings.json` keeps the string form for IDs, so existing files load and save unchanged. The test `ids_saved_as_strings_still_load_and_save_the_same` covers this.
- An ID too large for `u64` in a mention, a LiveKit identity or the member-list `list_id` is now rejected at the parse instead of producing a key that never matches.
