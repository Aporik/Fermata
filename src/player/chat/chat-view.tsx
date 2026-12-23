import type { JSX } from "@solidjs/web";
import { createEffect, createMemo, createSignal, For, Repeat, Show, useContext } from "solid-js";
import type {
  ChatColors,
  ChatMessage,
  ChatMode,
  ChatPicture,
  ChatRun,
} from "../../desktop/bindings";
import { Button } from "../../ui/components/button";
import { Icon } from "../../ui/components/icon";
import skeleton from "../../ui/components/skeleton.module.css";
import {
  createSharedTooltip,
  SharedTooltipContent,
  SharedTooltipText,
  type SharedTooltip,
} from "../../ui/components/tooltip";
import { SidePanelActions, SidePanelTab } from "../../ui/layout/side-panel";
import { ModePopover } from "../translation/mode-popover";
import { TranslationContext } from "../translation/translation";
import { splitEmoji } from "./emoji";
import type { Follow } from "./follow";
import { noticeInKorean } from "./notice";
import { PictureUrlsContext } from "./pictures";
import styles from "./chat.module.css";

const chatModes: { value: ChatMode; label: string }[] = [
  { value: "original", label: "원문" },
  { value: "korean", label: "한국어" },
  { value: "both", label: "원문+한국어" },
];

/** The chat tab of a video, saved or online, and of a broadcast that still runs. */
export function ChatView(props: {
  /** The tab's value in its `SidePanel`. */
  value: string;
  follow: Follow;
  /** The first read landed. */
  ready: boolean;
  messages: ChatMessage[];
  /** What replaces the runs of a message, once it is known. */
  korean: (message: ChatMessage) => ChatRun[] | undefined;
  /** Shows in place of the list while there are no messages. */
  empty?: JSX.Element;
  /** What the button that follows again leads to. */
  latest: string;
  onLatest: () => void;
}) {
  let rows: HTMLUListElement | undefined;
  createEffect(
    () => ({ on: props.follow.following(), list: props.messages, ready: props.ready }),
    ({ on }, before) => {
      if (!on) return;
      props.follow.settle();
      if (rows && before?.on) props.follow.arrive(rows, before.list.at(-1)?.id);
    },
  );
  const translation = useContext(TranslationContext);
  const mode = translation.chatMode;
  const originals = createSharedTooltip();
  const pictures = useContext(PictureUrlsContext);
  // A picture is taller than what stands for it.
  createEffect(
    () => pictures(),
    () => props.follow.settle(),
  );
  createEffect(
    () => mode(),
    () => props.follow.settle(),
  );
  return (
    <SidePanelTab
      value={props.value}
      keepMounted
      ref={props.follow.attach}
      onScroll={props.follow.look}
    >
      <Show when={props.ready} fallback={<ChatSkeleton />}>
        <Show when={props.messages.length > 0} fallback={props.empty}>
          <div class={styles.view}>
            <div class={styles.clear} />
            <ul ref={(element) => (rows = element)} class={styles.chat}>
              <For each={props.messages} keyed={(message) => `${message.line}/${message.id}`}>
                {(message) => (
                  <Message
                    message={message()}
                    korean={mode() === "original" ? undefined : props.korean(message())}
                    both={mode() === "both"}
                    originals={originals}
                  />
                )}
              </For>
            </ul>
          </div>
        </Show>
      </Show>
      <SharedTooltipContent tooltip={originals} />
      <Show when={!props.follow.following()}>
        <div class={styles.back}>
          <Button variant="glass" size="sm" icon="arrowDown" onClick={() => props.onLatest()}>
            {props.latest}
          </Button>
        </div>
      </Show>
      <SidePanelActions top>
        <ModePopover
          label="채팅 번역"
          icon="translate"
          look={{ variant: "glass" }}
          modes={chatModes}
          mode={mode()}
          onChoose={(chosen) => translation.chooseChat(chosen)}
        />
      </SidePanelActions>
    </SidePanelTab>
  );
}

export function ChatSkeleton() {
  return (
    <div class={[styles.skeletons, skeleton.place]} role="status" aria-label="채팅 불러오는 중">
      <Repeat count={8}>{() => <span />}</Repeat>
    </div>
  );
}

interface Translated {
  korean: ChatRun[] | undefined;
  /** The original stays above the Korean instead of in a tooltip. */
  both: boolean;
  originals: SharedTooltip;
}

function Message(props: Translated & { message: ChatMessage }) {
  const kind = () => props.message.kind;
  const paid = () => paidOf(kind());
  return (
    <Show
      when={kind().kind === "paid" || kind().kind === "membership"}
      fallback={
        <li data-message={props.message.id}>
          <Author message={props.message} />
          <Show when={received(kind())} fallback={<Text {...props} />}>
            {(text) => <span class={styles.received}>{noticeInKorean(text())}</span>}
          </Show>
        </li>
      }
    >
      <li
        class={styles.card}
        data-kind={kind().kind}
        data-message={props.message.id}
        style={cardColors(paid()?.colors)}
      >
        <div class={styles.lines}>
          <p class={styles.headline}>
            <span class={styles.name}>
              {props.message.author}
              <Marks message={props.message} />
            </span>
            <Show when={paid()}>{(paid) => <b>{paid().amount}</b>}</Show>
          </p>
          <Show when={headline(kind())}>
            {(text) => <p class={styles.note}>{noticeInKorean(text())}</p>}
          </Show>
          <Show when={props.message.runs.length > 0}>
            <p>
              <Text {...props} />
            </p>
          </Show>
        </div>
        <Picture picture={paid()?.sticker} label="" class={styles.sticker} />
      </li>
    </Show>
  );
}

const paidOf = (kind: ChatMessage["kind"]) => (kind.kind === "paid" ? kind : undefined);

/** YouTube's own colors of an amount, the same in light and dark. */
function cardColors(colors: ChatColors | null | undefined) {
  if (!colors) return undefined;
  return {
    background: colors.background,
    color: colors.text,
    "--name": colors.author,
    "--amount": colors.amount,
  };
}

function headline(kind: ChatMessage["kind"]) {
  return kind.kind === "membership" ? kind.headline : undefined;
}

function received(kind: ChatMessage["kind"]) {
  return kind.kind === "giftReceived" ? kind.headline : undefined;
}

function Author(props: { message: ChatMessage }) {
  const badge = () => props.message.badge;
  return (
    <span
      class={styles.author}
      data-role={badge() ?? undefined}
      data-tone={badge() === "moderator" ? "info" : badge() === "member" ? "success" : undefined}
    >
      {props.message.author}
      <Marks message={props.message} />
    </span>
  );
}

/** What stands behind an author's name: the moderator's shield and the channel's own badge. */
function Marks(props: { message: ChatMessage }) {
  return (
    <>
      <Show when={props.message.badge === "moderator"}>
        <span role="img" aria-label="관리자" class={styles.shield}>
          <Icon name="moderator" size={17} />
        </span>
      </Show>
      <Picture
        picture={props.message.memberBadge}
        label="회원"
        class={styles.badge}
        fallback={
          <Show when={props.message.badge === "member"}>
            <span role="img" aria-label="회원" class={styles.badge}>
              <Icon name="members" size={16} />
            </span>
          </Show>
        }
      />
    </>
  );
}

/** A picture that the Archive keeps, or what stands for it while it does not. */
function Picture(props: {
  picture: ChatPicture | null | undefined;
  label: string;
  class: string;
  fallback?: JSX.Element;
}) {
  const urls = useContext(PictureUrlsContext);
  const [broken, setBroken] = createSignal<string>();
  const shown = createMemo(() => {
    const found = props.picture ? urls().get(props.picture.id) : undefined;
    return found === broken() ? undefined : found;
  });
  return (
    <Show when={shown()} fallback={props.fallback}>
      {(src) => (
        <img
          class={props.class}
          src={src()}
          alt={props.label}
          draggable={false}
          onError={() => setBroken(shown())}
        />
      )}
    </Show>
  );
}

/** The message as it was written, in Korean, or both. */
function Text(props: Translated & { message: ChatMessage }) {
  return (
    <Show when={props.korean} fallback={<Runs runs={props.message.runs} />}>
      {(korean) => (
        <Show
          when={props.both}
          fallback={
            <SharedTooltipText tooltip={props.originals} label={textOf(props.message.runs)}>
              <Runs runs={korean()} />
            </SharedTooltipText>
          }
        >
          <Runs runs={props.message.runs} />
          <span class={styles.korean}>
            <Runs runs={korean()} />
          </span>
        </Show>
      )}
    </Show>
  );
}

const textOf = (runs: ChatRun[]) =>
  runs.map((run) => (run.kind === "text" ? run.text : run.name)).join("");

function Runs(props: { runs: ChatRun[] }) {
  return (
    <For each={props.runs}>
      {(run) =>
        run.kind === "text" ? (
          splitEmoji(run.text).map((part, index) =>
            index % 2 ? <span class={styles.glyph}>{part}</span> : part,
          )
        ) : (
          <Picture
            picture={run.picture}
            label={run.name}
            class={styles.picture}
            fallback={<span class={styles.emoji}>{run.name}</span>}
          />
        )
      }
    </For>
  );
}
