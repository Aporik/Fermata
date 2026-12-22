import { Radio, RadioGroup, RadioIndicator } from "@ui-sdk/solid/radio";
import { createSignal, For, onSettled, Show } from "solid-js";
import type { ChannelId, ChannelLookupDto } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Avatar } from "../ui/components/avatar";
import { Button } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import { Field } from "../ui/components/field";
import { formatCount } from "../ui/format";
import type { ChannelsSource } from "./source";
import styles from "./youtube-lookup.module.css";

/** Finds a YouTube channel by address, handle, ID or name, and picks one of what it finds. */
export function YoutubeLookup(props: {
  source: ChannelsSource;
  /** The channel to link what is found to, which takes only what no channel has. */
  current?: ChannelId;
  disabled: boolean;
  onResult: (result: ChannelLookupDto | undefined) => void;
  onVisit: (id: ChannelId) => void;
}) {
  const [input, setInput] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [problem, setProblem] = createSignal<string>();
  const [found, setFound] = createSignal<ChannelLookupDto[]>();
  const [picked, setPicked] = createSignal<string | null>(null);
  const taken = (channel: ChannelLookupDto) => !!takenBy(channel, props.current);
  let disposed = false;
  // Counts what a late answer must match, since the person can edit the text meanwhile.
  let asked = 0;
  onSettled(() => () => {
    disposed = true;
  });
  function pick(channel?: ChannelLookupDto) {
    setPicked(channel?.source.id ?? null);
    props.onResult(channel);
  }
  function clear() {
    asked++;
    setBusy(false);
    setFound(undefined);
    setProblem(undefined);
    pick();
  }
  async function find() {
    const text = input().trim();
    if (busy() || props.disabled || !text) return;
    clear();
    const turn = asked;
    const late = () => disposed || turn !== asked;
    setBusy(true);
    try {
      const channels = await props.source.find(text);
      if (late()) return;
      setFound(channels);
      if (channels.length === 1 && !taken(channels[0])) pick(channels[0]);
    } catch (error) {
      if (!late()) setProblem(String(error));
    } finally {
      if (!late()) setBusy(false);
    }
  }
  return (
    <>
      <form
        class={styles.lookup}
        onSubmit={(event) => {
          event.preventDefault();
          void find();
        }}
      >
        <Field
          label="YouTube 채널"
          placeholder="채널 이름, 주소 또는 @핸들"
          autofocus
          autocomplete="off"
          spellcheck={false}
          value={input()}
          disabled={props.disabled}
          onValueChange={(value) => {
            setInput(value);
            clear();
          }}
        />
        <Button type="submit" disabled={!input().trim() || busy() || props.disabled}>
          {busy() ? "찾는 중" : "찾기"}
        </Button>
      </form>
      <Show when={problem()}>
        {(message) => (
          <Alert tone="danger" title="채널을 찾지 못했어요">
            <ErrorText error={message()} />
          </Alert>
        )}
      </Show>
      <Show when={found()}>
        {(channels) => (
          <Show
            when={channels().length}
            fallback={
              <p class={styles.none} role="status">
                맞는 채널이 없어요
              </p>
            }
          >
            <RadioGroup
              class={styles.found}
              aria-label="찾은 채널"
              value={picked()}
              disabled={props.disabled}
              onValueChange={(id) => pick(channels().find((channel) => channel.source.id === id))}
            >
              <For each={channels()}>
                {(channel) => (
                  <Found
                    channel={channel}
                    current={props.current}
                    onVisit={(id) => props.onVisit(id)}
                  />
                )}
              </For>
            </RadioGroup>
          </Show>
        )}
      </Show>
    </>
  );
}

/** The channel that keeps `found` from being picked. A kept one can be registered again. */
const takenBy = (found: ChannelLookupDto, linking?: ChannelId) =>
  found.owner && (linking || found.owner.registered) ? found.owner : undefined;

/** One channel to pick, or the way to the channel that already has it. */
function Found(props: {
  channel: ChannelLookupDto;
  current?: ChannelId;
  onVisit: (id: ChannelId) => void;
}) {
  const owner = () => takenBy(props.channel, props.current);
  const facts = () =>
    [
      props.channel.handle,
      props.channel.subscribers !== null && `구독자 ${formatCount(props.channel.subscribers)}명`,
    ]
      .filter(Boolean)
      .join(" · ");
  return (
    <div class={styles.row}>
      <Radio class={styles.channel} value={props.channel.source.id} disabled={!!owner()}>
        <span class={styles.dot}>
          <RadioIndicator />
        </span>
        <Avatar
          name={props.channel.name}
          image={props.channel.avatarDataUrl ?? undefined}
          size="md"
        />
        <span class={styles.who}>
          <strong>{props.channel.name}</strong>
          <span>{facts()}</span>
        </span>
      </Radio>
      <Show when={owner()}>
        {(owner) => (
          <Show
            when={owner().id !== props.current}
            fallback={<span class={styles.owned}>연결됨</span>}
          >
            <Button size="sm" onClick={() => props.onVisit(owner().id)}>
              {owner().registered ? "등록된 채널 보기" : "보관 중인 채널 보기"}
            </Button>
          </Show>
        )}
      </Show>
    </div>
  );
}
