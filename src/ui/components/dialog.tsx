import {
  AlertDialog,
  AlertDialogBackdrop,
  AlertDialogClose,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogTitle,
  createConfirm,
} from "@ui-sdk/solid/alert-dialog";
import {
  Dialog as DialogRoot,
  DialogBackdrop,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
  DialogTrigger,
} from "@ui-sdk/solid/dialog";
import type { JSX } from "@solidjs/web";
import { Show, type ComponentProps } from "solid-js";
import { Button } from "./button";
import styles from "./dialog.module.css";

export function Dialog(props: {
  trigger: ComponentProps<typeof DialogTrigger>["render"];
  title: string;
  description?: string;
  /** Replaces the single close button. */
  actions?: JSX.Element;
  children?: JSX.Element;
}) {
  return (
    <DialogRoot>
      <DialogTrigger render={props.trigger} />
      <DialogBackdrop class={styles.backdrop} />
      <DialogContent class={styles.dialog}>
        <div class={styles.body}>
          <DialogTitle class={styles.title}>{props.title}</DialogTitle>
          <Show when={props.description}>
            <DialogDescription class={styles.description}>{props.description}</DialogDescription>
          </Show>
          {props.children}
          <div class={styles.actions}>
            {props.actions ?? (
              <DialogClose
                render={(close) => (
                  <Button {...close} variant="outline">
                    닫기
                  </Button>
                )}
              />
            )}
          </div>
        </div>
      </DialogContent>
    </DialogRoot>
  );
}

interface Question {
  title: string;
  description: string;
  confirmLabel: string;
  danger?: boolean;
}

/** Resolves `true` when the user agrees. Needs one `ConfirmDialog` near the app's root. */
export const confirm = createConfirm<Question>();

export function ConfirmDialog() {
  return (
    <AlertDialog controller={confirm.controller}>
      <AlertDialogBackdrop class={styles.backdrop} />
      <AlertDialogContent<Question> class={styles.dialog}>
        {(state) => (
          <div class={styles.body}>
            <AlertDialogTitle class={styles.title}>{state.payload?.title}</AlertDialogTitle>
            <AlertDialogDescription class={styles.description}>
              {state.payload?.description}
            </AlertDialogDescription>
            <div class={styles.actions}>
              <AlertDialogClose
                render={(close) => (
                  <Button {...close} variant="outline">
                    취소
                  </Button>
                )}
              />
              <AlertDialogClose
                value="confirm"
                render={(close) => (
                  <Button {...close} variant={state.payload?.danger ? "danger" : "primary"}>
                    {state.payload?.confirmLabel}
                  </Button>
                )}
              />
            </div>
          </div>
        )}
      </AlertDialogContent>
    </AlertDialog>
  );
}
