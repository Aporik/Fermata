import { createMemo, createSignal, Show } from "solid-js";
import type { ChatOpened, ClockSpan, ItemId, VersionId } from "../../desktop/bindings";
import { ChatTab, createChat, type ChatStart } from "./chat-panel";
import { LiveChatTab, type LiveSpot } from "./live-chat";
import { createOnlineChat, OnlineChatTab } from "./online-chat";
import type { ChatSource } from "./source";

export type ItemChat = ReturnType<typeof createItemChat>;

/** The chat of what the page plays: collected so far, saved, or read from YouTube. */
export function createItemChat(options: {
  item: () => ItemId;
  source: () => ChatSource;
  /** The saved version that plays. */
  version: () => VersionId | null;
  /** The broadcast is on, so its chat is still collected. */
  airing: () => boolean;
  /** The broadcast plays online. */
  remote: () => boolean;
  /** The panel is open. */
  visible: () => boolean;
}) {
  const { item, source, airing } = options;
  const saved = createChat(() => ({
    item: item(),
    version: options.version(),
    source: source(),
  }));
  const online = createOnlineChat({
    item: createMemo(() => (options.remote() ? item() : null)),
    source: () => source().online,
    visible: options.visible,
  });
  /** What the saved chat shows first, where the live chat was. */
  const [start, setStart] = createSignal<ChatStart>();
  let spot: (() => LiveSpot) | undefined;
  return {
    item,
    source,
    airing,
    saved,
    online,
    start,
    exists: () => airing() || !!saved.chat() || !!online.chat(),
    /** Where the person is in the live chat. */
    spot: () => spot?.(),
    onSpot: (found: () => LiveSpot) => {
      spot = found;
    },
    /** Goes on in the saved chat of `version`, from `start`. */
    take(opened: ChatOpened | null, version: VersionId, start: ChatStart | undefined) {
      setStart(start);
      saved.take(opened, version);
    },
  };
}

export function ItemChatTab(props: {
  /** The tab's value in its `SidePanel`. */
  value: string;
  chat: ItemChat;
  /** The clock of a recorded broadcast, in place of the saved chat's own. */
  map: ClockSpan[] | undefined;
  position: number;
  /** The tab is in view. Online chat is read only then. */
  open: boolean;
}) {
  return (
    <>
      <Show when={props.chat.airing()}>
        <LiveChatTab
          value={props.value}
          item={props.chat.item()}
          source={props.chat.source().live}
          onSpot={props.chat.onSpot}
        />
      </Show>
      <Show when={!props.chat.airing() && props.chat.saved.chat()}>
        {(found) => (
          <ChatTab
            value={props.value}
            item={props.chat.item()}
            map={props.map ?? found().map}
            position={props.position}
            source={props.chat.source()}
            start={props.chat.start()}
            onEmpty={props.chat.saved.close}
            onFail={props.chat.saved.close}
          />
        )}
      </Show>
      <Show when={props.open && props.chat.online.chat()}>
        {(found) => (
          <OnlineChatTab
            value={props.value}
            item={props.chat.item()}
            chat={found()}
            position={props.position}
            source={props.chat.source().online}
            onEmpty={props.chat.online.close}
          />
        )}
      </Show>
    </>
  );
}
