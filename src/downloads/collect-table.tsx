import { For, Show } from "solid-js";
import { Select } from "../ui/components/select";
import { SwitchControl } from "../ui/components/switch";
import type { Collecting, Past } from "./collect";
import type { PlaylistChoices } from "./playlist-choices";
import { PlaylistPicker } from "./playlist-picker";
import { itemKinds, kinds, qualities, type ItemKind, type QualityChoice } from "./plans";
import styles from "./collect-table.module.css";

const pasts: { value: Past; label: string }[] = [
  { value: "none", label: "다운로드 안 함" },
  { value: "10", label: "최근 10개" },
  { value: "50", label: "최근 50개" },
  { value: "100", label: "최근 100개" },
  { value: "all", label: "전체" },
];

/** What to save of a channel, by kind: what comes from now on, and what it already has. */
export function CollectTable(props: {
  value: Collecting;
  playlists: PlaylistChoices;
  /** How many items of a kind the channel has, such as `120개`. */
  count: (kind: ItemKind) => string | undefined;
  disabled: boolean;
  onChange: (value: Collecting) => void;
}) {
  const change = (kind: ItemKind, next: Partial<Collecting["kinds"][ItemKind]>) =>
    props.onChange({
      ...props.value,
      kinds: { ...props.value.kinds, [kind]: { ...props.value.kinds[kind], ...next } },
    });
  const lists = (next: Partial<Collecting["playlists"]>) =>
    props.onChange({ ...props.value, playlists: { ...props.value.playlists, ...next } });
  return (
    <div class={styles.frame}>
      <table class={styles.table}>
        <thead>
          <tr>
            <th scope="col">콘텐츠</th>
            <th scope="col">자동</th>
            <th scope="col">이미 올라온 것</th>
            <th scope="col">화질</th>
          </tr>
        </thead>
        <tbody>
          <For each={itemKinds}>
            {(kind) => {
              const label = kinds.find((other) => other.value === kind)?.label ?? kind;
              const line = () => props.value.kinds[kind];
              const taken = () => line().auto || line().past !== "none";
              return (
                <tr data-off={taken() ? undefined : ""}>
                  <th scope="row">
                    {label}
                    <span class={styles.count}>{props.count(kind)}</span>
                  </th>
                  <td>
                    <SwitchControl
                      label={`${label} 자동`}
                      checked={line().auto}
                      disabled={props.disabled}
                      onChange={(auto) => change(kind, { auto })}
                    />
                  </td>
                  <td>
                    <Select<Past>
                      label={`${label} 이미 올라온 것`}
                      labelHidden
                      value={line().past}
                      options={pasts}
                      disabled={props.disabled}
                      onChange={(past) => change(kind, { past })}
                    />
                  </td>
                  <td>
                    <Select<QualityChoice>
                      label={`${label} 화질`}
                      labelHidden
                      value={line().quality}
                      options={qualities}
                      disabled={props.disabled || !taken()}
                      onChange={(quality) => change(kind, { quality })}
                    />
                  </td>
                </tr>
              );
            }}
          </For>
          <tr data-off={props.value.posts ? undefined : ""}>
            <th scope="row">게시글</th>
            <td>
              <SwitchControl
                label="게시글 자동"
                checked={props.value.posts}
                disabled={props.disabled}
                onChange={(posts) => props.onChange({ ...props.value, posts })}
              />
            </td>
            <td />
            <td />
          </tr>
          <tr data-off={props.value.playlists.auto ? undefined : ""}>
            <th scope="row">재생목록</th>
            <td>
              <SwitchControl
                label="재생목록 자동"
                checked={props.value.playlists.auto}
                disabled={props.disabled}
                onChange={(auto) => lists({ auto })}
              />
            </td>
            <td />
            <td>
              <Select<QualityChoice>
                label="재생목록 화질"
                labelHidden
                value={props.value.playlists.quality}
                options={qualities}
                disabled={props.disabled || !props.value.playlists.auto}
                onChange={(quality) => lists({ quality })}
              />
            </td>
          </tr>
        </tbody>
      </table>
      <Show when={props.value.playlists.auto}>
        <div class={styles.playlists}>
          <PlaylistPicker
            choices={props.playlists}
            chosen={props.value.playlists.ids}
            onChange={(ids) => lists({ ids })}
          />
        </div>
      </Show>
    </div>
  );
}
