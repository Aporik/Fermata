# R4 delivery checklist

Draft. Ship posts and playlists: keep channel posts with their images and every observed edit, and follow playlists with their order history. The [feature map](roadmap.md) holds the intent and the product decisions. This plan orders the work and lists the checks. R4 work can start before the [R3 acceptance](third-release.md#r3-acceptance) ends, since it shares no owned path with live recording. The alpha install stays on its build.

Phases favor speed over finished intermediate states, as in R2 and R3. Only R4 must meet the [roadmap evidence](roadmap.md), checked once in [R4 acceptance](#r4-acceptance). Keep every check that protects Archive data. Every Workspace schema change ships with its migration from schema 7.

## Proposed decisions

These change the Archive layout, retention, or what Fermata saves. Each moves to its roadmap row once the user approves it.

1. **Post layout.** `channels/<folder>/posts/<post-id>/post.json`, with its images beside it and replaced records in `history/`, as items have. `<post-id>` is a permanent Fermata ID, and `post.json` holds YouTube's ID.
2. **Playlist layout.** `playlists/<name> [<playlist-id>]/playlist.json` in the Archive root, with `history/`. A playlist belongs to no channel folder, since its videos have several owners and its publisher may not be in the Archive.
3. **Post retention.** Keep every observed body and image. A post that disappears upstream stays, as the `Retention` row already says.
4. **Order retention.** Keep every observed order, not only the previous one.
5. **What saves by itself.** Posts of subscribed channels save with their images while automation is on. Following a playlist records its entries and saves no video. Each playlist has one switch, off by default, that saves entries added after it was turned on, other channels' videos included.
6. **Other channels' videos.** Saving a video whose uploader is not in the Archive adds that uploader as a channel without a subscription, as an import does. The video then has one owner and one identity, and subscribing later moves nothing.

## Evidence

- Build edits, deletions, reorders, and failures from a local server that answers generated InnerTube pages. Posts cannot be unlisted, so never publish a test post without asking the user.
- Live checks read one public channel's Posts tab and one public playlist, anonymously and once per run. The reorder check can use an unlisted playlist on the test channel.
- Never put channel names, post IDs, post text, or images of real channels in fixtures, logs, or pull requests.
- Read the private notes cards `community-posts` and `playlists` before building a phase they cover.

## Posts

`post.json` keeps YouTube's post ID, the body, the attachments, the audience (`public` or `members`), the relative time as an approximate `published` value with its observation time, and the first observation. Its publication time follows the item rules, so a later and coarser reading never replaces a tighter one.

- **Body:** runs of text with bold, italics, and links to videos, channels, and sites. A link wrapped in `youtube.com/redirect` keeps only its destination, never the token.
- **Images:** fetched at original size by replacing the URL's size suffix with `=s0`, and named by the start of their SHA-256, so an image that two revisions share is stored once and no revision ever overwrites another's file.
- **Other attachments:** a poll keeps its choices and the counts seen with that revision. A video keeps its ID and title. A repost keeps the original author and post ID. An unknown attachment keeps its type and raw content without tracking fields, and the post still saves.
- **Edit:** a changed body, attachment, or image. An image counts as changed when its URL without the size suffix changes and its bytes then differ. Changed poll counts or a changed size suffix alone are no edit. The OshiArchive check compared only the number of images, so a replaced one went unnoticed.
- **Disappearance:** nothing is deleted and nothing is marked. A signed-out read never sees members-only posts, so absence there says nothing.
- **Incomplete:** a post saves with its body even when an image fails. The image retries alone under the `Retries` row.

## Playlists

`playlist.json` keeps YouTube's playlist ID, its name, its publisher, and the current order as `{entry, video}`, where `entry` is YouTube's `setVideoId`, so one video can appear twice. It keeps the title, uploader, and availability last seen for each video apart from the order, so a history record stays small.

- A changed order, addition, or removal keeps the replaced record in `history/`.
- Only a complete read changes the order. A read that fails partway changes nothing, and the last complete order stays.
- Follow only the continuation inside the entry list. The one after the list loads recommendations.
- A private or deleted entry stays in the order with the title last seen. One that becomes available counts as added.

## Request budget

Posts and playlists use the InnerTube pacer and its backoff from the `Monitoring` row.

| Read | Cadence | Requests |
| --- | --- | --- |
| First Posts page, anonymous | every hour per channel | 1 |
| First Posts page, signed in, only for a channel with a members feed | every 6 hours | 1 |
| All Posts pages | on registration and every 30 days | 1 per page |
| A followed playlist | every 24 hours | 1 per 100 entries |

Every post on a first page is compared with its saved record, so recent edits cost no extra request. Older edits wait for the 30-day read. The hourly post read raises a channel's cost from 12 to about 13.2 InnerTube requests an hour in the foreground and from 4 to about 5.2 in the tray. That lowers the number of channels polled at full rate from 14 to 11 in the tray and leaves 9 in the foreground. Beyond that, the intervals stretch evenly as they do now.

## P23 · Posts and playlists study

Waits for nothing. Report before P25 and P26 fix their readers.

- [ ] Read one public Posts tab and one public playlist once. Record the renderers, page sizes, and continuation shapes, and whether an image URL without its suffix is the same across two reads a day apart.
- [ ] Record whether a signed-in Posts read lists both public and members-only posts, so a channel with a membership needs only one of the two reads.

## P24 · Records

Waits for approval of the proposed decisions. Owns `crates/fermata-core/src/archive/` and the Workspace schema. Review with `thermos`.

- [ ] Write, scan, and index `post.json` and `playlist.json` with their histories. Report damage and duplicates as for items.
- [ ] Migrate the Workspace from schema 7 without reading the Archive twice.
- [ ] `mise run check:archive` covers a crash at each step of saving a post with images, an edited post, and a reordered playlist.

## P25 · Post collection

Waits for P24. Owns a new `crates/fermata-core/src/youtube/posts/`.

- [ ] Collect, compare, and save posts as [Posts](#posts) describes, on the [cadence](#request-budget).
- [ ] Unit check with generated pages: a replaced image with the same count, a removed image, a poll count change, a suffix change, an unknown attachment, a repost, a deleted post, a signed-out read after a signed-in one, and an exit between two images.

## P26 · Playlist following

Waits for P24. Owns a new `crates/fermata-core/src/youtube/playlists/`. Reuses the playlist reader in [playlist.rs](../crates/fermata-core/src/youtube/catalog/playlist.rs).

- [ ] Follow a playlist by URL or from a channel's Playlists tab, and record it as [Playlists](#playlists) describes.
- [ ] Save added entries when the playlist's switch is on, through the job queue and its retries. A video that another playlist or a rule already queued is saved once.
- [ ] Unit check with generated pages: a reorder, a duplicate video, one of two duplicates removed, a failed second page, a recommendation continuation, a private entry that returns, and an uploader that is registered later.

## P27 · Screens

Waits for P25 and P26. Follows the [design rules](design.md). Keep text on screen to a minimum.

- [ ] A Posts tab on the channel, with images, the members mark, and earlier revisions of an edited post.
- [ ] A playlist screen in the saved order, with unavailable entries dimmed and earlier orders by date.
- [ ] Posts and playlists in search, read from the Workspace index only.

## R4 acceptance

Run once before tagging R4, on a packaged build with a fresh profile and a disposable Archive.

- [ ] Against the local server: remove a post image and reorder a playlist. Offline, the image and the previous order are still there.
- [ ] Two playlists and one channel list the same video. It has one owner, one item, and one media file.
- [ ] Open a backup under a different root in a fresh Workspace. Posts, revisions, playlists, and their orders are all there.
- [ ] Review every R4 screen with the user.
