import { createEffect, For, Show } from "solid-js";
import { IconButton } from "../../ui/components/button";
import { Icon, type IconName } from "../../ui/components/icon";
import { Segmented } from "../../ui/components/segmented";
import { SidePanelActions, SidePanelTab } from "../../ui/layout/side-panel";
import { VideoRow } from "../../ui/layout/video-row";
import {
  cycleRepeat,
  setFilter,
  switchTo,
  toggleShuffle,
  type Context,
  type Filter,
  type Playlist,
} from "./playlist";
import styles from "./playlist.module.css";

const icons: Record<Context["kind"], IconName> = {
  playlist: "playlist",
  channel: "film",
  search: "search",
};

const filters: { value: Filter; label: string }[] = [
  { value: "all", label: "전체" },
  { value: "songs", label: "노래만" },
  { value: "talk", label: "잡담만" },
];

const repeats = {
  off: { label: "반복 안 함", icon: "repeat" },
  list: { label: "목록 반복", icon: "repeat" },
  one: { label: "한 영상 반복", icon: "repeatOne" },
} as const;

/** `재생목록`: the list Watch was opened from, which plays one occurrence after another. */
export function PlaylistTab(props: {
  state: Playlist;
  /** The panel shows its tabs, which scrolling into view needs. */
  onScreen: boolean;
}) {
  let list: HTMLOListElement | undefined;
  // The playing occurrence stays in sight as playback moves along the list.
  createEffect(
    () => ({ at: props.state.at, onScreen: props.onScreen }),
    () => {
      list?.querySelector("[aria-current]")?.scrollIntoView({ block: "nearest" });
    },
  );
  return (
    <SidePanelTab value="playlist">
      <header class={styles.header}>
        <Icon name={icons[props.state.kind]} />
        <h2>{props.state.name}</h2>
        <span class={styles.count}>
          {props.state.at + 1} / {props.state.order.length}
        </span>
      </header>
      <ol ref={(element) => (list = element)} class={styles.rows}>
        <For each={props.state.order}>
          {(index, place) => {
            const entry = () => props.state.entries[index];
            const failed = () => !entry().play || props.state.failed.includes(index);
            const current = () => place() === props.state.at;
            return (
              <VideoRow
                size="compact"
                lead={
                  <span class={styles.place}>
                    <Show when={current()} fallback={place() + 1}>
                      <Icon name="play" size={12} />
                    </Show>
                  </span>
                }
                current={current()}
                dim={failed() || props.state.empty.includes(index)}
                title={entry().title}
                meta={<Show when={entry().channel}>{(name) => <span>{name()}</span>}</Show>}
                image={entry().image}
                onOpen={failed() ? undefined : () => switchTo(place())}
              />
            );
          }}
        </For>
      </ol>
      <SidePanelActions wide>
        <div class={styles.filter}>
          <Segmented
            label="재생 구간"
            value={props.state.filter}
            options={filters}
            onChange={setFilter}
          />
        </div>
        <IconButton
          icon={repeats[props.state.repeat].icon}
          label={repeats[props.state.repeat].label}
          variant="glass"
          size="lg"
          active={props.state.repeat !== "off"}
          onClick={cycleRepeat}
        />
        <IconButton
          icon="shuffle"
          label={props.state.shuffled ? "셔플 끄기" : "셔플"}
          variant="glass"
          size="lg"
          active={props.state.shuffled}
          onClick={toggleShuffle}
        />
      </SidePanelActions>
    </SidePanelTab>
  );
}
