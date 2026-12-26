import { createMemo, createSignal, For, Loading, onSettled, Show } from "solid-js";
import type { PreviewDto } from "../desktop/bindings";
import { Button, IconButton } from "../ui/components/button";
import { Combobox } from "../ui/components/combobox";
import { ErrorText } from "../ui/components/error-text";
import { Icon } from "../ui/components/icon";
import { StatusChip } from "../ui/components/status";
import { errorText, knownCause } from "../ui/error-text";
import type { PlaylistChoices } from "./playlist-choices";
import { playlistId } from "./plans";
import styles from "./download-dialog.module.css";

/** Picks playlists of the linked channels by name, or any playlist by its URL. */
export function PlaylistPicker(props: {
  choices: PlaylistChoices;
  chosen: string[];
  /** Names the chosen playlists that a read has counted. */
  preview?: PreviewDto | null;
  onChange: (chosen: string[]) => void;
}) {
  const [query, setQuery] = createSignal("");
  const [badUrl, setBadUrl] = createSignal(false);
  onSettled(() => props.choices.load());
  // One object per playlist, so the list keeps its rows while the choice changes.
  const every = createMemo(() =>
    props.choices.list().map((playlist) => ({
      value: playlist.id,
      label: playlist.name,
      description: playlist.videos === null ? undefined : `동영상 ${playlist.videos}개`,
      image: props.choices.image(playlist),
    })),
  );
  const name = (id: string) => every().find((option) => option.value === id)?.label;
  const options = () => every().filter((option) => !props.chosen.includes(option.value));
  function add(id: string) {
    if (!props.chosen.includes(id)) props.onChange([...props.chosen, id]);
    setQuery("");
    setBadUrl(false);
  }
  return (
    <>
      <Combobox
        label="재생목록 이름 또는 URL"
        query={query()}
        onQueryChange={(value) => {
          setQuery(value);
          setBadUrl(false);
        }}
        options={options()}
        optionIcon="playlist"
        images
        onSelect={add}
        createLabel="URL로 추가"
        onCreate={() => {
          const id = playlistId(query());
          if (id) add(id);
          else setBadUrl(true);
        }}
      />
      <Show when={badUrl()}>
        <p class={styles.meta} data-tone="danger">
          재생목록 URL이 아니에요
        </p>
      </Show>
      <Show when={props.choices.loading()}>
        <p class={styles.meta}>채널 재생목록 불러오는 중</p>
      </Show>
      <Show when={props.choices.error()}>
        {(failed) => (
          <div class={styles.failed}>
            <p class={styles.meta}>
              <ErrorText
                error={failed().error}
                text={
                  knownCause(errorText(failed().error).detail)
                    ? undefined
                    : "채널 재생목록을 불러오지 못했어요. 잠시 뒤 다시 시도하세요."
                }
              />
            </p>
            <Button size="sm" onClick={() => props.choices.load()}>
              다시 시도
            </Button>
          </div>
        )}
      </Show>
      <Show when={props.chosen.length}>
        <ul class={styles.chosen}>
          <For each={props.chosen}>
            {(id) => (
              <li class={styles.row}>
                <Icon name="playlist" />
                <Loading fallback={<span class={styles.title}>{name(id) ?? id}</span>}>
                  <PlaylistState id={id} name={name(id)} preview={props.preview} />
                </Loading>
                <IconButton
                  icon="close"
                  label="빼기"
                  onClick={() => props.onChange(props.chosen.filter((other) => other !== id))}
                />
              </li>
            )}
          </For>
        </ul>
      </Show>
    </>
  );
}

/** A chosen playlist's name, and whether a read has counted it yet. */
function PlaylistState(props: { id: string; name?: string; preview?: PreviewDto | null }) {
  const state = () => props.preview?.playlists.find((playlist) => playlist.id === props.id);
  return (
    <>
      <span class={styles.title}>{state()?.name ?? props.name ?? props.id}</span>
      <Show when={state() && !state()?.read}>
        <StatusChip status="unchecked" />
      </Show>
    </>
  );
}
