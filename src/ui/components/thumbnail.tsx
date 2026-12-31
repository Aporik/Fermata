import type { JSX } from "@solidjs/web";
import { onCleanup, Show } from "solid-js";
import { createImageRecovery } from "../image-recovery";
import { followLink } from "../layout/link";
import { Icon, type IconName } from "./icon";
import { ProgressRing } from "./progress-ring";
import { statuses, type Status, type StatusBadge } from "./status";
import styles from "./thumbnail.module.css";
import { Tooltip } from "./tooltip";

/** `fill` takes the height of its wrapper too. */
type Shape = "card" | "row" | "compact" | "hero" | "short" | "fill";

/** The size of the icon that stands for a missing picture. */
const missing: Record<Shape, number> = {
  card: 28,
  row: 20,
  compact: 15,
  hero: 36,
  short: 28,
  fill: 24,
};

/** Fills the width of its wrapper. */
export function Thumbnail(props: {
  image?: string;
  /** Stands where there is no picture. */
  icon?: IconName;
  shape?: Shape;
  /** Holds the place of a picture while a first load runs. */
  place?: boolean;
  /** The picture is a Short's, which a wide frame shows whole over its own blur. */
  upright?: boolean;
  /** Top corner. */
  status?: Status | StatusBadge;
  /** Bottom corner, such as the duration. */
  badge?: JSX.Element;
  /** Watched part, from 0 to 1. */
  watched?: number;
}) {
  const icon = () => <Icon name={props.icon ?? "film"} size={missing[props.shape ?? "card"]} />;
  return (
    <div class={styles.thumbnail} data-shape={props.shape ?? "card"}>
      <div class={styles.picture}>
        <Show
          when={props.image}
          fallback={
            <Show when={!props.place}>
              <span class={styles.missing}>{icon()}</span>
            </Show>
          }
        >
          {(image) => (
            <>
              <Show
                when={props.upright && props.shape !== "short"}
                fallback={<Picture src={image()} />}
              >
                <span class={styles.blur}>
                  <span class={styles.upright}>
                    <Picture src={image()} />
                  </span>
                </span>
                <span class={styles.upright}>
                  <Picture src={image()} />
                </span>
              </Show>
              <span class={[styles.missing, styles.broken]}>{icon()}</span>
            </>
          )}
        </Show>
        <Show when={typeof props.status === "string" ? { status: props.status } : props.status}>
          {(badge) => <Badge {...badge()} />}
        </Show>
        <Show when={props.badge}>
          {(badge) => <span class={[styles.badge, styles.corner]}>{badge()}</span>}
        </Show>
      </div>
      <Show when={props.watched}>
        {(watched) => (
          <span class={styles.watched}>
            <span style={{ width: `${watched() * 100}%` }} />
          </span>
        )}
      </Show>
    </div>
  );
}

function Badge(props: StatusBadge) {
  const own = () => statuses[props.status];
  const label = () => props.label ?? own().label;
  return (
    <Tooltip
      label={props.detail ?? ""}
      disabled={!props.detail}
      render={(trigger) => (
        <span
          {...trigger}
          class={[styles.badge, styles.status]}
          role="status"
          aria-label={props.detail ? `${label()}, ${props.detail}` : label()}
          data-tone={own().tone}
          data-solid={props.status === "live" ? "" : undefined}
          data-detail={props.detail ? "" : undefined}
          onClick={followLink}
        >
          <Show
            when={props.progress !== undefined}
            fallback={<Icon name={props.icon ?? own().icon} size={13} />}
          >
            <ProgressRing value={props.progress ?? null} />
          </Show>
          <span class={styles.label}>{label()}</span>
        </span>
      )}
    />
  );
}

function Picture(props: { src: string }) {
  const recovery = createImageRecovery();
  onCleanup(() => recovery.dispose());
  return (
    <img
      ref={(image) => {
        recovery.attach(image);
        // It has its address only after this, and one that the page holds already is complete then.
        queueMicrotask(() => {
          if (!image.complete) image.dataset.loading = "";
        });
      }}
      src={props.src}
      alt=""
      loading="lazy"
      draggable="false"
      onLoad={(event) => delete event.currentTarget.dataset.loading}
    />
  );
}
