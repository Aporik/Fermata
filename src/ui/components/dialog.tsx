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
import { For, onSettled, Show, type ComponentProps } from "solid-js";
import { Button, IconButton } from "./button";
import styles from "./dialog.module.css";

/**
 * Stops development when a dialog opens over another one. Settings and a `Viewer` fill the window
 * like a screen, so a dialog may open over them.
 */
function Alone() {
  onSettled(() => {
    if (import.meta.env.DEV && document.querySelectorAll("[data-dialog][data-open]").length > 1)
      throw new Error("A dialog opened over another. Swap the page inside the first one instead.");
  });
  return null;
}

/** For another step, change `title`, `actions` and the children, as `ApiDialog` does. */
export function Dialog(props: {
  /** Leave it out when `open` controls the dialog, such as for one that a menu opens. */
  trigger?: ComponentProps<typeof DialogTrigger>["render"];
  open?: boolean;
  /** `reason` is how it closes, such as `outside-press`. */
  onOpenChange?: (open: boolean, reason: string) => void;
  title: string;
  description?: string;
  wide?: boolean;
  /** Sits at the bottom right. Without it the dialog has a close button in its corner. */
  actions?: JSX.Element;
  children?: JSX.Element;
}) {
  return (
    <DialogRoot
      open={props.open}
      onOpenChange={(open, { reason }) => props.onOpenChange?.(open, reason)}
    >
      <Show when={props.trigger}>
        <DialogTrigger render={props.trigger} />
      </Show>
      <DialogBackdrop class={styles.backdrop} />
      <DialogContent class={styles.dialog} data-dialog="" data-wide={props.wide ? "" : undefined}>
        <Alone />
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

export interface Question {
  title: string;
  description?: string;
  /** A fact to weigh, such as how much space the files take. */
  detail?: string;
  /** What agreeing stops or removes, by name. */
  items?: string[];
  confirmLabel: string;
  danger?: boolean;
}

/** Resolves `true` when the user agrees. Needs one `ConfirmDialog` near the app's root. */
export const confirm = createConfirm<Question>();

/** Shows the questions of `asker`, or of [`confirm`]. */
export function ConfirmDialog(props: { asker?: typeof confirm }) {
  return (
    <AlertDialog controller={(props.asker ?? confirm).controller}>
      <AlertDialogBackdrop class={styles.backdrop} />
      <AlertDialogContent<Question>
        class={styles.dialog}
        // Quitting asks whatever is open.
        data-dialog={props.asker ? undefined : ""}
      >
        {(state) => (
          <div class={styles.body}>
            <Show when={!props.asker}>
              <Alone />
            </Show>
            <AlertDialogTitle class={styles.title}>{state.payload?.title}</AlertDialogTitle>
            <Show when={state.payload?.description}>
              {(description) => (
                <AlertDialogDescription class={styles.description}>
                  {description()}
                </AlertDialogDescription>
              )}
            </Show>
            <Show when={state.payload?.detail}>
              {(detail) => <p class={styles.detail}>{detail()}</p>}
            </Show>
            <Show when={state.payload?.items}>
              {(items) => (
                <ul class={styles.items}>
                  <For each={items()}>{(item) => <li>{item}</li>}</For>
                </ul>
              )}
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
