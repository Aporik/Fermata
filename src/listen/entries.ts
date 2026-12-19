import type { ItemId, LibraryItem, Song, SongHit, SongPage } from "../desktop/bindings";
import type { Row } from "../player/setlists/setlists";
import { artistsOf, rowKey, trackKey, type Track } from "../player/tracks";
import { startQueue, type Entry } from "./queue";

/** The stream a queued song is sung in. */
interface Stream {
  item: ItemId;
  title: string;
  channel: string | null;
  image?: string;
  /** Plays the online video even where the item has media. */
  online: boolean;
}

function entryOf(stream: Stream, key: string, title: string, songs: Song[]): Entry {
  return {
    item: stream.item,
    online: stream.online,
    key,
    title,
    artist: artistsOf(songs),
    songs,
    stream: stream.title,
    channel: stream.channel,
    image: stream.image,
  };
}

/** The titles of a line's songs, as one name. */
function titleOf(songs: Song[]) {
  return songs.map((song) => song.title).join(" + ");
}

/** One entry per track of a stream's bar, titled as the bar shows it. */
export function trackEntries(stream: Stream, tracks: Track[], rows: Row[]): Entry[] {
  return tracks.map((track) => {
    const key = trackKey(track);
    const row = track.row ? rows.find((candidate) => rowKey(candidate.key) === key) : undefined;
    return entryOf(stream, key, track.title, row?.songs ?? []);
  });
}

function streamOf(item: LibraryItem, imageOf: (item: LibraryItem) => string | undefined) {
  return {
    item: item.id,
    title: item.title,
    channel: item.channelName,
    image: imageOf(item),
  };
}

/** One entry per found song line. */
export function lineEntries(
  hits: SongHit[],
  imageOf: (item: LibraryItem) => string | undefined,
): Entry[] {
  return hits.map((hit) =>
    entryOf(
      { ...streamOf(hit.item, imageOf), online: hit.play === "online" },
      rowKey(hit.key),
      titleOf(hit.songs),
      hit.songs,
    ),
  );
}

/** One entry per performance of a song page that can play, in the page's order. */
export function performanceEntries(
  page: SongPage,
  imageOf: (item: LibraryItem) => string | undefined,
): Entry[] {
  return page.streams.flatMap((stream) =>
    stream.performances.flatMap((performance) =>
      performance.play === null
        ? []
        : [
            entryOf(
              { ...streamOf(stream.item, imageOf), online: performance.play === "online" },
              rowKey(performance.key),
              titleOf(performance.songs),
              performance.songs,
            ),
          ],
    ),
  );
}

/** Opens song mode on `entries`, playing `first`. */
export function listen(entries: Entry[], first = 0) {
  startQueue(entries, first);
  location.hash = "listen";
}
