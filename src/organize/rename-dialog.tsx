import { createSignal } from "solid-js";
import { Button } from "../ui/components/button";
import { CancelButton, Dialog } from "../ui/components/dialog";
import { Field } from "../ui/components/field";
import styles from "./organize.module.css";

/** Stays mounted, so a menu can open it in the frame it closes. */
export function RenameDialog(props: {
  /** The name to change, while the dialog is open. */
  name: string | undefined;
  /** What is named. */
  label: string;
  onClose: () => void;
  onSave: (name: string) => void;
}) {
  const [draft, setDraft] = createSignal<string>();
  const name = () => (draft() ?? props.name ?? "").trim();
  function close() {
    setDraft(undefined);
    props.onClose();
  }
  function save() {
    if (!name()) return;
    if (name() !== props.name) props.onSave(name());
    close();
  }
  return (
    <Dialog
      open={props.name !== undefined}
      title="이름 변경"
      onOpenChange={(open) => !open && close()}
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
          label={props.label}
          value={draft() ?? props.name ?? ""}
          onValueChange={setDraft}
          onKeyDown={(event: KeyboardEvent) => {
            if (event.key !== "Enter" || event.isComposing) return;
            // The focus moves as the dialog closes, and the key would press what gets it.
            event.preventDefault();
            save();
          }}
        />
      </div>
    </Dialog>
  );
}
