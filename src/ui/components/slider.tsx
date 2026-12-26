import type { JSX } from "@solidjs/web";
import {
  Slider as SliderRoot,
  SliderControl,
  SliderIndicator,
  SliderThumb,
  SliderTrack,
  type SliderValueChangeReason,
} from "@ui-sdk/solid/slider";
import { createMemo, createSignal, For, Show } from "solid-js";
import { drawnHole, onHole, type Hole } from "./holes";
import styles from "./slider.module.css";

/** Two edges this close count as meeting at the same point. */
const TOUCH = 0.001;

/** Splits `[min, max]` into playable stretches outside `holes`. */
function playableSegments(min: number, max: number, holes: readonly Hole[]): Hole[] {
  if (max <= min) return [];
  const sorted = [...holes]
    .map((hole) => ({ start: Math.max(hole.start, min), end: Math.min(hole.end, max) }))
    .filter((hole) => hole.start < hole.end)
    .sort((a, b) => a.start - b.start);
  const segments: Hole[] = [];
  let cursor = min;
  for (const hole of sorted) {
    if (hole.start > cursor) segments.push({ start: cursor, end: hole.start });
    cursor = Math.max(cursor, hole.end);
  }
  if (max > cursor) segments.push({ start: cursor, end: max });
  return segments;
}

/** Sits on media, so it stays white in both themes. */
export function Slider(props: {
  /** `field` fills its container, such as a popover on media. */
  kind: "seek" | "volume" | "field";
  label: string;
  value: number;
  min?: number;
  max: number;
  step?: number;
  format: (value: number) => string;
  /** `reason` tells a pointer, such as `drag` or `track-press`, from a key's `step-key`. */
  onChange: (value: number, reason: SliderValueChangeReason) => void;
  /** Stretches with nothing in them, in value units, dotted in place of the track and its fill. */
  holes?: readonly Hole[];
  /** Playable chapter stretches on a seek track, split by cuts and holes. */
  segments?: readonly Hole[];
  /** Drawn on the track, over the fill and under the thumb. */
  marks?: JSX.Element;
}) {
  const min = () => props.min ?? 0;
  const span = () => props.max - min();
  const holes = () => props.holes ?? [];
  const segments = createMemo((): readonly Hole[] => {
    if (props.kind !== "seek") return [];
    if (props.segments) return props.segments;
    return playableSegments(min(), props.max, holes());
  });
  const [hovered, setHovered] = createSignal<number>();

  const drawn = (hole: Hole) => drawnHole(hole, min(), props.max);
  const percent = (value: number) => (span() > 0 ? ((value - min()) / span()) * 100 : 0);

  function bounds(segment: Hole, index: number) {
    const startHole = holes().find((hole) => Math.abs(hole.end - segment.start) < TOUCH);
    const endHole = holes().find((hole) => Math.abs(hole.start - segment.end) < TOUCH);
    const isFirst = index === 0 && segment.start <= min() + TOUCH;
    const isLast = index === segments().length - 1 && segment.end >= props.max - TOUCH;
    const left = startHole
      ? `calc(${drawn(startHole).to} + 2px)`
      : isFirst
        ? "0%"
        : `calc(${percent(segment.start)}% + 1px)`;
    const right = endHole
      ? `calc(100% - (${drawn(endHole).from} - 2px))`
      : isLast
        ? "0%"
        : `calc(100% - (${percent(segment.end)}% - 1px))`;
    return { left, right, isFirst, isLast };
  }

  function fill(segment: Hole) {
    const width = segment.end - segment.start;
    if (width <= 0 || props.value <= segment.start) return 0;
    if (props.value >= segment.end) return 100;
    return ((props.value - segment.start) / width) * 100;
  }

  function locate(event: PointerEvent & { currentTarget: HTMLElement }) {
    if (props.kind !== "seek" || span() <= 0) return;
    const rect = event.currentTarget.getBoundingClientRect();
    if (rect.width <= 0) return;
    const x = Math.min(Math.max(event.clientX - rect.left, 0), rect.width);
    if (onHole(holes(), x, rect.width, min(), props.max)) {
      setHovered(undefined);
      return;
    }
    const at = min() + (x / rect.width) * span();
    const index = segments().findIndex(
      (segment) => at >= segment.start - TOUCH && at <= segment.end + TOUCH,
    );
    setHovered(index >= 0 ? index : undefined);
  }

  return (
    <SliderRoot
      class={styles.slider}
      data-kind={props.kind}
      value={props.value}
      min={min()}
      max={props.max}
      step={props.step ?? 1}
      largeStep={10}
      format={props.format}
      onValueChange={(value, details) => props.onChange(value, details.reason)}
    >
      <SliderControl
        class={styles.control}
        onPointerMove={locate}
        onPointerLeave={() => setHovered(undefined)}
      >
        <SliderTrack class={styles.track}>
          <Show
            when={props.kind === "seek"}
            fallback={<SliderIndicator class={styles.indicator} />}
          >
            <Show
              when={segments().length > 0}
              fallback={<span class={styles.empty} aria-hidden="true" />}
            >
              <For each={segments()}>
                {(segment, index) => (
                  <span
                    class={styles.segment}
                    data-first={bounds(segment, index()).isFirst ? "" : undefined}
                    data-last={bounds(segment, index()).isLast ? "" : undefined}
                    data-hot={hovered() === index() ? "" : undefined}
                    style={{
                      left: bounds(segment, index()).left,
                      right: bounds(segment, index()).right,
                    }}
                    aria-hidden="true"
                  >
                    <span class={styles.segmentFill} style={{ width: `${fill(segment)}%` }} />
                  </span>
                )}
              </For>
            </Show>
          </Show>
          <For each={holes()}>
            {(hole) => (
              <span
                class={styles.hole}
                style={{ left: drawn(hole).from, right: `calc(100% - ${drawn(hole).to})` }}
                aria-hidden="true"
              />
            )}
          </For>
          {props.marks}
          <SliderThumb class={styles.thumb} aria-label={props.label} />
        </SliderTrack>
      </SliderControl>
    </SliderRoot>
  );
}
