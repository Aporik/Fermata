import type {
  ArtistRank,
  ChannelCount,
  ChannelId,
  ChannelSinging,
  Insights,
  LibraryItem,
  Performance,
  Song,
  SongLink_Serialize,
  SongRank,
  SongStream,
  Trend,
} from "../desktop/bindings";
import type { LibrarySource } from "../library/source";
import { fold } from "../organize/fold";

/** An unlinked song, keyed close to how the app normalizes titles and artists. */
export function previewSong(title: string, artist: string | null): Song {
  const key = (text: string) => fold(text).replace(/[^\p{L}\p{N}]/gu, "");
  return { title, artist, key: `text:${key(title)}\u001f${key(artist ?? "")}` };
}

/** A linked song, keyed by its link. */
export function linkedSong(link: SongLink_Serialize): Song {
  return { title: link.title, artist: link.artist, key: `${link.kind}:${link.id}` };
}

/** A made-up performance: the item, its start and its songs. */
export interface SungLine {
  item: LibraryItem;
  start: number | null;
  songs: Song[];
}

/**
 * A made-up line's times and where it plays. Its time places on the item's clock through saved
 * media, and on a YouTube video's own seconds, as a comment time does.
 */
export function placed(
  item: LibraryItem,
  at: number | null,
): Pick<Performance, "start" | "remote" | "play"> {
  const saved = item.media === "saved";
  const online = item.source?.provider === "youtube";
  return {
    start: saved ? at : null,
    remote: online ? at : null,
    play: at === null ? null : saved ? "local" : online ? "online" : null,
  };
}

const DAY = 86_400_000;

function dayOf(item: LibraryItem): number | undefined {
  const published = item.published;
  if (!published || published.precision === "approximate") return undefined;
  const at = published.precision === "exact" ? published.at : published.on;
  return Math.floor((Date.now() - Date.parse(at)) / DAY);
}

function trendOf(lines: SungLine[]): Trend {
  const trend: Trend = { days: Array.from({ length: 30 }, () => 0), recent: 0, previous: 0 };
  for (const line of lines) {
    const ago = dayOf(line.item);
    if (ago === undefined || ago < 0) continue;
    if (ago < 30) {
      trend.days[29 - ago] += 1;
      trend.recent += 1;
    } else if (ago < 60) trend.previous += 1;
  }
  return trend;
}

function distinct(songs: Song[]) {
  return songs.filter((song, index) => songs.findIndex((o) => o.key === song.key) === index);
}

function ranks(lines: SungLine[]): SongRank[] {
  const found = new Map<string, { song: Song; lines: SungLine[] }>();
  for (const line of lines)
    for (const song of distinct(line.songs)) {
      const entry = found.get(song.key) ?? { song, lines: [] };
      entry.lines.push(line);
      found.set(song.key, entry);
    }
  return [...found.values()]
    .map(({ song, lines: sung }): SongRank => {
      const channels = [...new Map(sung.map((l) => [l.item.channel, l.item])).values()];
      const trend = trendOf(sung);
      return {
        key: song.key,
        title: song.title,
        artist: song.artist,
        count: sung.length,
        channels: channels.length,
        only:
          channels.length === 1 ? { id: channels[0].channel, name: channels[0].channelName } : null,
        recent: trend.recent,
        previous: trend.previous,
        last: sung[0]?.item.published?.precision === "exact" ? sung[0].item.published.at : null,
      };
    })
    .sort((a, b) => b.count - a.count);
}

function artists(lines: SungLine[]): ArtistRank[] {
  const found = new Map<string, ArtistRank & { keys: Set<string> }>();
  for (const line of lines)
    for (const song of distinct(line.songs)) {
      if (!song.artist) continue;
      const entry = found.get(song.artist) ?? {
        name: song.artist,
        count: 0,
        songs: 0,
        keys: new Set(),
      };
      entry.count += 1;
      entry.keys.add(song.key);
      entry.songs = entry.keys.size;
      found.set(song.artist, entry);
    }
  return [...found.values()]
    .map(({ name, count, songs }) => ({ name, count, songs }))
    .sort((a, b) => b.count - a.count);
}

function singing(items: LibraryItem[], lines: SungLine[], channel: ChannelId): ChannelSinging {
  const own = items.filter((item) => item.channel === channel);
  const sung = lines.filter((line) => line.item.channel === channel);
  const analyzed = own.filter((item) => item.media === "saved");
  return {
    channel: { id: channel, name: own[0]?.channelName ?? channel },
    items: own.length,
    sung: new Set(sung.map((line) => line.item.id)).size,
    performances: sung.reduce((sum, line) => sum + distinct(line.songs).length, 0),
    songs: new Set(sung.flatMap((line) => line.songs.map((song) => song.key))).size,
    singing: analyzed.length * 1260,
    analyzed: analyzed.reduce((sum, item) => sum + (item.durationSeconds ?? 0), 0),
  };
}

/** Song pages and statistics counted from `lines`, newest first, as the app counts them. */
export function songStats(
  items: LibraryItem[],
  lines: SungLine[],
): Pick<LibrarySource, "song" | "insights" | "channelSongs"> {
  return {
    song: async (key) => {
      const sung = lines.filter((line) => line.songs.some((song) => song.key === key));
      const song = sung[0]?.songs.find((candidate) => candidate.key === key);
      if (!song) return null;
      const streams: SongStream[] = [];
      for (const line of sung) {
        let stream = streams.find((candidate) => candidate.item.id === line.item.id);
        if (!stream) {
          stream = { item: structuredClone(line.item), performances: [] };
          streams.push(stream);
        }
        stream.performances.push({
          key: { kind: "line", snapshot: "preview", line: lines.indexOf(line) },
          ...placed(line.item, line.start),
          songs: structuredClone(line.songs),
        });
      }
      const channels = new Map<ChannelId, ChannelCount>();
      for (const line of sung) {
        const count = channels.get(line.item.channel) ?? {
          channel: { id: line.item.channel, name: line.item.channelName },
          count: 0,
        };
        count.count += 1;
        channels.set(line.item.channel, count);
      }
      const dated = streams.filter((stream) => stream.item.published !== null);
      return {
        key,
        title: song.title,
        artist: song.artist,
        length: key.startsWith("text:") ? null : 254,
        count: sung.length,
        channels: [...channels.values()].sort((a, b) => b.count - a.count),
        first: (dated.at(-1) ?? streams.at(-1)!).item.id,
        trend: trendOf(sung),
        streams,
      };
    },
    insights: async (): Promise<Insights> => {
      const songs = ranks(lines);
      const channels = [...new Set(items.map((item) => item.channel))]
        .map((channel) => singing(items, lines, channel))
        .filter((channel) => channel.performances > 0 || (channel.analyzed ?? 0) > 0);
      return {
        songs,
        trending: songs.filter((song) => song.recent > 0).slice(0, 10),
        artists: artists(lines),
        channels,
      };
    },
    channelSongs: async (channel) => {
      const own = lines.filter((line) => line.item.channel === channel);
      const songs = ranks(own);
      return {
        singing: singing(items, lines, channel),
        songs,
        trending: songs.filter((song) => song.recent > 0).slice(0, 10),
        artists: artists(own),
      };
    },
  };
}
