import { createContext, createEffect, createSignal } from "solid-js";
import type { ChatPictures, ItemId } from "../../desktop/bindings";

export interface ChatPictureSource {
  /** The pictures that the Archive keeps for the item's chat. */
  kept(item: ItemId): Promise<ChatPictures>;
  /** Tells of each picture kept from now on, until the returned function is called. */
  listen(listener: (added: ChatPictures) => void): () => void;
  url(channel: ChatPictures["channel"], file: string): string;
}

/** The address of each picture that is kept, by its ID. */
export type PictureUrls = ReadonlyMap<string, string>;

export const PictureUrlsContext = createContext<() => PictureUrls>(() => new Map());

/** The pictures of the item's chat as they are kept, one after another while it plays. */
export function createChatPictures(
  of: () => { item: ItemId; source: ChatPictureSource },
): () => PictureUrls {
  const [urls, setUrls] = createSignal<PictureUrls>(new Map());
  createEffect(of, ({ item, source }) => {
    let current = true;
    // An ID names the same picture in every channel.
    function add({ channel, kept }: ChatPictures) {
      if (!current || !kept.length) return;
      setUrls((urls) => {
        const next = new Map(urls);
        for (const { id, file } of kept) next.set(id, source.url(channel, file));
        return next;
      });
    }
    const stop = source.listen(add);
    // Without them the chat shows names.
    source.kept(item).then(add, () => undefined);
    return () => {
      current = false;
      stop();
    };
  });
  return urls;
}
