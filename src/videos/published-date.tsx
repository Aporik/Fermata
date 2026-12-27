import type { JSX } from "@solidjs/web";
import { createMemo, Show, useContext } from "solid-js";
import { formatPublished } from "../channels/date";
import type { ItemId, Published } from "../desktop/bindings";
import { Icon, type IconName } from "../ui/components/icon";
import type { Tone } from "../ui/components/status";
import { Tooltip } from "../ui/components/tooltip";
import styles from "./published-date.module.css";
import { Videos } from "./video-actions";

/**
 * The date lies above the link that covers its card or row, so a click on it goes to that link,
 * with the keys held for it.
 */
function followLink(event: MouseEvent & { currentTarget: HTMLElement }) {
  const date = event.currentTarget;
  const below = document
    .elementsFromPoint(event.clientX, event.clientY)
    .find((element) => !date.contains(element));
  const link = below?.closest("a, button");
  if (!link || link.contains(date)) return;
  event.stopPropagation();
  link.dispatchEvent(new MouseEvent("click", event));
}

/** A date in short. The tooltip has the time, or how the date was estimated. */
export function PublishedDate(props: { published: Published | null; timed?: boolean }) {
  const date = createMemo(() => formatPublished(props.published, props.timed));
  return (
    // The tooltip opens beside its trigger, where the separators between a card's details would
    // draw over it.
    <span>
      <Tooltip
        label={date().tooltip ?? ""}
        disabled={!date().tooltip}
        render={(trigger) => (
          <span {...trigger} aria-label={date().label} class={styles.date} onClick={followLink}>
            {date().label}
          </span>
        )}
      />
    </span>
  );
}

/** Follows the date of a video whose file is saved. */
export function SavedMark(props: { saved: boolean }) {
  return (
    <Show when={props.saved}>
      <span class={styles.saved} role="img" aria-label="저장됨">
        <Icon name="download" size={14} />
      </span>
    </Show>
  );
}

/** A fact with its icon, in the line of details below a title. */
export function IconFact(props: { icon: IconName; tone?: Tone; children: JSX.Element }) {
  return (
    <span class={styles.fact} data-tone={props.tone}>
      <Icon name={props.icon} size={13} />
      {props.children}
    </span>
  );
}

/** Follows the date of a video that YouTube shows to members only. */
export function MembersMark(props: { members: boolean }) {
  return (
    <Show when={props.members}>
      <IconFact icon="members" tone="success">
        회원 전용
      </IconFact>
    </Show>
  );
}

/** Says that the person hid the video, where a list still shows it. */
export function HiddenMark(props: { item: ItemId }) {
  const { hidden } = useContext(Videos);
  return (
    <Show when={hidden.has(props.item)}>
      <IconFact icon="hide">숨김</IconFact>
    </Show>
  );
}
