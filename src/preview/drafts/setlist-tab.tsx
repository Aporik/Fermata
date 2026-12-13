import { toast } from "@ui-sdk/solid/toast";
import { createSignal, For, Show } from "solid-js";
import { Button } from "../../ui/components/button";
import { Empty } from "../../ui/components/empty";
import { Icon } from "../../ui/components/icon";
import { MenuItem } from "../../ui/components/menu";
import { focusNext } from "./focus-next";
import { Moment, Moments, SongText } from "./moment";
import type { Playback } from "./playback";
import { navigate } from "./route";
import { SetlistEditor } from "./setlist-editor";
import { SetlistSources } from "./setlist-sources";
import styles from "./setlist-tab.module.css";
import { isNew, type Line, type Setlists } from "./setlists";
import panel from "./watch-panel.module.css";

export function SetlistTab(props: { setlists: Setlists; playback: Playback }) {
  return (
    <Show
      when={props.setlists.editing()}
      fallback={
        <Show
          when={props.setlists.used()}
          fallback={
            <Empty
              icon="music"
              title="세트리스트가 없어요"
              action={
                <Button
                  variant="primary"
                  onClick={() => {
                    props.setlists.write();
                    focusNext("#setlist-add input");
                  }}
                >
                  작성
                </Button>
              }
            >
              곡을 적어 두면 눌러서 바로 찾아갈 수 있어요.
            </Empty>
          }
        >
          <Lines setlists={props.setlists} playback={props.playback} />
        </Show>
      }
    >
      <SetlistEditor setlists={props.setlists} playback={props.playback} />
    </Show>
  );
}

function Lines(props: { setlists: Setlists; playback: Playback }) {
  const [bar, setBar] = createSignal<HTMLElement>();
  const lines = () => props.setlists.lines().filter((line) => !line.removed);
  const songs = () => lines().filter((line) => line.song);
  const current = () => lines().findLast((line) => line.at <= props.playback.position());

  return (
    <>
      <Moments>
        <For each={lines()} keyed={(line) => line.id}>
          {(line) => (
            <Moment
              number={line().song ? songs().indexOf(line()) + 1 : undefined}
              at={line().at}
              current={line() === current()}
              playing={props.playback.playing()}
              onSeek={props.playback.seek}
              menu={line().song ? () => <SongItems line={line()} /> : undefined}
            >
              <SongText title={line().title} artist={line().artist} />
              <Show when={isNew(line())}>
                <span class={styles.new}>New</span>
              </Show>
              <Show when={line().song && !line().linked}>
                <span class={styles.mark} role="img" aria-label="곡 정보와 연결되지 않음">
                  <Icon name="unlink" size={14} />
                </span>
              </Show>
            </Moment>
          )}
        </For>
      </Moments>
      <div class={panel.create} ref={setBar}>
        <SetlistSources setlists={props.setlists} playback={props.playback} anchor={bar()} />
        <Button
          id="setlist-edit"
          variant="glass"
          size="lg"
          icon="edit"
          onClick={() => {
            props.setlists.edit();
            focusNext("#setlist-done");
          }}
        >
          편집
        </Button>
      </div>
    </>
  );
}

function SongItems(props: { line: Line }) {
  return (
    <>
      <MenuItem
        icon="search"
        onSelect={() => navigate({ page: "search", query: props.line.title })}
      >
        곡 검색
      </MenuItem>
      <MenuItem
        icon="copy"
        onSelect={() => {
          void navigator.clipboard.writeText(props.line.title);
          toast.success("곡명을 복사했어요.");
        }}
      >
        곡명 복사
      </MenuItem>
    </>
  );
}
