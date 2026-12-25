import {
  Slider,
  SliderControl,
  SliderIndicator,
  SliderThumb,
  SliderTrack,
} from "@ui-sdk/solid/slider";
import { Show } from "solid-js";
import { Button, IconButton } from "../ui/components/button";
import { Tooltip } from "../ui/components/tooltip";
import { formatClock } from "../ui/format";
import { createLatest } from "./latest";
import type { Memory } from "./memory";
import styles from "./preview-bar.module.css";
import { type Broadcast, lineAt, watchHref } from "./rows";

/** Seconds of script that one read for the bar covers. */
const STRETCH = 60;

/** Hears the chosen place and leads on to Watch. */
export function PreviewBar(props: { memory: Memory }) {
  return (
    <Show when={props.memory.player.broadcast()}>
      {(broadcast) => <Preview memory={props.memory} broadcast={broadcast()} />}
    </Show>
  );
}

function Preview(props: { memory: Memory; broadcast: Broadcast }) {
  const player = () => props.memory.player;
  const read = createLatest(
    () => ({
      item: props.broadcast.item,
      part: Math.floor(player().seconds() / STRETCH),
      revision: props.memory.revision(),
    }),
    // Reaches back over the edge, where the line that is said may have begun before it.
    ({ item, part }) => props.memory.source().context(item, (part + 0.5) * STRETCH, STRETCH),
    (answered, asked) => answered.item === asked.item,
  );
  const said = () => {
    const line = lineAt(read.value()?.lines ?? [], player().seconds());
    return line && (line.textKo ?? line.text);
  };
  return (
    <div class={styles.bar} role="group" aria-label="미리 듣기">
      <p class={styles.said}>{said() ?? props.broadcast.title}</p>
      <div class={styles.controls}>
        <IconButton icon="previous" label="이전" size="sm" onClick={() => props.memory.step(-1)} />
        <IconButton
          variant="primary"
          icon={player().playing() ? "pause" : "play"}
          label={player().playing() ? "일시정지" : "재생"}
          hint={
            props.broadcast.hasMedia ? undefined : "저장된 영상이 없어 시청 화면에서 열 수 있어요"
          }
          disabled={!props.broadcast.hasMedia}
          onClick={() => player().toggle()}
        />
        <IconButton icon="next" label="다음" size="sm" onClick={() => props.memory.step(1)} />
        <Show when={props.broadcast.durationSeconds}>
          {(length) => (
            <Slider
              class={styles.slider}
              value={Math.min(player().seconds(), length())}
              max={length()}
              step={1}
              largeStep={10}
              format={formatClock}
              onValueChange={(value) => player().seek(value)}
            >
              <SliderControl class={styles.control}>
                <SliderTrack class={styles.track}>
                  <SliderIndicator class={styles.fill} />
                  <SliderThumb class={styles.thumb} aria-label="재생 위치" />
                </SliderTrack>
              </SliderControl>
            </Slider>
          )}
        </Show>
        <span class={styles.time}>{formatClock(player().seconds())}</span>
        <Button
          size="sm"
          variant={props.memory.original() ? "secondary" : "ghost"}
          aria-pressed={props.memory.original() ? "true" : "false"}
          onClick={() => props.memory.setOriginal(!props.memory.original())}
        >
          원문
        </Button>
        <Tooltip
          label="시청 화면에서 열기"
          render={(trigger) => (
            <a
              {...trigger}
              class={styles.watch}
              href={watchHref(props.broadcast, player().seconds())}
            >
              시청 화면
            </a>
          )}
        />
      </div>
    </div>
  );
}
