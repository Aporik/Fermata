import {
  Toast,
  ToastAction,
  ToastClose,
  ToastDescription,
  ToastRegion,
  ToastTitle,
} from "@ui-sdk/solid/toast";
import { onSettled, Show } from "solid-js";
import { Button, IconButton } from "./button";
import { Icon, type IconName } from "./icon";
import type { Tone } from "./status";
import styles from "./toast.module.css";

const looks: Record<string, { icon: IconName; tone: Tone }> = {
  success: { icon: "saved", tone: "success" },
  info: { icon: "info", tone: "info" },
  warning: { icon: "warning", tone: "warning" },
  error: { icon: "error", tone: "danger" },
  loading: { icon: "loading", tone: "progress" },
};

/** Shows what UI SDK's `toast()` sends. Place one near the app's root. */
export function ToastHost() {
  let region: HTMLElement | undefined;
  // What goes fullscreen covers a region that was open before.
  onSettled(() => {
    const raise = () => {
      if (!region?.matches(":popover-open")) return;
      region.hidePopover();
      region.showPopover();
    };
    document.addEventListener("fullscreenchange", raise);
    return () => document.removeEventListener("fullscreenchange", raise);
  });
  return (
    <ToastRegion
      ref={(element: HTMLElement) => (region = element)}
      class={styles.region}
      aria-label="알림"
      align="end"
      expanded
    >
      {(toast) => (
        <Toast class={styles.toast}>
          <div class={styles.body}>
            <Show when={looks[toast.type]}>
              {(look) => (
                <span class={styles.icon} data-tone={look().tone}>
                  <Icon name={look().icon} size={18} />
                </span>
              )}
            </Show>
            <div class={styles.text}>
              <ToastTitle class={styles.title} />
              <ToastDescription class={styles.description} />
            </div>
            <Show when={toast.action}>
              {(action) => (
                <ToastAction
                  render={(props) => (
                    <Button {...props} size="sm">
                      {action().label}
                    </Button>
                  )}
                />
              )}
            </Show>
            <ToastClose
              render={(props) => <IconButton {...props} size="sm" icon="close" label="알림 닫기" />}
            />
          </div>
        </Toast>
      )}
    </ToastRegion>
  );
}
