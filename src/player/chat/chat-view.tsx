import type { JSX } from "@solidjs/web";
import { createEffect, For, Repeat, Show } from "solid-js";
import type { ChatBadge, ChatMessage, ChatRun } from "../../desktop/bindings";
import { Button } from "../../ui/components/button";
import { Icon } from "../../ui/components/icon";
import { SidePanelTab } from "../../ui/layout/side-panel";
import type { Follow } from "./follow";
import styles from "./chat.module.css";

/** The chat tab of a saved video and of a broadcast that is still recorded. */
export function ChatView(props: {
  /** The tab's value in its `SidePanel`. */
  value: string;
  follow: Follow;
  /** The first read landed. */
  ready: boolean;
  messages: ChatMessage[];
  /** Shows in place of the list while there are no messages. */
  empty?: JSX.Element;
  /** What the button that follows again leads to. */
  latest: string;
  onLatest: () => void;
}) {
  createEffect(
    () => ({ on: props.follow.following(), list: props.messages, ready: props.ready }),
    ({ on }) => {
      if (on) props.follow.settle();
    },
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
          <ul class={styles.chat}>
            <For each={props.messages} keyed={(message) => `${message.line}/${message.id}`}>
              {(message) => <Message message={message()} />}
            </For>
          </ul>
        </Show>
      </Show>
      <Show when={!props.follow.following()}>
        <div class={styles.back}>
          <Button variant="glass" size="sm" icon="arrowDown" onClick={() => props.onLatest()}>
            {props.latest}
          </Button>
        </div>
      </Show>
    </SidePanelTab>
  );
}

function Message(props: { message: ChatMessage }) {
  const kind = () => props.message.kind;
  return (
    <Show
      when={kind().kind !== "text"}
      fallback={
        <li data-message={props.message.id}>
          <Author name={props.message.author} badge={props.message.badge} />
          <Runs runs={props.message.runs} />
        </li>
      }
    >
      <li class={styles.card} data-kind={kind().kind} data-message={props.message.id}>
        <p class={styles.headline}>
          {props.message.author}
          <Show when={amount(kind())}>{(paid) => <span>{paid()}</span>}</Show>
        </p>
        <Show when={headline(kind())}>{(text) => <p class={styles.note}>{text()}</p>}</Show>
        <Show when={props.message.runs.length > 0}>
          <p>
            <Runs runs={props.message.runs} />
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

function Runs(props: { runs: ChatRun[] }) {
  return (
    <For each={props.runs}>
      {(run) => (run.kind === "text" ? run.text : <span class={styles.emoji}>{run.name}</span>)}
    </For>
  );
}
