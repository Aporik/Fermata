import { toast } from "@ui-sdk/solid/toast";
import { createSignal, onCleanup } from "solid-js";
import { errorText } from "../error-text";
import { IconButton } from "./button";
import styles from "./error-text.module.css";

/** How long the button says the error was copied. */
const COPIED_MS = 1400;

/** What `error` means, with what it said behind a button that copies it. */
export function ErrorText(props: {
  error: unknown;
  /** What it means, where the screen knows better than the error says. */
  text?: string;
}) {
  return (
    <>
      {props.text ?? errorText(props.error).text}
      <CopyError error={props.error} />
    </>
  );
}

/** Copies what `error` said, beside the text that says what it means. */
export function CopyError(props: { error: unknown }) {
  const detail = () => errorText(props.error).detail;
  const [copied, setCopied] = createSignal(false);
  let timer: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => clearTimeout(timer));
  async function copy() {
    try {
      await navigator.clipboard.writeText(detail());
    } catch {
      toast.error("복사하지 못했어요.");
      return;
    }
    setCopied(true);
    clearTimeout(timer);
    timer = setTimeout(() => setCopied(false), COPIED_MS);
  }
  return (
    <span class={styles.copy}>
      <IconButton
        icon={copied() ? "check" : "copy"}
        label="오류 내용 복사"
        hint={copied() ? "복사됨" : detail()}
        size="xs"
        onClick={() => void copy()}
      />
    </span>
  );
}

/** Tells in a toast that something failed, and why. */
export function toastError(title: string, error: unknown) {
  const { text, detail } = errorText(error);
  toast.error(title, {
    description: text,
    action: { label: "오류 복사", onAction: () => navigator.clipboard.writeText(detail) },
  });
}
