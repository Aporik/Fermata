import { createMemo, createSignal, Show } from "solid-js";
import type { ChannelMemoryOverview } from "../desktop/bindings";
import { matches, wordsOf } from "../organize/fold";
import { Button } from "../ui/components/button";
import { SearchField } from "../ui/components/field";
import { Popover, PopoverRadio } from "../ui/components/popover";
import { Segmented } from "../ui/components/segmented";
import type { Memory } from "./memory";
import styles from "./memory-bar.module.css";
import { periodsOf, relations } from "./rows";

/** No song's key is this short. */
const ALL = "all";
/** More songs than this get a field to find one. */
const FEW = 10;

export function SongFilterButton(props: {
  memory: Memory;
  songs: ChannelMemoryOverview["availableSongs"];
}) {
  const [query, setQuery] = createSignal("");
  const chosen = () => props.songs.find(({ key }) => key === props.memory.song()?.songKey);
  const options = createMemo(() => {
    const words = wordsOf(query());
    const found = props.songs.filter(({ title, artist }) => matches(words, title, artist));
    return [
      ...(words.length ? [] : [{ value: ALL, label: "전체 노래" }]),
      ...found.map(({ key, title }) => ({ value: key, label: title })),
    ];
  });
  /** Only what was said is next to a song. A broadcast just has it. */
  const placed = () => props.memory.searching() || props.memory.browse() !== "streams";
  return (
    <Popover
      title="노래"
      align="end"
      onOpenChange={(open) => !open && setQuery("")}
      trigger={(trigger) => (
        <Button
          {...trigger}
          size="sm"
          variant={props.memory.song() ? "secondary" : "ghost"}
          trailingIcon="chevronDown"
          disabled={!props.songs.length}
        >
          <span class={styles.name}>{chosen()?.title ?? "노래"}</span>
        </Button>
      )}
    >
      <div class={styles.songs}>
        <Show when={props.songs.length > FEW}>
          <SearchField label="노래 찾기" value={query()} onInput={setQuery} />
        </Show>
        <div class={styles.options}>
          <PopoverRadio
            label="노래"
            value={props.memory.song()?.songKey ?? ALL}
            options={options()}
            onChange={(songKey) =>
              props.memory.setSong(
                songKey === ALL
                  ? null
                  : { songKey, relation: props.memory.song()?.relation ?? "same_stream" },
              )
            }
          />
          <Show when={!options().length}>
            <p class={styles.none}>찾은 노래가 없어요</p>
          </Show>
        </div>
        <Show when={placed() && props.memory.song()}>
          {(song) => (
            <div class={styles.relation}>
              <Segmented
                label="노래와의 거리"
                value={song().relation}
                options={relations}
                onChange={(relation) => props.memory.setSong({ ...song(), relation })}
              />
            </div>
          )}
        </Show>
      </div>
    </Popover>
  );
}

export function PeriodFilterButton(props: {
  memory: Memory;
  months: ChannelMemoryOverview["availableMonths"];
}) {
  const options = createMemo(() => periodsOf(props.months));
  const chosen = () => {
    const period = JSON.stringify(props.memory.period());
    return options().find((option) => JSON.stringify(option.period) === period);
  };
  return (
    <Popover
      title="기간"
      align="end"
      trigger={(trigger) => (
        <Button
          {...trigger}
          size="sm"
          variant={props.memory.period() === "all" ? "ghost" : "secondary"}
          trailingIcon="chevronDown"
        >
          {props.memory.period() === "all" ? "기간" : (chosen()?.label ?? "기간")}
        </Button>
      )}
    >
      <PopoverRadio
        label="기간"
        value={chosen()?.value}
        options={options()}
        onChange={(value) => {
          const option = options().find((option) => option.value === value);
          if (option) props.memory.setPeriod(option.period);
        }}
      />
    </Popover>
  );
}
