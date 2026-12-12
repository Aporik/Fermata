import { createSignal, flush, For, Match, onSettled, Show, Switch } from "solid-js";
import { Button, IconButton } from "../../ui/components/button";
import { Combobox } from "../../ui/components/combobox";
import { Field } from "../../ui/components/field";
import { Popover } from "../../ui/components/popover";
import { Segmented } from "../../ui/components/segmented";
import { TimeField } from "../../ui/components/time-field";
import { focusNext } from "./focus-next";
import { Moments, SongText } from "./moment";
import type { Playback } from "./playback";
import styles from "./setlist-editor.module.css";
import type { Line, Setlists, SongInfo } from "./setlists";
import panel from "./watch-panel.module.css";

const kinds = [
  { value: "song", label: "곡" },
  { value: "other", label: "비곡" },
] as const;

type Kind = (typeof kinds)[number]["value"];

export function SetlistEditor(props: { setlists: Setlists; playback: Playback }) {
  const [correcting, setCorrecting] = createSignal<number>();

  return (
    <>
      <Moments>
        <For each={props.setlists.lines()} keyed={(line) => line.id}>
          {(line) => (
            <EditLine
              line={line()}
              setlists={props.setlists}
              playback={props.playback}
              correcting={correcting() === line().id}
              onCorrect={() => setCorrecting(correcting() === line().id ? undefined : line().id)}
            />
          )}
        </For>
      </Moments>
      <div class={panel.create} data-wide="">
        <AddBar setlists={props.setlists} playback={props.playback} />
        <Button
          id="setlist-done"
          variant="primary"
          size="lg"
          onClick={() => {
            props.setlists.finish();
            focusNext("#setlist-edit");
          }}
        >
          완료
        </Button>
      </div>
    </>
  );
}

const lineElementId = (id: number) => `setlist-line-${id}`;

function EditLine(props: {
  line: Line;
  setlists: Setlists;
  playback: Playback;
  correcting: boolean;
  onCorrect: () => void;
}) {
  const change = (values: Partial<Line>) => props.setlists.change(props.line.id, values);

  function setRemoved(removed: boolean) {
    change({ removed });
    focusNext(`#${lineElementId(props.line.id)} [data-removal]`);
  }

  return (
    <li
      id={lineElementId(props.line.id)}
      class={styles.line}
      data-removed={props.line.removed ? "" : undefined}
      data-dim={props.line.song ? undefined : ""}
    >
      <div class={styles.row}>
        <TimeField
          label={`${props.line.title} 시작 시간`}
          value={props.line.at}
          max={props.playback.duration}
          onChange={(at) => change({ at })}
          presets={[
            { icon: "position", label: "현재 위치", seconds: props.playback.position() },
            { icon: "reset", label: "원래 시간", seconds: props.line.foundAt },
          ]}
        />
        <SongText title={props.line.title} artist={props.line.artist} />
        <div class={styles.actions}>
          <Show
            when={props.line.removed}
            fallback={
              <>
                <IconButton
                  icon={props.line.song && !props.line.linked ? "unlink" : "edit"}
                  label="곡 정보 교정"
                  size="sm"
                  aria-expanded={props.correcting ? "true" : "false"}
                  onClick={() => props.onCorrect()}
                />
                <IconButton
                  icon="trash"
                  label="목록에서 지우기"
                  size="sm"
                  data-removal=""
                  onClick={() => setRemoved(true)}
                />
              </>
            }
          >
            <IconButton
              icon="reset"
              label="되살리기"
              size="sm"
              data-removal=""
              onClick={() => setRemoved(false)}
            />
          </Show>
        </div>
      </div>
      <Show when={props.correcting && !props.line.removed}>
        <Correction line={props.line} setlists={props.setlists} onChange={change} />
      </Show>
    </li>
  );
}

/** Says what a line is. Ctrl+Tab switches between a song and anything else. */
function Correction(props: {
  line: Line;
  setlists: Setlists;
  onChange: (values: Partial<Line>) => void;
}) {
  const [query, setQuery] = createSignal("");
  const [naming, setNaming] = createSignal(false);
  let pane: HTMLElement | undefined;
  const setKind = (kind: Kind) => props.onChange({ song: kind === "song" });
  // Newer browsers return a promise here, which `onSettled` would take for a cleanup.
  const showPane = () => {
    pane?.scrollIntoView({ block: "nearest" });
  };
  onSettled(showPane);

  /** Focuses the first control below the kind, which every step replaces. */
  function nextStep(change: () => void) {
    change();
    flush();
    pane
      ?.querySelector<HTMLElement>("input:not([type='radio']), button:not([role='radio'])")
      ?.focus();
    showPane();
  }

  function link(song: SongInfo) {
    nextStep(() => {
      props.onChange({ ...song, song: true, linked: true });
      setQuery("");
      setNaming(false);
    });
  }

  return (
    <div
      ref={(element) => (pane = element)}
      class={styles.correction}
      onKeyDown={(event) => {
        if (event.key !== "Tab" || !event.ctrlKey) return;
        event.preventDefault();
        setKind(props.line.song ? "other" : "song");
      }}
    >
      <Show when={props.line.text}>
        <p class={styles.source}>{props.line.text}</p>
      </Show>
      <Segmented
        label="종류"
        value={props.line.song ? "song" : "other"}
        options={[...kinds]}
        onChange={setKind}
      />
      <Switch>
        <Match when={!props.line.song}>
          <Field
            label="이름"
            defaultValue={props.line.title}
            onChange={(event) => {
              const title = event.currentTarget.value.trim();
              if (title) props.onChange({ title, artist: "", linked: false });
            }}
          />
        </Match>
        <Match when={props.line.linked}>
          <div class={styles.linked}>
            <SongText title={props.line.title} artist={props.line.artist} />
            <Button
              variant="outline"
              size="sm"
              icon="unlink"
              onClick={() => nextStep(() => props.onChange({ linked: false }))}
            >
              연결 풀기
            </Button>
          </div>
        </Match>
        <Match when={naming()}>
          <NewLine
            title={query() || props.line.title}
            artist={props.line.artist}
            kind="song"
            submitLabel="추가하고 연결"
            onSubmit={(song) => {
              props.setlists.addSong(song);
              link(song);
            }}
          />
        </Match>
        <Match when={true}>
          <SongSearch
            label="이을 곡 찾기"
            songs={props.setlists.songs()}
            query={query()}
            onQueryChange={setQuery}
            onSelect={link}
            onCreate={() => nextStep(() => setNaming(true))}
          />
        </Match>
      </Switch>
    </div>
  );
}

function SongSearch(props: {
  label: string;
  songs: SongInfo[];
  query: string;
  onQueryChange: (query: string) => void;
  onSelect: (song: SongInfo) => void;
  onCreate: () => void;
  bare?: boolean;
  side?: "top";
  anchor?: Element;
}) {
  return (
    <Combobox
      label={props.label}
      query={props.query}
      onQueryChange={props.onQueryChange}
      options={props.songs.map((song, index) => ({
        value: String(index),
        label: song.title,
        description: song.artist,
      }))}
      onSelect={(index) => props.onSelect(props.songs[Number(index)])}
      createLabel="새로 추가"
      onCreate={() => props.onCreate()}
      bare={props.bare}
      side={props.side}
      anchor={props.anchor}
    />
  );
}

function NewLine(props: {
  title: string;
  artist?: string;
  kind: Kind;
  submitLabel: string;
  onSubmit: (info: SongInfo) => void;
}) {
  const [title, setTitle] = createSignal(() => props.title);
  const [artist, setArtist] = createSignal(() => props.artist ?? "");
  const ready = () => title().trim() !== "" && (props.kind === "other" || artist().trim() !== "");

  return (
    <form
      class={styles.form}
      onSubmit={(event) => {
        event.preventDefault();
        if (ready()) props.onSubmit({ title: title().trim(), artist: artist().trim() });
      }}
    >
      <Field label="이름" value={title()} onValueChange={(value) => setTitle(value)} />
      <Show when={props.kind === "song"}>
        <Field label="아티스트" value={artist()} onValueChange={(value) => setArtist(value)} />
      </Show>
      <Button type="submit" variant="primary" disabled={!ready()}>
        {props.submitLabel}
      </Button>
    </form>
  );
}

/** Its time follows the player until typing starts. Leaving the bar drops what it holds. */
function AddBar(props: { setlists: Setlists; playback: Playback }) {
  const [bar, setBar] = createSignal<HTMLElement>();
  const [query, setQuery] = createSignal("");
  const [fixedAt, setFixedAt] = createSignal<number>();
  const [naming, setNaming] = createSignal(false);
  const [kind, setKind] = createSignal<Kind>("song");
  const at = () => fixedAt() ?? Math.floor(props.playback.position());

  function clear() {
    setQuery("");
    setFixedAt(undefined);
    setNaming(false);
  }

  function add(info: SongInfo, song: boolean) {
    const id = props.setlists.add(at(), info, song);
    clear();
    flush();
    document.getElementById(lineElementId(id))?.scrollIntoView({ block: "center" });
  }

  return (
    <div
      ref={setBar}
      id="setlist-add"
      class={styles.add}
      onFocusOut={() =>
        // The time swaps its button for an input, so only the settled focus counts.
        setTimeout(() => {
          if (!bar()?.contains(document.activeElement)) clear();
        })
      }
    >
      <TimeField
        label="추가할 시간"
        value={at()}
        max={props.playback.duration}
        onChange={setFixedAt}
      />
      <SongSearch
        label="곡 추가"
        songs={props.setlists.songs()}
        query={query()}
        onQueryChange={(value) => {
          if (value && fixedAt() === undefined) setFixedAt(at());
          setQuery(value);
        }}
        onSelect={(song) => add(song, true)}
        onCreate={() => {
          setKind("song");
          setNaming(true);
        }}
        bare
        side="top"
        anchor={bar()}
      />
      <Popover
        title="새로 추가"
        open={naming()}
        onOpenChange={(open) => !open && setNaming(false)}
        side="top"
        anchor={bar()}
      >
        <div class={styles.form}>
          <Segmented label="종류" value={kind()} options={[...kinds]} onChange={setKind} />
          <NewLine
            title={query()}
            kind={kind()}
            submitLabel="추가"
            onSubmit={(info) => {
              const song = kind() === "song";
              if (song) props.setlists.addSong(info);
              add({ title: info.title, artist: song ? info.artist : "" }, song);
            }}
          />
        </div>
      </Popover>
    </div>
  );
}
