import type { ComponentProps } from "solid-js";
import { Alert } from "./alert";
import { Button } from "./button";
import { ErrorText } from "./error-text";
import type { IconName } from "./icon";

type Way =
  | {
      /** The button waits for the promise this returns. */
      onRetry?: () => unknown;
      /** Stands on the retry button. */
      icon?: IconName;
      onDismiss?: undefined;
    }
  | { onDismiss: () => void; onRetry?: undefined; icon?: undefined };

/** Says what failed and why, with a way to try again or to put the message away. */
export function Failed(
  props: {
    /** What failed, as a sentence. */
    title: string;
    error: unknown;
    tone?: ComponentProps<typeof Alert>["tone"];
  } & Way,
) {
  return (
    <Alert
      tone={props.tone ?? "danger"}
      title={props.title}
      action={
        props.onRetry ? (
          <Button icon={props.icon} onClick={() => props.onRetry?.()}>
            다시 시도
          </Button>
        ) : (
          props.onDismiss && <Button onClick={() => props.onDismiss?.()}>닫기</Button>
        )
      }
    >
      <ErrorText error={props.error} />
    </Alert>
  );
}
