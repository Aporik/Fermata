import { createEffect, createMemo, For, Show } from "solid-js";
import type { Organizer } from "../../organize/organizer";
import { IconButton } from "../../ui/components/button";
import { Icon, type IconName } from "../../ui/components/icon";
import { MenuItem } from "../../ui/components/menu";
import { DragHandle, SortableList } from "../../ui/components/sortable-list";
import { SidePanelTab } from "../../ui/layout/side-panel";
import { VideoRow } from "../../ui/layout/video-row";
import { VideoMenuItems } from "../../videos/video-menu";
import { cycleRepeat, switchTo, toggleShuffle, type Context, type Playlist } from "./playlist";
import styles from "./playlist.module.css";

const icons: Record<Context["kind"], IconName> = {
  playlist: "playlist",
  channel: "film",
  search: "search",
  video: "film",
};

const repeats = {
  off: { label: "반복 안 함", icon: "repeat" },
  list: { label: "목록 반복", icon: "repeat" },
  one: { label: "한 영상 반복", icon: "repeatOne" },
} as const;

/** `재생목록`: the list Watch was opened from, which plays one occurrence after another. */
export function PlaylistTab(props: {
  state: Playlist;
  organizer: Organizer;
  /** The panel shows its tabs, which scrolling into view needs. */
  onScreen: boolean;
}) {
  let list: HTMLOListElement | undefined;
  // The playing occurrence stays in sight as playback moves along the list, but not as the person
  // moves its rows, which changes the state too.
  const turn = createMemo(() => props.state.turn);
  const shuffled = createMemo(() => props.state.shuffled);
  createEffect(
    () => ({ turn: turn(), shuffled: shuffled(), onScreen: props.onScreen }),
    () => {
      list?.querySelector("[aria-current]")?.scrollIntoView({ block: "nearest" });
    },
  );
  const movable = () =>
    props.state.own?.manual && !props.state.shuffled && props.state.order.length > 1;

  /** Saves the new order in the person's list, which the rows follow. */
  function move(from: number, to: number) {
    const own = props.state.own;
    if (!own) return;
    const items = props.state.order.flatMap((index) => props.state.entries[index].item ?? []);
    items.splice(to, 0, ...items.splice(from, 1));
    props.organizer.arrange(own.id, items);
  }

  return (
    <SidePanelTab value="playlist">
      <header class={styles.header}>
        <Show when={props.state.href} fallback={<ListName state={props.state} />}>
          {(href) => (
            <a class={styles.open} href={href()}>
              <ListName state={props.state} />
            </a>
          )}
        </Show>
        <IconButton
          icon={repeats[props.state.repeat].icon}
          label={repeats[props.state.repeat].label}
          size="sm"
          active={props.state.repeat !== "off"}
          onClick={cycleRepeat}
        />
        <IconButton
          icon="shuffle"
          label={props.state.shuffled ? "셔플 끄기" : "셔플"}
          size="sm"
          active={props.state.shuffled}
          onClick={toggleShuffle}
        />
      </header>
      <SortableList
        ref={(element) => (list = element)}
        class={styles.rows}
        onMove={movable() ? move : undefined}
      >
        <For each={props.state.order}>
          {(index, place) => {
            const entry = () => props.state.entries[index];
            const failed = () => !entry().play || props.state.failed.includes(index);
            const current = () => place() === props.state.at;
            /** The item that the row can take out of the person's list. */
            const removable = () => (props.state.own && !current() ? entry().item : null);
            const takeOut = () => (
              <Show when={removable()}>
                {(item) => (
                  <MenuItem
                    icon="close"
                    onSelect={() => props.organizer.put(props.state.own!.id, [item()], false)}
                  >
                    재생목록에서 제거
                  </MenuItem>
                )}
              </Show>
            );
            return (
              <VideoRow
                size="compact"
                lead={
                  <>
                    <Show when={movable()}>
                      <DragHandle label={entry().title} />
                    </Show>
                    <span class={styles.place}>
                      <Show when={current()} fallback={place() + 1}>
                        <Icon name="play" size={12} />
                      </Show>
                    </span>
                  </>
                }
                current={current()}
                dim={failed() || props.state.empty.includes(index)}
                title={entry().title}
                meta={<Show when={entry().channel}>{(name) => <span>{name()}</span>}</Show>}
                image={entry().image}
                onOpen={failed() ? undefined : () => switchTo(place())}
                menu={
                  entry().video || removable()
                    ? () => (
                        <Show when={entry().video} fallback={takeOut()}>
                          {(video) => (
                            <VideoMenuItems video={video()}>
                              {removable() ? takeOut() : undefined}
                            </VideoMenuItems>
                          )}
                        </Show>
                      )
                    : undefined
                }
              />
            );
          }}
        </For>
      </SortableList>
    </SidePanelTab>
  );
}

function ListName(props: { state: Playlist }) {
  return (
    <>
      <Icon name={icons[props.state.kind]} />
      <h2>{props.state.name}</h2>
      <span class={styles.count}>
        {props.state.at + 1} / {props.state.order.length}
      </span>
    </>
  );
}
