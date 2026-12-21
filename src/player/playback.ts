import type { ItemId, Playable, VersionId } from "../desktop/bindings";
import type { OnlineMedia } from "./online/online";
import { liveProgram, type LiveProgram } from "./program";
import type { PlayerSource } from "./source";

/** How an item plays in the app, as Watch and song mode both decide it. */
export type Playback =
  /** On the item's clock, from its representative or a live item's bar. */
  | {
      on: "item";
      version: VersionId;
      media: { kind: "file"; src: string } | { kind: "program"; program: LiveProgram };
    }
  /** On the online video's own seconds. */
  | { on: "remote"; media: { kind: "online"; online: OnlineMedia } }
  /** The saved media seeks wrong in the app, so only the default player opens it. */
  | { on: "outside" };

/**
 * Where an item plays: from its saved media, else online. `online` asks for the online video even
 * where the item has media, and `live` for the broadcast itself, while it airs. `undefined` when
 * the item has neither.
 */
export function playbackOf(options: {
  item: ItemId;
  playable: Playable;
  source: PlayerSource;
  online: boolean;
  live?: boolean;
}): Playback | undefined {
  const { item, playable, source } = options;
  const video = playable.youtube;
  const version = playable.version;
  if (video !== null && (version === null || options.online || options.live))
    return {
      on: "remote",
      media: {
        kind: "online",
        online: { video, title: playable.title, source: source.online, live: options.live },
      },
    };
  if (version === null) return undefined;
  if (!playable.seekable) return { on: "outside" };
  return {
    on: "item",
    version,
    media: playable.program
      ? { kind: "program", program: liveProgram(item, playable.program, source) }
      : { kind: "file", src: source.mediaUrl(item, version) },
  };
}
