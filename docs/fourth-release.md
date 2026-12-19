# R4 delivery checklist

Draft. Ship posts and playlists: keep channel posts with their images and every observed edit, and follow playlists without losing the entries that leave them. The [feature map](roadmap.md) holds the intent and the product decisions. This plan orders the work and lists the checks. R4 work can start before the [R3 acceptance](third-release.md#r3-acceptance) ends, since it shares no owned path with live recording. The alpha install stays on its build.

Phases favor speed over finished intermediate states, as in R2 and R3. Only R4 must meet the [roadmap evidence](roadmap.md), checked once in [R4 acceptance](#r4-acceptance). Keep every check that protects Archive data. Every Workspace schema change ships with its migration from schema 7.

The `Layout`, `Retention`, and `Attachments` rows hold the decisions on where posts and playlists live, what is kept, and how conditions turn them on.

## Evidence

- Build edits, deletions, reorders, and failures from a local server that answers generated InnerTube pages. Posts cannot be unlisted, so never publish a test post without asking the user.
- Live checks read one public channel's Posts tab and one public playlist, anonymously and once per run. The reorder check can use an unlisted playlist on the test channel.
- Never put channel names, post IDs, post text, or images of real channels in fixtures, logs, or pull requests.
- Read the private notes cards `community-posts` and `playlists` before building a phase they cover.

## Posts

A post's folder name is a permanent Fermata ID, UUIDv4 like an item's, and `post.json` keeps YouTube's post ID in `source`, the body, the attachments, the audience (`public` or `members`), the relative time as an approximate `published` value with its observation time, and the first observation. Its publication time follows the item rules, so a later and coarser reading never replaces a tighter one.

- **Body:** runs of text with bold, italics, and links to videos or Shorts, channels, hashtags, playlists, and sites. A link wrapped in `youtube.com/redirect` keeps only its destination, never the token.
- **Images:** fetched at original size by replacing the URL's size suffix with `=s0`, and saved flat in the post folder as `<first 16 lowercase hex digits of SHA-256>.<ext>`, with `ext` read from the leading bytes: `jpg`, `png`, `gif`, `webp`, or `bin` for any other format. The same bytes always get the same name, so an image that two attachments or two revisions share is stored once, and no revision ever overwrites another's file. Attachments of the post, its repost's original, and its revisions may name the same `file`. An image without `file` is not saved yet.
- **Other attachments:** a poll keeps what the read shows as `{type: "text" | "image", choices: [{text, image?, percentage?}], total?}`. `percentage` and `total` are the served text, and `percentage` appears only signed in, since YouTube serves no count per choice. A choice image is saved like any post image. A video keeps its ID and its title when the read shows them. A read of a gone video supplies no ID. A repost keeps the original's post ID, author channel ID and name, body, attachments and published time as read with it, since the original may be deleted. The author is absent when the read shows no channel ID, as for a deleted channel. The original's images are saved in the repost's folder. A repost inside the original is kept as an unknown attachment, so the outer post still saves. An unknown attachment keeps its type and raw content without tracking fields, and the post still saves.
- **Edit:** a changed body, attachment, or image. An image counts as changed when its URL without the size suffix changes and its bytes then differ. A changed poll share or total, a changed size suffix, a saved pending image, or a tighter `published` alone are no edit. The OshiArchive check compared only the number of images, so a replaced one went unnoticed.
- **History:** as for items, an edit keeps the replaced `post.json` verbatim as `history/000001.json`, then `000002.json`, and so on, and then replaces `post.json`. A change that is no edit replaces `post.json` in place and adds nothing to `history/`. Images stay flat in the post folder, and an image that `post.json` or any revision names is never deleted.
- **Disappearance:** nothing is deleted and nothing is marked. A signed-out read never sees members-only posts, so absence there says nothing.
- **Incomplete:** a post saves with its body even when an image fails. The image retries alone under the `Retries` row.

## Playlists

A playlist's folder name holds a permanent Fermata ID, UUIDv4 like an item's, and `playlist.json` keeps YouTube's playlist ID in `source`, its name, its publisher, `observed` as the time the last complete read finished, and the current order as `entries`, sorted by each entry's position in the read (`watchEndpoint.index`). YouTube serves no `setVideoId` or other ID per entry, so an entry is its video and which occurrence of that video it is in the order, and one video can appear twice. It keeps the title and uploader last seen for each video, and availability `available` or `unavailable`, since a read cannot tell a private entry from a deleted or otherwise hidden one.

- An occurrence that leaves the playlist moves to `removed` with its `occurrence`, counted from 1, the title and the uploader, and `seen` set to the previous `observed`, the last complete read that listed it. One that returns leaves `removed`.
- Only a complete read changes the order or removes an entry. A read that fails partway changes nothing. One that lists no entries, or under half of those the last one listed, counts only once the next read agrees, so a broken answer never empties a playlist.
- Follow only the continuation inside the entry list. The one after the list loads recommendations.
- An unavailable entry stays in the order with the title last seen. One that becomes available counts as added.

## Request budget

Posts and playlists use the InnerTube pacer and its backoff from the `Monitoring` row.

| Read | Cadence | Requests |
| --- | --- | --- |
| First Posts page, anonymous | every 6 hours per channel with an automatic post condition | 1 |
| First Posts page, signed in, when that channel has a members feed | every 6 hours | 1 |
| All Posts pages | when the condition is added, and every 30 days | 1 per page |
| A playlist that a condition names | every 24 hours | 1 per 100 entries |

Every post on a first page is compared with its saved record, so recent edits cost no extra request. Older edits wait for the 30-day read. A channel whose posts are collected costs about 0.3 more InnerTube requests an hour than the 12 in the foreground and 4 in the tray. If every channel collects posts, 9 channels still poll at full rate in the foreground, and 13 instead of 14 in the tray. An hourly read would leave 11. The cost of 6 hours is a post deleted within that time.

## P23 · Posts and playlists study

Waits for nothing. Report before P25 and P26 fix their readers.

- [x] Read one public Posts tab and one public playlist once. Record the renderers, page sizes, and continuation shapes, and whether an image URL without its suffix is the same across two reads a day apart.
- [ ] Record whether a signed-in Posts read lists both public and members-only posts, so a channel with a membership needs only one of the two reads.

### Findings, 2026-12-18

Anonymous InnerTube `WEB` browse with `hl=en` read 9 public Posts tabs, 372 posts in all, and one public playlist of 246 entries to its end. The signed-in web page read 3 Posts tabs, a poll, and the same playlist, with no action on YouTube. Raw captures stay outside the repo. The second image read on 2026-12-19 closed the first box. The second stays open: no members-only post was in reach.

**Posts tab**

- Request `browse {browseId: "<UC id>", params: "EgVwb3N0c_IGBAoCSgA="}`. Every channel's Posts tab endpoint carries these params. The selected tab is the `tabRenderer` with `selected: true` and an `endpoint.commandMetadata.webCommandMetadata.url` ending in `/posts`. The search tab is an `expandableTabRenderer`.
- First page: `tabRenderer.content.sectionListRenderer.contents[0].itemSectionRenderer.contents`, posts then one `continuationItemRenderer`, with `sectionIdentifier: "backstage-item-section"`. The page header holds other continuation tokens, so take only the item section's.
- Continuation: `onResponseReceivedEndpoints[].appendContinuationItemsAction.continuationItems`, with `targetId: "backstage-item-section"`. `onResponseReceivedActions` never appeared. The token is `continuationItemRenderer.continuationEndpoint.continuationCommand.token`. The last page has no continuation item.
- Page sizes vary: mostly 9 or 10, and 5 to 10 seen. One channel's first page held no post, only the continuation item, anonymously, and 1 post signed in. Its continuations held 0 or 1 posts. An empty page does not end the listing.
- Every post is `backstagePostThreadRenderer.post.backstagePostRenderer` or `backstagePostThreadRenderer.post.sharedPostRenderer`. `postRenderer` never appeared.
- `backstagePostRenderer`: `postId` (36 characters), `authorEndpoint.browseEndpoint.browseId`, `contentText.runs`, `backstageAttachment` when present, `publishedTimeText.runs[0].text`, `pollStatus` on polls, plus counts and buttons.
- `sharedPostRenderer`: `postId`, `content.runs`, `displayName.runs[0]` with the reposting channel, `endpoint.browseEndpoint.browseId`, no `authorEndpoint`, `publishedTimeText`, and `originalPost.backstagePostRenderer` with its own attachment.
- Time is one run: `N <unit>[s] ago`, `N <unit>[s] ago (edited)`, or `shared N <unit>[s] ago` on a repost, in hours, days, weeks, months, or years. A signed-in page uses the account's language unless the request sets `hl`.
- Body run endpoints: `urlEndpoint.url` as `https://www.youtube.com/redirect?event=…&redir_token=…&q=<destination>` or a direct youtube.com URL, `watchEndpoint {videoId, startTimeSeconds}`, `reelWatchEndpoint.videoId` for a Short, and `browseEndpoint` for a channel (`UC…`), a hashtag (`browseId: "FEhashtag"` with `params`, URL `/hashtag/<tag>`), or a playlist (`VL<playlist ID>`). A shortened link's text ends in `...`. No run had `bold` or `italics`.
- Attachments: `backstageImageRenderer` 220, `postMultiImageRenderer.images[].backstageImageRenderer` 56, `videoRenderer` 40, `pollRenderer` 11, `quizRenderer` 6, `playlistRenderer` 1. No link preview appeared.
- Image: `image.thumbnails[]`, 1 to 9 sizes of one base, largest last. The signed-in page listed only `s800`. URLs are `https://yt3.ggpht.com/<path>=s<N>-c-fcrop64=1,<hex>-rw-nd-v1`, sometimes ending `-nd-v1-rwa`. The suffix holds a second `=`, so cut at the first `=` of the last path segment. `<base>=s0` returns the uncropped original as JPEG: a 1080 square crop came back 1920×1080. `-rw` returns WebP, and the bare base 512 pixels wide.
- Video: `videoId` and `title`. A video that is gone has only `title` ("This video isn't publicly available") and `thumbnail` `https://i.ytimg.com/img/no_thumbnail.jpg`.
- Poll: `{choices, totalVotes.simpleText: "<n>K votes", type: "POLL_TYPE_TEXT" | "POLL_TYPE_IMAGE"}`. A choice has `text.runs`, and in an image poll `image.thumbnails[]` of 2 to 9 sizes in the same URL form. Signed out, choices hold nothing else. Signed in before voting, each choice adds `votePercentageIfSelected` and `votePercentageIfNotSelected` as text like `"<n>%"`, `voteRatioIfSelected` and `voteRatioIfNotSelected` as fractions, and endpoints that would vote. No per-choice count is ever served, and the total is rounded text. The page after a vote was not observed, since it needs a vote.
- Quiz: `quizRenderer {choices: [{text, explanation, isCorrect}], totalVotes: "N answered", type}`. The correct answer is served signed out.
- Playlist: `playlistRenderer {playlistId, title.simpleText, videoCount, videos[].childVideoRenderer {videoId, title, lengthText}}`.
- Members-only: no `sponsorsOnlyBadge` appeared, since no members-only post was read.
- Image identity: the base stayed the same across sizes and across an anonymous and a signed-in read 15 minutes apart. A second anonymous read about 25 hours later, on 2026-12-19, re-read the first pages of 4 of these channels. Of 95 posts with 183 images, 93 posts and 181 images were in both reads. All 181 bases and all 181 full URLs matched, and no post's image count changed.

**Signed-in Posts**

On a channel where the account holds a membership, the 72 newest posts were the same posts, in the same order and page sizes, signed in and signed out. Either none was members-only or a signed-in read leaves them out, and this read cannot tell which. The question stays open until a signed-in read of a channel whose recent members-only post the account can see.

**Playlist**

- Request `browse {browseId: "VL<playlist ID>", params: "wgYCCAA="}`. Without the params, YouTube hides unavailable entries and says so in `alerts[].alertWithButtonRenderer` ("Unavailable videos are hidden"). The params come from the header menu's "Show unavailable videos" and list them: 246 entries instead of 236.
- Every entry is a `lockupViewModel` with `contentType: "LOCKUP_CONTENT_TYPE_VIDEO"`, `contentId` as the video ID, `metadata.lockupMetadataViewModel.title.content`, and `rendererContext.commandContext.onTap.innertubeCommand.watchEndpoint.index` as the 0-based position. The current `WEB` client, a 2024 `WEB` version, `MWEB`, and the signed-in page all served lockups, and none served `playlistVideoRenderer` or any `setVideoId`.
- 7 of the 10 hidden entries were private or deleted: a lockup without `title`, with an empty avatar and one metadata part, "No views". The two states look the same. The other 3 had a title and channel, and nothing said why they were hidden.
- First page: 100 entries in `sectionListRenderer.contents[0].itemSectionRenderer.contents`, ending in a `continuationItemViewModel`. A second `continuationItemViewModel` at `sectionListRenderer.contents[1]` loads recommendations. Continuation pages: `onResponseReceivedActions[].appendContinuationItemsAction.continuationItems`, ending in a `continuationItemViewModel`. Its token is `continuationItemViewModel.continuationCommand.innertubeCommand.continuationCommand.token`. Page sizes were 100, 100, 36 hidden and 100, 106, 40 shown.
- [playlist.rs](../crates/fermata-core/src/youtube/catalog/playlist.rs) fails these pages: it reads only `continuationItemRenderer`, so the item list's `continuationItemViewModel` is an unsupported item, and `browse::video` requires the title that a private or deleted entry lacks.

**Draft readers and records**

- [#70](https://github.com/Aporik/Fermata/pull/70) holds: the tab check, the first page path, `backstagePostThreadRenderer.post`, both continuation keys, `sharedPostRenderer` with `content`, `endpoint`, and `originalPost`, the image and multi-image paths, the suffix cut, `videoRenderer`, and `(edited)`. It must change: a `browseEndpoint` is a channel only for a `UC` ID, and hashtags and playlists are not channels. `reelWatchEndpoint.videoId` is a video. A poll choice has no `votePercentage` but may have `image` and `votePercentageIfNotSelected`. An image poll's images are lost today. A video without `videoId` should not become an unknown attachment, which `edited` would count as an edit when a linked video goes private.
- [#69](https://github.com/Aporik/Fermata/pull/69) holds `image {url, file?}` and the `repost` shape. A `video` attachment whose video is gone has no ID, so `video` cannot be required there. Body links also point to hashtags and playlists, which `Link` has no kind for except `site`. Its poll `{choices: [{text, votes?}]}` cannot be filled, since no count per choice is served. What a read shows is `{type: "text" | "image", choices: [{text, image?, percentage?}], total?}`, with `percentage` and `total` as served text, `percentage` only signed in. Its playlist `entry` (`setVideoId`) cannot be required, since no read serves it. An occurrence can be told only by its video and position. `private` and `deleted` cannot be told apart, so a read yields only `unavailable`.

## P24 · Records

Waits for nothing. Owns `crates/fermata-core/src/archive/` and the Workspace schema. Review with `thermos`.

- [x] Write, scan, and index `post.json` with its history, and `playlist.json`. Report damage and duplicates as for items.
- [x] Migrate the Workspace from schema 7 without reading the Archive twice.
- [x] `mise run check:archive` covers a crash at each step of saving a post with images, an edited post, and a changed playlist.

## P25 · Post collection

Waits for P24. Owns a new `crates/fermata-core/src/youtube/posts/`.

- [x] Collect, compare, and save posts as [Posts](#posts) describes, on the [cadence](#request-budget).
- [x] Unit check with generated pages: a replaced image with the same count, a removed image, a poll count change, a suffix change, an unknown attachment, a repost, a deleted post, a signed-out read after a signed-in one, and an exit between two images.

## P26 · Playlist following

Waits for P24. Owns a new `crates/fermata-core/src/youtube/playlists/`. Reuses the playlist reader in [playlist.rs](../crates/fermata-core/src/youtube/catalog/playlist.rs).

- [x] Let a condition name playlists of the channel, or one by URL, and record each as [Playlists](#playlists) describes.
- [x] Save the entries an automatic condition finds added, or all that a one-time one matches, through the job queue and its retries. Turning the condition off stops the reads and keeps the record. A video that another playlist or a rule already queued is saved once.
- [x] Unit check with generated pages: a reorder, a removed entry that returns, a suddenly empty list, a duplicate video, one of two duplicates removed, a failed second page, a recommendation continuation, a private entry that returns, and an uploader that is registered later.

## P27 · Screens

Waits for P25 and P26. Follows the [design rules](design.md). Keep text on screen to a minimum.

- [x] A Posts tab on the channel, with images, the members mark, and earlier revisions of an edited post.
- [x] Posts and playlists in the download dialog's condition editor, and the empty Posts tab's button.
- [x] A playlist screen in the saved order, with unavailable entries dimmed and removed ones after the list.
- [x] Posts and playlists in search, read from the Workspace index only.

## R4 acceptance

Run once before tagging R4, on a packaged build with a fresh profile and a disposable Archive.

- [ ] Against the local server: remove a post image and remove an entry from a playlist. Offline, the image and the entry are still there.
- [ ] Two playlists and one channel list the same video. It has one owner, one item, and one media file.
- [ ] Open a backup under a different root in a fresh Workspace. Posts, revisions, and playlists with their removed entries are all there.
- [ ] Review every R4 screen with the user.
