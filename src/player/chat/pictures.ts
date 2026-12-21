import { createContext, createEffect, createSignal } from "solid-js";
import type { ChatPicture, ChatPictures, ItemId } from "../../desktop/bindings";
import type { Follow } from "./follow";

export interface ChatPictureSource {
  /** The pictures that the Archive keeps for the item's chat. */
  kept(item: ItemId): Promise<ChatPictures>;
  /** Tells of each picture kept from now on, until the returned function is called. */
  listen(listener: (added: ChatPictures) => void): () => void;
  url(channel: ChatPictures["channel"], file: string): string;
}

/** The address of a picture that is kept. */
export type PictureUrl = (picture: ChatPicture | null | undefined) => string | undefined;

export const PictureUrlContext = createContext<PictureUrl>(() => undefined);

/** The pictures of the item's chat as they are kept, one after another while it plays. */
export function createChatPictures(options: {
  item: () => ItemId;
  source: () => ChatPictureSource;
  follow: Follow;
}): PictureUrl {
  const [urls, setUrls] = createSignal<ReadonlyMap<string, string>>(new Map());
  createEffect(
    () => ({ item: options.item(), source: options.source() }),
    ({ item, source }) => {
      let channel: ChatPictures["channel"] | undefined;
      let current = true;
      function add({ kept }: ChatPictures) {
        const of = channel;
        if (!kept.length || of === undefined) return;
        // A picture is taller than the name it replaces.
        options.follow.keep(() =>
          setUrls((urls) => {
            const next = new Map(urls);
            for (const { id, file } of kept) next.set(id, source.url(of, file));
            return next;
          }),
        );
      }
      const early: ChatPictures[] = [];
      const stop = source.listen((added) => {
        if (channel === undefined) early.push(added);
        else if (added.channel === channel) add(added);
      });
      source.kept(item).then(
        (found) => {
          if (!current) return;
          channel = found.channel;
          add(found);
          early.filter((added) => added.channel === channel).forEach(add);
        },
        // Without them the chat shows names.
        () => undefined,
      );
      return () => {
        current = false;
        stop();
        setUrls(new Map());
      };
    },
  );
  return (picture) => (picture ? urls().get(picture.id) : undefined);
}
