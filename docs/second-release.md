# R2 delivery checklist

Draft. Ship automatic preservation: one YouTube account, ordered channel rules and one-time batches that run from the tray, and a feed of new items. The [feature map](roadmap.md) holds the intent and the product decisions. This plan orders the work and lists the checks. Tag R1 after its [screen review](first-release.md#r1-acceptance). R2 work starts now and does not wait for that tag.

Like R1, phases favor speed over finished intermediate states. They run in parallel where their owned paths do not overlap and merge as soon as they are useful. Only R2 must meet the [roadmap evidence](roadmap.md), checked once in [R2 acceptance](#r2-acceptance). Keep every check that protects Archive data.

## Evidence

Use isolated profiles, disposable Archives, and authorized media. Sign-in checks use a disposable Google account that has one channel membership. Never put cookies, account names, or members-only media into fixtures, logs, or pull requests. Measure request counts against YouTube for every polling and retry change.

## P10 · Update yt-dlp

Does not wait for other phases. Owns the yt-dlp resolution in `crates/fermata-core/src/youtube/download/`, a new `src-tauri/src/tools/`, and the settings entry for the tool. Follows the `Media tool` row.

- [x] [Resolve the yt-dlp for each job](../src-tauri/src/tools/mod.rs) from `tools/yt-dlp/active.json`, falling back to the bundled copy. [Pass `--no-update`](../crates/fermata-core/src/youtube/download/ytdlp.rs) on every run.
- [x] [Check the channel's latest tag](../src-tauri/src/tools/release.rs) from the release redirect without the GitHub API. Download to a temporary name, [verify the pinned signature](../src-tauri/src/tools/signature.rs), the SHA-256, and `--version`, then switch the active tag atomically between jobs.
- [x] Check at launch, every 6 hours, and after a save fails as `outdated`. After an update, [a save that failed as `outdated`](../src-tauri/src/youtube/download/mod.rs) gets one more attempt.
- [x] [Settings](../src/settings/settings-screen.tsx) show the active tag, whether it is bundled or downloaded, the channel, and the last check. The person can check now, switch the channel, roll back to the previous tag, or use the bundled copy.
- [x] [Unit check with a local release server](../src-tauri/src/tools/tests.rs). Cover a bad signature, a bad checksum, a `--version` mismatch, an interrupted download, a running job during a switch, a rollback, and a restart. None of them may leave a job without a working yt-dlp. `cargo nextest run -p fermata --run-ignored only live_update` [updates from GitHub](../src-tauri/src/tools/tests.rs) into a temporary folder.
- [x] [Notices](../THIRD_PARTY_NOTICES.md). Say that Fermata may run a newer yt-dlp than the bundled one, and link that release's notices.

## P11 · YouTube account

Does not wait for other phases. Owns a new `src-tauri/src/account/`, the account screen, and cookie handling for yt-dlp. Follows the `Account` row. Read the private notes cards `youtube-auth` and `research/r2-auth-and-ytdlp-updates` first.

- [x] Spike first, and report before building the rest. ([#33](https://github.com/Aporik/Fermata/pull/33))
  - Sign in on the `youtube` profile with the default user agent.
  - Play a members-only video in an iframe from the app's origin, with `frame-src` for YouTube added to the CSP.
  - Post live chat from an iframe and from a top-level webview on the same profile.
  - Record which of these work, and the tracking prevention level each one needs.
  - Results:
    - Sign-in works with the default user agent.
    - A members-only video fails in the iframe at tracking prevention `none`, `basic`, and `balanced`, with the player's "no longer available" message. The same video plays in a top-level webview on the profile and in a normal browser. The profile's `LOGIN_INFO` and `__Secure-3P*` cookies are SameSite=None and unpartitioned, so neither attribute keeps them from the iframe.
    - Live chat posting works from the iframe and from a top-level webview at the default `balanced` level.
    - Public embeds load from the app's origin.
    - The account chooser after a relaunch came from the spike opening Google's sign-in page again on every launch. Relaunches without it stay signed in.
- [x] Sign in inside the app with an https allowlist for Google and YouTube hosts. Treat sign-in as done only when the account check passes. ([#38](https://github.com/Aporik/Fermata/pull/38))
- [x] Import a cookie file. Accept only 7-field Netscape files with youtube.com login cookies, then check the account before storing. ([#38](https://github.com/Aporik/Fermata/pull/38))
- [x] Write a per-job cookie file for yt-dlp and delete it after the run. Pass cookies only to jobs that need them: members-only, age-restricted, or a save that failed as sign-in required. ([#38](https://github.com/Aporik/Fermata/pull/38))
- [x] Keep-alive and resume refresh, with one owner that serializes refreshes and stamps each result with the session it belongs to, so a late result never replaces a newer one. Keep it small. OshiArchive's 3,600-line auth state machine caused most of its auth failures. ([#38](https://github.com/Aporik/Fermata/pull/38))
- [x] Classify yt-dlp failures as expired cookies, rate limit, bot check or captcha, and sign-in required. Only the first and last ask the person to sign in. ([#38](https://github.com/Aporik/Fermata/pull/38))
- [x] Unit check with fake yt-dlp output and a fake account check. Cover resume without false expiry notices, a refresh loop, and concurrent jobs. ([#38](https://github.com/Aporik/Fermata/pull/38))
- [ ] Live check: replaced by the [alpha](#p16--alpha-logs) account events. The session stays signed in across days, sleeps, and resumes, with no false expiry notice.

## P12 · Full live chat replay

Covers public replays, and members-only and age-restricted replays signed in through P11's account. Owns a new `crates/fermata-core/src/youtube/chat/`. Read the private notes card `live-chat-replay` first.

- [x] Fetch the full replay instead of yt-dlp's Top chat. Never save Top chat as a complete replay. [`chat::fetch`](../crates/fermata-core/src/youtube/chat/mod.rs), [`--sub-langs all,-live_chat`](../crates/fermata-core/src/youtube/download/ytdlp.rs)
- [x] Pace pages at least 2 seconds apart, and keep every message kind, including deletions. Settle the `live_chat.json` format and update the `Attachments` row. [`Pace`](../crates/fermata-core/src/youtube/chat/mod.rs), `live_chat` with `chat` details in the [`Item record` and `Attachments` rows](roadmap.md#product-decisions)
- [x] Classify a rejected continuation as its own failure, not a network timeout. [`chat::Failure::Rejected`](../crates/fermata-core/src/youtube/chat/mod.rs)
- [x] Refetch chat for items saved in R1 while the replay still exists, and keep the earlier file. "전체 채팅 저장" in the [save menu](../src/downloads/save-menu.tsx) runs [`Job::Chat`](../crates/fermata-core/src/youtube/download/mod.rs).
- [x] Unit check against recorded synthetic pages, and live check against one public replay. Compare message counts with Top chat. [Synthetic pages](../crates/fermata-core/src/youtube/chat/tests.rs), [`mise run check:chat`](../tools/chat-check/main.rs)
- [x] Fetch members-only chat signed in once P11's account exists, and wait for a sign-in without one. [`Http::signed_in`](../crates/fermata-core/src/youtube/chat/http.rs), [`Backed`](../crates/fermata-core/src/youtube/chat/mod.rs)

## P13 · Monitoring and queue

Owns a new `crates/fermata-core/src/monitor/`, the job queue, the tray, and the background policy. Read the private notes card `channel-monitoring` first. Run the [monitoring experiment](roadmap.md#evidence-to-gather-before-expanding-scope) first, and set the polling policy from its results.

- [x] Poll registered channels on a stated schedule with a request budget per mode. Done in [#36](https://github.com/Aporik/Fermata/pull/36). The starting point is OshiArchive's: streams every 5 minutes, RSS every 15 minutes, and a full pass every 30 days, staggered per channel. Lower the tray rates if the experiment allows.
- [x] Settle the open decisions on classifying discoveries and on retry limits in the [`Discoveries`](roadmap.md#product-decisions) and [`Retries`](roadmap.md#product-decisions) rows. The [`Monitoring`](roadmap.md#product-decisions) row holds the polling policy.
- [x] Closing the window keeps monitoring in the tray. A fresh Workspace starts with automation off. Done in [#37](https://github.com/Aporik/Fermata/pull/37).
- [x] With the Archive disconnected, keep browsing the index, and suspend collection and writes. Done in [#37](https://github.com/Aporik/Fermata/pull/37).
- [x] Retry a failed attachment without fetching the media again. Done in [#37](https://github.com/Aporik/Fermata/pull/37).
- [x] Unit check with a fake clock and fake YouTube: downtime, restart, throttling, and the request budget. Done in [#36](https://github.com/Aporik/Fermata/pull/36).

## P14 · Rules and batches

Waits for P13's queue. Owns the Downloads screen. Follows the `Downloads` row.

- [x] One entry per channel shows its rules and batches. A shared condition editor previews matching items. [Downloads screen](../src/downloads/downloads-screen.tsx) and [`ConditionDialog`](../src/downloads/condition-dialog.tsx), done in [#41](https://github.com/Aporik/Fermata/pull/41).
- [x] Rules are ordered. Only the highest-priority matching rule runs an item. Rules cover new items, and one-time batches cover old ones. [`rules::apply` and `rules::start_batch`](../crates/fermata-core/src/rules/mod.rs), done in [#41](https://github.com/Aporik/Fermata/pull/41).
- [x] Unit check: a rule registered during the initial scan, rule order, and restarting mid-batch. [Monitor test](../crates/fermata-core/src/monitor/tests.rs) and [rule tests](../crates/fermata-core/src/rules/tests.rs), done in [#41](https://github.com/Aporik/Fermata/pull/41).

## P15 · Feed

Waits for P13. Owns the feed screen.

- [x] [Show new items across channels](../src/feed/feed-screen.tsx), newest first, with their save state. Done in [#40](https://github.com/Aporik/Fermata/pull/40). [`channels::feed`](../crates/fermata-core/src/channels/feed.rs) orders them, and the [`Feed`](roadmap.md#product-decisions) row holds the rules.
- [x] [Batch notifications per poll](../src-tauri/src/background/notice.rs), and per whole recent or full scan, from [`Ran::found`](../crates/fermata-core/src/monitor/mod.rs). Done in [#40](https://github.com/Aporik/Fermata/pull/40).

## P16 · Alpha logs

Waits for nothing. Owns a new `src-tauri/src/diagnostics/` and `tools/alpha/`. Follows the `Diagnostics` row. R2 replaces live channel checks with the person's own use: the alpha. Each event answers a tuning question, such as whether the Live tab rate catches streams soon enough or whether the RSS rate wastes requests. R6 adds comment polls for setlists to the same log.

- [x] Log one JSON object per line with `at` (RFC 3339 UTC) and `kind`. Done in [#44](https://github.com/Aporik/Fermata/pull/44). Kinds and fields:
  - `app`: start with app and yt-dlp versions, quit, window shown or hidden to the tray, a tick gap of 60 seconds or more with its length, Archive connected or disconnected, automation on or off.
  - `poll`: channel ID, source (`live_tab`, `rss`, `rss_members`, `recent_scan`, `full_scan`, `members_scan`), mode (`foreground` or `tray`), due and start times, duration, requests sent, HTTP status, outcome (`ok`, `empty`, `throttled`, `network`, `parse`, `storage`, `absent`), entries listed, IDs new to the Workspace, and the backoff end of the request's context: RSS, anonymous InnerTube, or signed-in. A bot check answers a poll with 429 or 403, so it logs as `throttled` with that status. A signed-in bot check answers 200 and logs as `throttled` with 200. A members feed that answers 404 logs as `absent`, since a channel without a membership program has none. Each page of the monitor's signed-in members listing logs as `members_scan`, and a listing skipped before any request logs as `empty` with no request. Like the rest of a manual scan, the listing after a manual full scan or before a batch logs no `poll`.
  - `item`: item and channel IDs, title, the source that first listed it, its class, live state (`upcoming`, `live`, `ended`, `none`), scheduled start, and feed `published` time. Log each later live state change with the source that saw it.
  - `job`: job and item IDs, kind, origin (rule ID, batch ID, or `manual`), queued, start, and end times, outcome and failure class, round and attempt, yt-dlp tag, whether cookies were passed, bytes written, and the wait reason while blocked.
  - `account`: refresh trigger (`launch`, `keep_alive`, `resume`, `before_save`, `check_now`, `expiry_signal`), or the person's `sign_in`, `import`, or `sign_out`, outcome (`signed_in`, `signed_out`, `failed`), and duration.
  - `tool`: yt-dlp checks, updates, rollbacks, and failures with the tag.
  - `notify`: each notification and the item count it announced.
- [x] Settings open the log folder. Done in [#44](https://github.com/Aporik/Fermata/pull/44).
- [x] `mise run alpha:report -- --days <N>` reads the logs, the Workspace, and the Archive's `item.json` and `info.json` files without writing, and prints text, or JSON with `--json`. Done in [#44](https://github.com/Aporik/Fermata/pull/44). It reads the packaged app's folders unless `--workspaces` or `--archive` names others:
  - Requests per day and per hour by source and mode. Throttling, bot checks, time spent backed off, and members feeds found absent.
  - Live detection delay: the first poll that saw a stream live, minus its actual start from `info.json` (`release_timestamp`), else the scheduled start. Percentiles per mode. Streams first seen only after they ended, with their length.
  - Lead time from first seeing an upcoming stream to its scheduled start.
  - VOD detection delay: first listed minus the feed's `published`, for public and members feeds. Items found only by a fallback scan.
  - Share of Live tab and RSS polls that found nothing new, per channel.
  - Rule outcomes: items queued per rule, any item queued twice, and any `baseline` or `seen` item queued by a rule.
  - Saves: time from discovery to saved, failures by class, retries, and `outdated` failures with the yt-dlp tag.
  - Session: keep-alive and resume refresh results, expiry signals, and sign-outs.
- [x] Unit check: rotation and the 90-day deletion, no secret in any event, and the report on a fixture log. Done in [#44](https://github.com/Aporik/Fermata/pull/44).

## R2 acceptance

Run once before tagging R2, on a packaged build with a fresh profile, a disposable Archive, and the disposable account, except the alpha. Keep live channel checks to a minimum. Rules and polling are unit-checked, and the alpha supplies the real-use evidence.

- [x] Save one members-only video with in-app sign-in, and one with an imported cookie file. On the packaged build from d936986, as the member channel of a real account, a 37-minute members-only replay saved at 360p both ways, with cookies passed and no `ip=` or `expire=` in `info.json`. Findings:
  - Discovery needed [#43](https://github.com/Aporik/Fermata/pull/43), [#45](https://github.com/Aporik/Fermata/pull/45), and [#46](https://github.com/Aporik/Fermata/pull/46). The anonymous members feed answered 503 for the test channel all afternoon. The signed-in listing found the item at registration.
  - The first cookie file, exported from a private window, stopped working about 70 minutes after import. A second export from `robots.txt` worked. Watch file sessions in the alpha.
  - The members-only chat failed as `unavailable` because chat requests are sent signed out. A follow-up adds the signed-in chat transport.
- [x] Update yt-dlp from the nightly channel, roll back, and fall back to the bundled copy. On the packaged build from fcdc1f9, launch updated the bundled 2026.12.12 to nightly 2026.12.14.235905. Stable installed 2026.12.12, nightly switched back, rollback returned to the stable download and skipped the nightly tag, and `bundled` showed the app's copy.
- [ ] Run the alpha for 14 days with automation on, on the person's own Archive. From the `alpha:report`, every new item that matches a rule runs once under its first matching rule, no `baseline` or `seen` item is queued by a rule, and the session stays signed in. Review the report with the user and revisit the `Monitoring`, `Retries`, and `Account` timings.
- [ ] Review every R2 screen with the user.

## Not in R2

These stay after R1 until a release needs them: opening a backup without writing into it, recording transfer and resource metrics, and verifying external disks and SMB.
