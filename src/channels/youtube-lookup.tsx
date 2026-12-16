import { createSignal, onSettled, Show } from "solid-js";
import type { ChannelId, ChannelLookupDto } from "../desktop/bindings";
import { Avatar } from "../ui/components/avatar";
import { Field } from "../ui/components/field";
import { Button } from "../ui/components/button";
import { Alert } from "../ui/components/alert";
import type { ChannelsSource } from "./source";
import styles from "./channels-app.module.css";

export function YoutubeLookup(props: {
  source: ChannelsSource;
  current?: ChannelId;
  disabled: boolean;
  onResult: (result: ChannelLookupDto | undefined) => void;
  onVisit: (id: ChannelId) => void;
}) {
  const [input, setInput] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [problem, setProblem] = createSignal<string>();
  const [result, setResult] = createSignal<ChannelLookupDto>();
  let disposed = false;
  onSettled(() => () => {
    disposed = true;
  });
  function update(next?: ChannelLookupDto) {
    setResult(next);
    props.onResult(next?.alreadyRegistered ? undefined : next);
    setProblem(undefined);
  }
  async function lookup() {
    if (busy() || props.disabled || !input().trim()) return;
    setBusy(true);
    update();
    try {
      const channel = await props.source.lookup(input().trim());
      if (!disposed) update(channel);
    } catch (error) {
      if (!disposed) setProblem(String(error));
    } finally {
      if (!disposed) setBusy(false);
    }
  }
  return (
    <>
      <form
        class={styles.lookup}
        onSubmit={(event) => {
          event.preventDefault();
          void lookup();
        }}
      >
        <Field
          label="YouTube 채널"
          placeholder="채널 URL, @핸들 또는 UC로 시작하는 ID"
          value={input()}
          disabled={busy() || props.disabled}
          onValueChange={(value) => {
            setInput(value);
            update();
          }}
        />
        <Button type="submit" disabled={!input().trim() || busy() || props.disabled}>
          {busy() ? "조회 중" : "조회"}
        </Button>
      </form>
      <Show when={problem()}>
        {(message) => (
          <Alert tone="danger" title="채널을 조회하지 못했어요">
            {message()}
          </Alert>
        )}
      </Show>
      <Show when={result()}>
        {(channel) => (
          <>
            <div class={styles.preview}>
              <Avatar
                name={channel().name}
                image={channel().avatarDataUrl ?? undefined}
                size="lg"
              />
              <div>
                <strong>{channel().name}</strong>
                <p>{channel().handle}</p>
                <p>{channel().source.id}</p>
              </div>
            </div>
            <Show when={channel().alreadyRegistered}>
              {(owner) => (
                <Alert
                  tone="warning"
                  title={
                    owner().id === props.current
                      ? "이미 이 채널에 연결된 소스예요."
                      : `‘${owner().name}’에 이미 연결된 소스예요.`
                  }
                  action={
                    <Show when={owner().id !== props.current}>
                      <Button size="sm" onClick={() => props.onVisit(owner().id)}>
                        채널 보기
                      </Button>
                    </Show>
                  }
                />
              )}
            </Show>
          </>
        )}
      </Show>
    </>
  );
}
