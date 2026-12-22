import type { JSX } from "@solidjs/web";
import { Show } from "solid-js";
import type { Reading } from "../reading";
import { Alert } from "./alert";
import { Button } from "./button";
import { ErrorText } from "./error-text";
import styles from "./read.module.css";

/** Shows what was read or that it loads, under why the last read failed with a way to try again. */
export function Read<T extends object>(props: {
  from: Pick<Reading<T>, "value" | "unread" | "reload">;
  /** What could not be read, as a sentence. */
  failure: string;
  loading: JSX.Element;
  children: (value: () => T) => JSX.Element;
}) {
  return (
    <>
      <Show when={props.from.unread()}>
        {(error) => (
          <div class={styles.failure}>
            <Alert
              tone="danger"
              title={props.failure}
              action={<Button onClick={() => props.from.reload()}>다시 시도</Button>}
            >
              <ErrorText error={error()} />
            </Alert>
          </div>
        )}
      </Show>
      <Show
        when={props.from.value()}
        fallback={<Show when={!props.from.unread()}>{props.loading}</Show>}
      >
        {(value) => props.children(value)}
      </Show>
    </>
  );
}
