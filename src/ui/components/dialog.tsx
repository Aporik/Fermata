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
import { Button, IconButton } from "./button";
import styles from "./dialog.module.css";

export function Dialog(props: {
  /** Leave it out when `open` controls the dialog, such as for one that a menu opens. */
  trigger?: ComponentProps<typeof DialogTrigger>["render"];
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  title: string;
  description?: string;
  wide?: boolean;
  /** Focuses the dialog itself, so reading starts at the top rather than on its first button. */
  focusContent?: boolean;
  /** Sits at the bottom right. Without it the dialog has a close button in its corner. */
  actions?: JSX.Element;
  children?: JSX.Element;
}) {
  return (
    <DialogRoot open={props.open} onOpenChange={(open) => props.onOpenChange?.(open)}>
      <Show when={props.trigger}>
        <DialogTrigger render={props.trigger} />
      </Show>
      <DialogBackdrop class={styles.backdrop} />
      <DialogContent
        class={styles.dialog}
        data-wide={props.wide ? "" : undefined}
        initialFocus={props.focusContent ? "content" : undefined}
      >
        <div class={styles.body}>
          <DialogTitle class={styles.title}>{props.title}</DialogTitle>
          <Show when={props.description}>
            <DialogDescription class={styles.description}>{props.description}</DialogDescription>
          </Show>
          {props.children}
          <Show
            when={props.actions}
            fallback={
              <span class={styles.close}>
                <DialogClose
                  render={(close) => <IconButton {...close} icon="close" label="닫기" />}
                />
              </span>
            }
          >
            {(actions) => <div class={styles.actions}>{actions()}</div>}
          </Show>
        </div>
      </DialogContent>
    </DialogRoot>
  );
}

/** Leaves a dialog without saving. Goes first in its `actions`. */
export function CancelButton() {
  return (
    <DialogClose
      render={(close) => (
        <Button {...close} variant="outline">
          취소
        </Button>
      )}
    />
  );
}

interface Question {
  title: string;
  description: string;
  /** A fact to weigh, such as how much space the files take. */
  detail?: string;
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
            <Show when={state.payload?.detail}>
              {(detail) => <p class={styles.detail}>{detail()}</p>}
            </Show>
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
