import { createSignal, Show } from "solid-js";
import type { ChannelDetail } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Dialog, CancelButton } from "../ui/components/dialog";
import { Button } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import { Field } from "../ui/components/field";
import type { ChannelsSource } from "./source";
import styles from "./channels-app.module.css";

export function RenameDialog(props: {
  source: ChannelsSource;
  channel: ChannelDetail;
  onClose: () => void;
  onSaved: () => void;
}) {
  const [draft, setDraft] = createSignal<string>();
  const name = () => draft() ?? props.channel.name;
  const [busy, setBusy] = createSignal(false);
  const [problem, setProblem] = createSignal<string>();
  async function rename() {
    if (!name().trim() || busy()) return;
    setBusy(true);
    try {
      await props.source.rename(props.channel.id, name().trim());
      props.onSaved();
    } catch (error) {
      setProblem(String(error));
      setBusy(false);
    }
  }
  return (
    <Dialog
      open
      title="이름 변경"
      onOpenChange={(open) => {
        if (!open && !busy()) props.onClose();
      }}
      actions={
        <>
          <CancelButton />
          <Button
            variant="primary"
            disabled={!name().trim() || busy()}
            onClick={() => void rename()}
          >
            저장
          </Button>
        </>
      }
    >
      <div class={styles.form}>
        <Field
          label="표시 이름"
          value={name()}
          disabled={busy()}
          onValueChange={setDraft}
          onKeyDown={(event: KeyboardEvent) => {
            if (event.key === "Enter" && !event.isComposing) void rename();
          }}
        />
        <Show when={problem()}>
          {(message) => (
            <Alert tone="danger" title="이름을 바꾸지 못했어요">
              <ErrorText error={message()} />
            </Alert>
          )}
        </Show>
      </div>
    </Dialog>
  );
}
