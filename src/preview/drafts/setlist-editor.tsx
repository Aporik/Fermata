import { createSignal, flush, For, onSettled, Show } from "solid-js";
import { Button, IconButton } from "../../ui/components/button";
import { Combobox } from "../../ui/components/combobox";
import { Field, SearchField } from "../../ui/components/field";
import { Icon } from "../../ui/components/icon";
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
              onCorrect={(open) => setCorrecting(open ? line().id : undefined)}
            />
          )}
        </For>
      </Moments>
      <div class={panel.create} data-wide="">
        <AddBar setlists={props.setlists} playback={props.playback} />
        <Button
          id="setlist-done"
          variant="glass"
          size="lg"
          icon="check"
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
  onCorrect: (open: boolean) => void;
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
            { icon: "position", label: "현재 위치", seconds: () => props.playback.position() },
            { icon: "reset", label: "원래 시간", seconds: () => props.line.foundAt },
          ]}
        />
        <SongText title={props.line.title} artist={props.line.artist} />
        <div class={styles.actions}>
          <Show
            when={props.line.removed}
            fallback={
              <>
                <Show when={props.line.song && !props.line.linked}>
                  <span class={styles.unlinked} role="img" aria-label="곡 정보와 연결되지 않음">
                    <Icon name="unlink" size={14} />
                  </span>
                </Show>
                <IconButton
                  icon="trash"
                  label="목록에서 지우기"
                  size="sm"
                  data-removal=""
                  onClick={() => setRemoved(true)}
                />
                <IconButton
                  icon="edit"
                  label="곡 정보 교정"
                  size="sm"
                  data-correct=""
                  aria-expanded={props.correcting ? "true" : "false"}
                  onClick={() => props.onCorrect(!props.correcting)}
                />
              </>
            }
          >
            <IconButton
              icon="restore"
              label="되살리기"
              size="sm"
              data-removal=""
              onClick={() => setRemoved(false)}
            />
          </Show>
        </div>
      </div>
      <Show when={props.correcting && !props.line.removed}>
        <Correction
          line={props.line}
          setlists={props.setlists}
          onSave={change}
          onClose={() => {
            props.onCorrect(false);
            focusNext(`#${lineElementId(props.line.id)} [data-correct]`);
          }}
        />
      </Show>
    </li>
  );
}

/** Says what a line is, and changes it on `저장`. Ctrl+Tab switches the kind. */
function Correction(props: {
  line: Line;
  setlists: Setlists;
  onSave: (values: Partial<Line>) => void;
  onClose: () => void;
}) {
  const [kind, setKind] = createSignal<Kind>(() => (props.line.song ? "song" : "other"));
  const [song, setSong] = createSignal<SongInfo | undefined>(() =>
    props.line.linked ? { title: props.line.title, artist: props.line.artist } : undefined,
  );
  const [name, setName] = createSignal(() => props.line.title);
  const [query, setQuery] = createSignal(() => props.line.title);
  // What the last search looked for, so the results stay while the text changes.
  const [searched, setSearched] = createSignal<string>();
  const [naming, setNaming] = createSignal(false);
  let pane: HTMLElement | undefined;

  const results = () =>
    props.setlists
      .songs()
      .filter(({ title, artist }) =>
        normalize(`${title} ${artist}`).includes(normalize(searched() ?? "")),
      );

  function showPane() {
    flush();
    pane?.scrollIntoView({ block: "nearest" });
  }
  onSettled(() => {
    pane?.scrollIntoView({ block: "nearest" });
  });

  function save() {
    if (kind() === "other") {
      const title = name().trim() || props.line.title;
      props.onSave({ title, artist: "", song: false, linked: false });
    } else props.onSave({ ...song(), song: true, linked: song() !== undefined });
    props.onClose();
  }

  return (
    <div
      ref={(element) => (pane = element)}
      class={styles.correction}
      onKeyDown={(event) => switchKind(event, kind, setKind)}
    >
      <Show when={props.line.text}>
        <div class={styles.source}>
          <p>원문</p>
          {props.line.text}
        </div>
      </Show>
      <div class={styles.kind}>
        항목 종류
        <Segmented label="항목 종류" value={kind()} options={[...kinds]} onChange={setKind} />
      </div>
      <Show
        when={kind() === "song"}
        fallback={
          <Field label="이름" inline value={name()} onValueChange={(value) => setName(value)} />
        }
      >
        <div class={styles.part}>
          <p>연결된 곡</p>
          <Show
            when={song()}
            fallback={<p class={styles.none}>연결된 곡이 없어요. 아래에서 찾아 연결해 보세요.</p>}
          >
            {(linked) => (
              <div class={styles.linked}>
                <Icon name="music" />
                <SongText title={linked().title} artist={linked().artist} />
                <IconButton
                  icon="close"
                  label="연결 풀기"
                  size="sm"
                  onClick={() => setSong(undefined)}
                />
              </div>
            )}
          </Show>
        </div>
        <div class={styles.part}>
          <p>곡 찾기</p>
          <div class={styles.find}>
            <SearchField
              label="연결할 곡 찾기"
              placeholder="곡명이나 아티스트"
              value={query()}
              onInput={setQuery}
              onSubmit={() => {
                setSearched(query());
                showPane();
              }}
            />
            <Button
              onClick={() => {
                setSearched(query());
                showPane();
              }}
            >
              찾기
            </Button>
          </div>
          <Show when={searched() !== undefined}>
            <ul class={styles.results}>
              <For
                each={results()}
                fallback={<li class={styles.none}>맞는 곡을 찾지 못했어요.</li>}
              >
                {(found) => (
                  <li>
                    <SongText title={found.title} artist={found.artist} />
                    <Button
                      variant="ghost"
                      size="sm"
                      icon="add"
                      aria-label={`${found.title} 연결`}
                      onClick={() => {
                        setSong(found);
                        setSearched(undefined);
                        showPane();
                      }}
                    >
                      연결
                    </Button>
                  </li>
                )}
              </For>
            </ul>
          </Show>
          <Show
            when={naming()}
            fallback={
              <span>
                <Button
                  variant="ghost"
                  size="sm"
                  icon="add"
                  onClick={() => {
                    setNaming(true);
                    showPane();
                  }}
                >
                  새로 추가
                </Button>
              </span>
            }
          >
            <div class={styles.newSong}>
              <p>곡 정보 추가</p>
              <NewLine
                title={props.line.title}
                artist={props.line.artist}
                kind="song"
                submitLabel="추가하고 연결"
                onCancel={() => setNaming(false)}
                onSubmit={(info) => {
                  props.setlists.addSong(info);
                  setSong(info);
                  setNaming(false);
                }}
              />
            </div>
          </Show>
        </div>
      </Show>
      <div class={styles.buttons}>
        <Button variant="ghost" size="sm" onClick={() => props.onClose()}>
          취소
        </Button>
        <Button variant="primary" size="sm" onClick={save}>
          저장
        </Button>
      </div>
    </div>
  );
}

const normalize = (text: string) => text.normalize("NFKC").toLowerCase().trim();

function switchKind(event: KeyboardEvent, kind: () => Kind, setKind: (kind: Kind) => void) {
  if (event.key !== "Tab" || !event.ctrlKey) return;
  event.preventDefault();
  setKind(kind() === "song" ? "other" : "song");
}

/** Names a line and, for a song, its artist. */
function NewLine(props: {
  title: string;
  artist?: string;
  kind: Kind;
  submitLabel: string;
  onCancel: () => void;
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
      <Field
        label={props.kind === "song" ? "곡명" : "이름"}
        inline
        value={title()}
        onValueChange={(value) => setTitle(value)}
      />
      <Show when={props.kind === "song"}>
        <Field
          label="아티스트"
          inline
          value={artist()}
          onValueChange={(value) => setArtist(value)}
        />
      </Show>
      <div class={styles.buttons}>
        <Button variant="ghost" size="sm" onClick={() => props.onCancel()}>
          취소
        </Button>
        <Button type="submit" variant="primary" size="sm" disabled={!ready()}>
          {props.submitLabel}
        </Button>
      </div>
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
      <Icon name="search" />
      <Combobox
        label="곡명으로 찾아 추가"
        query={query()}
        onQueryChange={(value) => {
          if (value && fixedAt() === undefined) setFixedAt(at());
          setQuery(value);
        }}
        options={props.setlists.songs().map((song, index) => ({
          value: String(index),
          label: song.title,
          description: song.artist,
        }))}
        optionIcon="music"
        onSelect={(index) => add(props.setlists.songs()[Number(index)], true)}
        createLabel="새로 추가"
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
        titleLook="heading"
        open={naming()}
        onOpenChange={(open) => !open && setNaming(false)}
        side="top"
        anchor={bar()}
        wide
        action={<Segmented label="종류" value={kind()} options={[...kinds]} onChange={setKind} />}
      >
        <div class={styles.newEntry} onKeyDown={(event) => switchKind(event, kind, setKind)}>
          <NewLine
            title={query()}
            kind={kind()}
            submitLabel="추가"
            onCancel={() => {
              clear();
              focusNext("#setlist-add input");
            }}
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
