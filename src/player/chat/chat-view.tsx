import type { JSX } from "@solidjs/web";
import { createEffect, For, Repeat, Show, useContext } from "solid-js";
import type { ChatBadge, ChatMessage, ChatMode, ChatRun } from "../../desktop/bindings";
import { Button } from "../../ui/components/button";
import { Icon } from "../../ui/components/icon";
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
import styles from "./chat.module.css";

const chatModes: { value: ChatMode; label: string }[] = [
  { value: "original", label: "원문" },
  { value: "korean", label: "한국어" },
  { value: "both", label: "원문+한국어" },
];

/** The chat tab of a saved video and of a broadcast that is still recorded. */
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
      <Show
        when={props.ready}
        fallback={
          <div class={styles.skeletons} role="status" aria-label="채팅 불러오는 중">
            <Repeat count={8}>{() => <span />}</Repeat>
          </div>
        }
      >
        <Show when={props.messages.length > 0} fallback={props.empty}>
          <div class={styles.view}>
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
      <SidePanelActions>
        <ModePopover
          label="채팅 번역"
          icon="translate"
          look={{ variant: "glass", size: "lg" }}
          modes={chatModes}
          mode={mode()}
          onChoose={(chosen) => translation.chooseChat(chosen)}
        />
      </SidePanelActions>
    </SidePanelTab>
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
  return (
    <Show
      when={kind().kind === "paid" || kind().kind === "membership"}
      fallback={
        <li data-message={props.message.id}>
          <Author name={props.message.author} badge={props.message.badge} />
          <Show when={received(kind())} fallback={<Text {...props} />}>
            {(text) => <span class={styles.received}>{noticeInKorean(text())}</span>}
          </Show>
        </li>
      }
    >
      <li class={styles.card} data-kind={kind().kind} data-message={props.message.id}>
        <p class={styles.headline}>
          {props.message.author}
          <Show when={amount(kind())}>{(paid) => <span>{paid()}</span>}</Show>
        </p>
        <Show when={headline(kind())}>
          {(text) => <p class={styles.note}>{noticeInKorean(text())}</p>}
        </Show>
        <Show when={props.message.runs.length > 0}>
          <p>
            <Text {...props} />
          </p>
        </Show>
      </li>
    </Show>
  );
}

function amount(kind: ChatMessage["kind"]) {
  return kind.kind === "paid" ? kind.amount : undefined;
}

function headline(kind: ChatMessage["kind"]) {
  return kind.kind === "membership" ? kind.headline : undefined;
}

function received(kind: ChatMessage["kind"]) {
  return kind.kind === "giftReceived" ? kind.headline : undefined;
}

function Author(props: { name: string; badge: ChatBadge | null }) {
  return (
    <span
      class={styles.author}
      data-role={props.badge ?? undefined}
      data-tone={
        props.badge === "moderator" ? "info" : props.badge === "member" ? "success" : undefined
      }
    >
      {props.name}
      <Show when={props.badge === "moderator"}>
        <span role="img" aria-label="관리자">
          <Icon name="moderator" size={13} />
        </span>
      </Show>
      <Show when={props.badge === "member"}>
        <span role="img" aria-label="회원">
          <Icon name="members" size={13} />
        </span>
      </Show>
    </span>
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
          <span class={styles.emoji}>{run.name}</span>
        )
      }
    </For>
  );
}
