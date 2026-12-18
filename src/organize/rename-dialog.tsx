import { createSignal } from "solid-js";
import { Button } from "../ui/components/button";
import { CancelButton, Dialog } from "../ui/components/dialog";
import { Field } from "../ui/components/field";
import styles from "./organize.module.css";

export function RenameDialog(props: {
  name: string;
  onClose: () => void;
  onSave: (name: string) => void;
}) {
  const [draft, setDraft] = createSignal<string>();
  const name = () => (draft() ?? props.name).trim();
  function save() {
    if (!name()) return;
    if (name() !== props.name) props.onSave(name());
    props.onClose();
  }
  return (
    <Dialog
      open
      title="이름 변경"
      onOpenChange={(open) => !open && props.onClose()}
      actions={
        <>
          <CancelButton />
          <Button variant="primary" disabled={!name()} onClick={save}>
            저장
          </Button>
        </>
      }
    >
      <div class={styles.form}>
        <Field
          label="컬렉션 이름"
          value={draft() ?? props.name}
          onValueChange={setDraft}
          onKeyDown={(event: KeyboardEvent) => {
            if (event.key === "Enter" && !event.isComposing) save();
          }}
        />
      </div>
    </Dialog>
  );
}
