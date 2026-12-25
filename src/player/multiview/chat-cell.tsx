import { createMemo, createSignal, Errored, Loading, Match, Show, Switch } from "solid-js";
import type { VersionId } from "../../desktop/bindings";
import { Button, IconButton } from "../../ui/components/button";
import { Menu, MenuGroup, MenuRadio } from "../../ui/components/menu";
import { SidePanel } from "../../ui/layout/side-panel";
import { shownTheme } from "../../ui/theme";
import { ChatTab } from "../chat/chat-panel";
import { createChatPictures, PictureUrlsContext } from "../chat/pictures";
import type { PlayerSource } from "../source";
import { Frame } from "./frame";
import { multiview, type Chat, type Entry } from "./multiview";
import styles from "./multiview-screen.module.css";

/** The chat of one video on the stage, which follows that video's cell. */
export function ChatCell(props: {
  chat: Chat;
  source: PlayerSource;
  /** Where the video is, in its own seconds. */
  position: number;
}) {
  const video = () => multiview.entries().find((entry) => entry.id === props.chat.of);
  const [load, setLoad] = createSignal(1);
  return (
    <Frame
      id={props.chat.id}
      title={`${video()?.title ?? ""} 채팅`}
      start={
        <span class={styles.chatOf}>
          <Menu
            trigger={(trigger) => (
              <Button {...trigger} variant="ghost" size="sm" trailingIcon="chevronDown">
                <span class={styles.chatTitle}>{video()?.title}</span>
              </Button>
            )}
          >
            <MenuGroup label="채팅을 볼 영상">
              <MenuRadio
                value={props.chat.of}
                options={multiview.entries().map(({ id, title }) => ({ value: id, label: title }))}
                onChange={(of) => multiview.setChatOf(props.chat.id, of)}
              />
            </MenuGroup>
          </Menu>
        </span>
      }
      buttons={
        <>
          <Show when={video()?.online}>
            <IconButton
              icon="refresh"
              label="새로고침"
              size="sm"
              onClick={() => setLoad((count) => count + 1)}
            />
          </Show>
          <IconButton
            icon="close"
            label="채팅 닫기"
            size="sm"
            onClick={() => multiview.removeChat(props.chat.id)}
          />
        </>
      }
    >
      <div class={styles.chat}>
        <Switch fallback={<None />}>
          <Match when={video()?.live && video()?.online}>
            {(online) => (
              <Show when={`${load()} ${online()}`} keyed>
                {(_load) => <LiveChat video={online()} />}
              </Show>
            )}
          </Match>
          <Match when={!video()?.online && video()}>
            {(saved) => (
              <Errored fallback={<None />}>
                <Loading>
                  <SavedChat entry={saved()} source={props.source} position={props.position} />
                </Loading>
              </Errored>
            )}
          </Match>
        </Switch>
      </div>
    </Frame>
  );
}

const None = () => <p class={styles.noChat}>채팅이 없어요.</p>;

/** The chat that is saved with an item, at the position of its cell. */
function SavedChat(props: { entry: Entry; source: PlayerSource; position: number }) {
  const opened = createMemo(async () => {
    const item = props.entry.id;
    const { source } = props;
    const version: VersionId | null = (await source.playable(item)).version;
    const found = version === null ? null : await source.chat.open(item, version);
    return found && { item, map: found.map };
  });
  const pictures = createChatPictures(() => ({
    item: props.entry.id,
    source: props.source.chat.pictures,
  }));
  const [empty, setEmpty] = createSignal<string>();
  return (
    <Show when={opened()} fallback={<None />}>
      {(chat) => (
        <Show when={empty() !== chat().item} fallback={<None />}>
          <PictureUrlsContext value={pictures}>
            <SidePanel
              framed
              label="채팅"
              tabs={[{ value: "chat", label: "채팅" }]}
              value="chat"
              onChange={() => undefined}
            >
              <ChatTab
                value="chat"
                item={chat().item}
                map={chat().map}
                position={props.position}
                source={props.source.chat}
                onEmpty={() => setEmpty(chat().item)}
                onFail={() => setEmpty(chat().item)}
              />
            </SidePanel>
          </PictureUrlsContext>
        </Show>
      )}
    </Show>
  );
}

/**
 * YouTube's own chat page of a broadcast on air. The window's own WebView2 profile keeps it signed
 * out, so it only reads.
 */
function LiveChat(props: { video: string }) {
  const src = () =>
    `https://www.youtube.com/live_chat?${new URLSearchParams({
      v: props.video,
      embed_domain: location.hostname,
      dark_theme: shownTheme() === "dark" ? "1" : "0",
    })}`;
  return (
    <iframe
      title="YouTube 채팅"
      src={src()}
      sandbox="allow-scripts allow-same-origin"
      referrerpolicy="strict-origin-when-cross-origin"
    />
  );
}
