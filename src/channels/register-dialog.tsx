import { createSignal, Show } from "solid-js";
import type { ChannelId, ChannelLookupDto } from "../desktop/bindings";
import { Dialog, CancelButton } from "../ui/components/dialog";
import { Button } from "../ui/components/button";
import { Field } from "../ui/components/field";
import { Segmented } from "../ui/components/segmented";
import { Alert } from "../ui/components/alert";
import { YoutubeLookup } from "./youtube-lookup";
import type { ChannelsSource } from "./source";
import styles from "./channels-app.module.css";

export function RegisterChannelDialog(props: {
  source: ChannelsSource;
  onClose: () => void;
  onVisit: (id: ChannelId) => void;
}) {
  const [mode, setMode] = createSignal<"youtube" | "local">("youtube");
  const [name, setName] = createSignal("");
  const [resolved, setResolved] = createSignal<ChannelLookupDto>();
  const [busy, setBusy] = createSignal(false);
  const [problem, setProblem] = createSignal<string>();
  const ready = () => mode() === "local" || !!resolved();
  function select(result?: ChannelLookupDto) {
    setResolved(result);
    setName(result?.name ?? "");
    setProblem(undefined);
  }
  async function register() {
    if (!ready() || !name().trim() || busy()) return;
    setBusy(true);
    try {
      const channel = await props.source.register(name().trim(), resolved()?.source ?? null);
      props.onVisit(channel.id);
    } catch (error) {
      setProblem(String(error));
      setBusy(false);
    }
  }
  return (
    <Dialog
      open
      title="채널 추가"
      onOpenChange={(open) => {
        if (!open && !busy()) props.onClose();
      }}
      actions={
        <>
          <CancelButton />
          <Button
            variant="primary"
            disabled={!ready() || !name().trim() || busy()}
            onClick={() => void register()}
          >
            등록
          </Button>
        </>
      }
    >
      <div class={styles.form}>
        <Segmented
          label="채널 유형"
          value={mode()}
          options={[
            { value: "youtube", label: "YouTube 채널" },
            { value: "local", label: "로컬 채널" },
          ]}
          onChange={(value) => {
            if (!busy()) {
              setMode(value);
              select();
            }
          }}
        />
        <Show when={mode() === "youtube"}>
          <YoutubeLookup
            source={props.source}
            disabled={busy()}
            onResult={select}
            onVisit={props.onVisit}
          />
        </Show>
        <Show when={ready()}>
          <Field
            label="표시 이름"
            value={name()}
            disabled={busy()}
            onValueChange={setName}
            onKeyDown={(event: KeyboardEvent) => {
              if (event.key === "Enter" && !event.isComposing) void register();
            }}
          />
        </Show>
        <Show when={problem()}>
          {(message) => (
            <Alert tone="danger" title="채널을 등록하지 못했어요">
              {message()}
            </Alert>
          )}
        </Show>
      </div>
    </Dialog>
  );
}
