import type { ItemId, LibraryItem, Song, SongHit } from "../desktop/bindings";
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
    stream: stream.title,
    channel: stream.channel,
    image: stream.image,
  };
}

/** One entry per track of a stream's bar, titled as the bar shows it. */
export function trackEntries(stream: Stream, tracks: Track[], rows: Row[]): Entry[] {
  return tracks.map((track) => {
    const key = trackKey(track);
    const row = track.row ? rows.find((candidate) => rowKey(candidate.key) === key) : undefined;
    return entryOf(stream, key, track.title, row?.songs ?? []);
  });
}

/** One entry per found song line. */
export function lineEntries(
  hits: SongHit[],
  imageOf: (item: LibraryItem) => string | undefined,
): Entry[] {
  return hits.map((hit) =>
    entryOf(
      {
        item: hit.item.id,
        title: hit.item.title,
        channel: hit.item.channelName,
        image: imageOf(hit.item),
        online: false,
      },
      rowKey(hit.key),
      hit.songs.map((song) => song.title).join(" + "),
      hit.songs,
    ),
  );
}

/** Opens song mode on `entries`, playing `first`. */
export function listen(entries: Entry[], first = 0) {
  startQueue(entries, first);
  location.hash = "listen";
}
