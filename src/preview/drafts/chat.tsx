import { createEffect, createSignal, For, onSettled, Show } from "solid-js";
import { Button, IconButton } from "../../ui/components/button";
import { Icon } from "../../ui/components/icon";
import { Popover } from "../../ui/components/popover";
import styles from "./chat.module.css";
import type { Playback } from "./playback";
import { chatTranslated, hasModel, setChatTranslated, setHasModel } from "./preferences";
import { chat, type ChatMessage } from "./watch-fixtures";
import panel from "./watch-panel.module.css";

/** Seconds between two messages. */
const pace = 3;
/** The recording starts with people already waiting. */
const waiting = 16;
const kept = 60;

/** Grows with the position and scrolls along, until the user scrolls up to read. */
export function Chat(props: { playback: Playback }) {
  const [following, setFollowing] = createSignal(true);
  const last = () => waiting + Math.floor(props.playback.position() / pace);
  const messages = () =>
    Array.from({ length: Math.min(last(), kept) }, (_, index) => {
      const number = Math.max(last() - kept, 0) + index;
      return { number, message: chat[number % chat.length] };
    });
  let end: HTMLElement | undefined;
  const scroller = () => end?.closest("[role='tabpanel']");

  function showLast() {
    setFollowing(true);
    scroller()?.scrollTo({ top: scroller()!.scrollHeight });
  }

  createEffect(
    () => following() && last(),
    (follows) => {
      if (follows) scroller()?.scrollTo({ top: scroller()!.scrollHeight });
    },
  );
  onSettled(() => {
    const list = scroller();
    if (!list) return;
    const look = () => setFollowing(list.scrollHeight - list.scrollTop - list.clientHeight < 24);
    list.addEventListener("scroll", look);
    return () => list.removeEventListener("scroll", look);
  });

  return (
    <>
      <div class={panel.view}>
        <TranslateButton />
      </div>
      <ul class={[styles.chat, styles.besideButton]}>
        <For each={messages()} keyed={(entry) => entry.number}>
          {(entry) => <Message message={entry().message} />}
        </For>
      </ul>
      <span ref={(element) => (end = element)} />
      <Show when={!following()}>
        <div class={styles.back}>
          <Button variant="glass" size="sm" icon="arrowDown" onClick={showLast}>
            현재 재생 위치로
          </Button>
        </div>
      </Show>
    </>
  );
}

/** The messages alone, for a place without the controls of the panel. */
export function ChatMessages() {
  return (
    <ul class={styles.chat}>
      <For each={chat}>{(message) => <Message message={message} />}</For>
    </ul>
  );
}

function Message(props: { message: ChatMessage }) {
  const text = () => (chatTranslated() && props.message.translation) || props.message.text;
  const original = () =>
    chatTranslated() && props.message.translation ? props.message.text : undefined;
  return (
    <Show
      when={props.message.paid ?? props.message.joined}
      fallback={
        <li>
          <span
            class={styles.author}
            data-role={props.message.role}
            data-tone={
              props.message.role === "moderator"
                ? "info"
                : props.message.role === "member"
                  ? "success"
                  : undefined
            }
          >
            {props.message.author}
            <Show when={props.message.role === "moderator"}>
              <span role="img" aria-label="관리자">
                <Icon name="moderator" size={13} />
              </span>
            </Show>
            <Show when={props.message.role === "member"}>
              <span role="img" aria-label="회원">
                <Icon name="members" size={13} />
              </span>
            </Show>
          </span>
          <span title={original()}>{text()}</span>
        </li>
      }
    >
      {(headline) => (
        <li class={styles.card} data-kind={props.message.paid ? "paid" : "joined"}>
          <p class={styles.headline}>
            {props.message.author}
            <span>{headline()}</span>
          </p>
          <Show when={props.message.text}>
            <p title={original()}>{text()}</p>
          </Show>
        </li>
      )}
    </Show>
  );
}

/** Asks before the first use, because the model takes space. */
function TranslateButton() {
  const label = () => (chatTranslated() ? "원문 보기" : "번역 보기");
  return (
    <Show
      when={hasModel()}
      fallback={
        <Popover
          title="채팅 번역"
          align="end"
          trigger={(trigger) => (
            <IconButton {...trigger} icon="translate" label="번역 보기" variant="glass" />
          )}
        >
          <div class={styles.model}>
            <p>번역 모델을 받아 두면 이 기기에서 채팅을 번역해요.</p>
            <dl>
              <dt>모델</dt>
              <dd>일본어 · 영어 → 한국어</dd>
              <dt>크기</dt>
              <dd>약 550MB</dd>
            </dl>
            <Button
              variant="primary"
              size="sm"
              onClick={async () => {
                await new Promise((resolve) => setTimeout(resolve, 1200));
                setHasModel(true);
                setChatTranslated(true);
              }}
            >
              다운로드
            </Button>
          </div>
        </Popover>
      }
    >
      <IconButton
        icon="translate"
        label={label()}
        variant="glass"
        active={chatTranslated()}
        onClick={() => setChatTranslated(!chatTranslated())}
      />
    </Show>
  );
}
