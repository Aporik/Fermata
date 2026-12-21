import { createEffect, createSignal, Show } from "solid-js";
import type { ItemId, OnlineChatKind } from "../../desktop/bindings";
import { SidePanelTab } from "../../ui/layout/side-panel";
import { ChatTab } from "./chat-panel";
import { ChatSkeleton } from "./chat-view";
import { LiveChatTab } from "./live-chat";
import type { OnlineChatSource } from "./source";

/** Looks again this long after YouTube could not be asked. */
const RETRY_MS = 60_000;

/**
 * The chat of the video that plays online, or `null` while none does or it has none. The page keeps
 * it open until `item` changes.
 */
export function createOnlineChat(item: () => ItemId | null, source: () => OnlineChatSource) {
  const [chat, setChat] = createSignal<OnlineChatKind | "looking" | null>(null);
  createEffect(
    () => ({ item: item(), source: source() }),
    ({ item, source }) => {
      setChat(item === null ? null : "looking");
      if (item === null) return;
      let current = true;
      let retrying: ReturnType<typeof setTimeout> | undefined;
      function look(item: ItemId) {
        source.open(item).then(
          (found) => {
            if (current) setChat(found);
          },
          () => {
            if (!current) return;
            setChat(null);
            retrying = setTimeout(look, RETRY_MS, item);
          },
        );
      }
      look(item);
      return () => {
        current = false;
        clearTimeout(retrying);
        source.close(item).catch(() => undefined);
      };
    },
  );
  return { chat, close: () => setChat(null) };
}

/** Reads on only while it is in the page, so the page shows it only while its tab is open. */
export function OnlineChatTab(props: {
  /** The tab's value in its `SidePanel`. */
  value: string;
  item: ItemId;
  chat: OnlineChatKind | "looking";
  position: number;
  source: OnlineChatSource;
  onEmpty: () => void;
}) {
  return (
    <>
      <Show when={props.chat === "looking"}>
        <SidePanelTab value={props.value}>
          <ChatSkeleton />
        </SidePanelTab>
      </Show>
      <Show when={props.chat === "live"}>
        <LiveChatTab value={props.value} item={props.item} source={props.source.live} />
      </Show>
      <Show when={props.chat === "replay"}>
        <ChatTab
          value={props.value}
          item={props.item}
          // The online video starts where the broadcast did.
          map={[]}
          position={props.position}
          source={props.source.replay}
          onEmpty={(failed) => {
            if (!failed) props.onEmpty();
          }}
        />
      </Show>
    </>
  );
}
