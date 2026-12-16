import { createSignal } from "solid-js";
import type { ChannelDetailDto } from "../desktop/bindings";
import { Dialog, CancelButton } from "../ui/components/dialog";
import { Button } from "../ui/components/button";
import { Field } from "../ui/components/field";
import type { ChannelsSource } from "./source";
import styles from "./channels-app.module.css";

export function RenameDialog(props: {
  source: ChannelsSource;
  channel: ChannelDetailDto;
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
          error={problem()}
          disabled={busy()}
          onValueChange={setDraft}
          onKeyDown={(event: KeyboardEvent) => {
            if (event.key === "Enter" && !event.isComposing) void rename();
          }}
        />
      </div>
    </Dialog>
  );
}
