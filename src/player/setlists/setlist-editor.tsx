import { toast } from "@ui-sdk/solid/toast";
import { createMemo, createSignal, flush, For, onSettled, Show } from "solid-js";
import { Button, IconButton } from "../../ui/components/button";
import { Combobox } from "../../ui/components/combobox";
import { Field, SearchField } from "../../ui/components/field";
import { Icon } from "../../ui/components/icon";
import { Popover } from "../../ui/components/popover";
import { Segmented } from "../../ui/components/segmented";
import { TimeField } from "../../ui/components/time-field";
import { SidePanelActions } from "../../ui/layout/side-panel";
import { focusNext } from "./focus-next";
import { Moments, Songs } from "./moment";
import { sameSong, sent, unlinked, type Playback, type Row, type Setlists } from "./setlists";
import type { SongLink } from "./source";
import styles from "./setlist-editor.module.css";

const kinds = [
  { value: "song", label: "곡" },
  { value: "other", label: "비곡" },
] as const;

type Kind = (typeof kinds)[number]["value"];

/** Typing waits this long before it looks for songs. */
const pause = 150;

/** A time field can only reach the end, once the player knows it, or a day without it. */
const limit = (playback: Playback) => playback.duration() || 86_400;

export function SetlistEditor(props: { setlists: Setlists; playback: Playback }) {
  const [correcting, setCorrecting] = createSignal<string>();
  const [bar, setBar] = createSignal<HTMLElement>();

  return (
    <>
      <Moments>
        <For each={props.setlists.rows()} keyed={(row) => rowId(row)}>
          {(row) => (
            <EditLine
              row={row()}
              setlists={props.setlists}
              playback={props.playback}
              correcting={correcting() === rowId(row())}
              onCorrect={(open) => setCorrecting(open ? rowId(row()) : undefined)}
            />
          )}
        </For>
      </Moments>
      <SidePanelActions wide ref={setBar}>
        <AddBar setlists={props.setlists} playback={props.playback} anchor={bar()} />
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
      </SidePanelActions>
    </>
  );
}

const songKey = (song: SongLink) => `${song.kind}:${song.id}`;

function rowId(row: Row) {
  return row.key.kind === "line"
    ? `setlist-line-${row.key.snapshot.slice(0, 12)}-${row.key.line}`
    : `setlist-row-${row.key.id}`;
}

function EditLine(props: {
  row: Row;
  setlists: Setlists;
  playback: Playback;
  correcting: boolean;
  onCorrect: (open: boolean) => void;
}) {
  const change = (values: Partial<Parameters<typeof changeOf>[0]>) =>
    props.setlists.apply({ kind: "change", row: props.row.key, change: changeOf(values) });
  const title = () => props.row.songs[0]?.title ?? "";

  function setRemoved(removed: boolean) {
    void change({ removed }).then(() => focusNext(`#${rowId(props.row)} [data-removal]`));
  }

  return (
    <li
      id={rowId(props.row)}
      class={styles.line}
      data-removed={props.row.removed ? "" : undefined}
      data-dim={props.row.nonSong || props.row.start?.at == null ? "" : undefined}
    >
      <div class={styles.row}>
        <TimeField
          label={`${title()} 시작 시간`}
          value={props.row.start?.at ?? props.row.start?.seconds ?? 0}
          unset={props.row.start?.at == null}
          max={limit(props.playback)}
          onChange={(seconds) => void change({ start: { kind: "at", seconds } })}
          presets={[
            { icon: "position", label: "현재 위치", seconds: () => props.playback.position() },
            ...(props.row.original
              ? [
                  {
                    icon: "reset",
                    label: "원래 시간",
                    select: () => void change({ start: { kind: "original" } }),
                  } as const,
                ]
              : []),
          ]}
        />
        <Songs songs={props.row.songs} />
        <div class={styles.actions}>
          <Show
            when={props.row.removed}
            fallback={
              <>
                <Show when={unlinked(props.row)}>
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
      <Show when={props.correcting && !props.row.removed}>
        <Correction
          row={props.row}
          setlists={props.setlists}
          onSave={(values) => void change(values)}
          onClose={() => {
            props.onCorrect(false);
            focusNext(`#${rowId(props.row)} [data-correct]`);
          }}
        />
      </Show>
    </li>
  );
}

/** A change that names only what it sets. */
function changeOf(values: {
  start?: { kind: "original" } | { kind: "at"; seconds: number };
  nonSong?: boolean;
  links?: SongLink[];
  removed?: boolean;
}) {
  return {
    start: values.start ?? null,
    nonSong: values.nonSong ?? null,
    links: values.links?.map(sent) ?? null,
    removed: values.removed ?? null,
  };
}

/** Says what a line is and which songs it holds, and saves it on `저장`. Ctrl+Tab switches. */
function Correction(props: {
  row: Row;
  setlists: Setlists;
  onSave: (values: { nonSong: boolean; links?: SongLink[] }) => void;
  onClose: () => void;
}) {
  const [kind, setKind] = createSignal<Kind>(() => (props.row.nonSong ? "other" : "song"));
  // Reloads hand over fresh rows, which keep the links being chosen while they hold the same.
  const saved = createMemo(() => props.row.links, {
    equals: (a, b) => a.length === b.length && a.every((link, i) => sameSong(link, b[i] ?? link)),
  });
  const [links, setLinks] = createSignal<SongLink[]>(() => saved());
  const [naming, setNaming] = createSignal(false);
  let pane: HTMLElement | undefined;

  function showPane() {
    flush();
    pane?.scrollIntoView({ block: "nearest" });
  }
  onSettled(() => {
    pane?.scrollIntoView({ block: "nearest" });
  });

  function link(found: SongLink) {
    setLinks((now) => (now.some((known) => sameSong(known, found)) ? now : [...now, found]));
    showPane();
  }

  function save() {
    if (kind() === "other") props.onSave({ nonSong: true });
    else props.onSave({ nonSong: false, links: links() });
    props.onClose();
  }

  return (
    <div
      ref={(element) => (pane = element)}
      class={styles.correction}
      onKeyDown={(event) => switchKind(event, kind, setKind)}
    >
      <Show when={props.row.raw}>
        <div class={styles.source}>{props.row.raw}</div>
      </Show>
      <div class={styles.kind}>
        <Segmented label="항목 종류" value={kind()} options={[...kinds]} onChange={setKind} />
      </div>
      <Show when={kind() === "song"}>
        <Show when={links().length > 0}>
          <ul class={styles.part} aria-label="연결된 곡">
            <For each={links()} keyed={songKey}>
              {(linked) => (
                <li class={styles.linked}>
                  <Icon name="music" />
                  <Songs songs={[linked()]} />
                  <IconButton
                    icon="close"
                    label={`${linked().title} 연결 풀기`}
                    size="sm"
                    onClick={() =>
                      setLinks((now) => now.filter((known) => !sameSong(known, linked())))
                    }
                  />
                </li>
              )}
            </For>
          </ul>
        </Show>
        <Finder
          setlists={props.setlists}
          initial={props.row.songs[0]?.title ?? ""}
          linked={links()}
          onLink={link}
          onShown={showPane}
        />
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
            <NewLine
              title={props.row.songs[0]?.title ?? ""}
              artist={props.row.songs[0]?.artist ?? ""}
              kind="song"
              submitLabel="추가하고 연결"
              onCancel={() => setNaming(false)}
              onSubmit={async (title, artist) => {
                const created = await createSong(props.setlists, title, artist);
                if (!created) return;
                link(created);
                setNaming(false);
              }}
            />
          </div>
        </Show>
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

async function createSong(setlists: Setlists, title: string, artist: string) {
  try {
    return await setlists.source.createSong(title, artist);
  } catch (error) {
    toast.error("곡을 추가하지 못했어요.", { description: String(error) });
    return undefined;
  }
}

/** Looks up songs by the start of their titles as the person types. */
function Finder(props: {
  setlists: Setlists;
  initial: string;
  linked: SongLink[];
  onLink: (song: SongLink) => void;
  onShown: () => void;
}) {
  const [query, setQuery] = createSignal(() => props.initial);
  const suggestions = createSuggestions(props.setlists);
  const shown = () =>
    suggestions.found().filter((found) => !props.linked.some((known) => sameSong(known, found)));

  onSettled(() => suggestions.look(props.initial, 0));

  return (
    <div class={styles.part}>
      <SearchField
        label="연결할 곡 찾기"
        placeholder="곡명"
        value={query()}
        onInput={(value) => {
          setQuery(value);
          suggestions.look(value, pause);
        }}
        onSubmit={() => {
          const first = shown()[0];
          if (first) props.onLink(first);
        }}
      />
      <Show when={shown().length > 0}>
        <ul class={styles.results}>
          <For each={shown()} keyed={songKey}>
            {(found) => (
              <li>
                <Songs songs={[found()]} />
                <Button
                  variant="ghost"
                  size="sm"
                  icon="add"
                  aria-label={`${found().title} 연결`}
                  onClick={() => {
                    props.onLink(found());
                    props.onShown();
                  }}
                >
                  연결
                </Button>
              </li>
            )}
          </For>
        </ul>
      </Show>
    </div>
  );
}

/** Local songs whose titles start like the last text, which only the latest look sets. */
function createSuggestions(setlists: Setlists) {
  const [found, setFound] = createSignal<SongLink[]>([]);
  let asked = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  onSettled(() => () => clearTimeout(timer));

  function look(text: string, delay: number) {
    clearTimeout(timer);
    const ask = ++asked;
    // Results of an older text would let Enter pick a song the new one does not name.
    setFound([]);
    if (!text.trim()) return;
    timer = setTimeout(() => {
      setlists.source.suggest(text).then(
        (songs) => {
          if (ask === asked) setFound(songs);
        },
        () => {
          if (ask === asked) setFound([]);
        },
      );
    }, delay);
  }

  return { found, look, clear: () => look("", 0) };
}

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
  onSubmit: (title: string, artist: string) => void | Promise<void>;
}) {
  const [title, setTitle] = createSignal(() => props.title);
  const [artist, setArtist] = createSignal(() => props.artist ?? "");
  const [busy, setBusy] = createSignal(false);
  const ready = () =>
    !busy() && title().trim() !== "" && (props.kind === "other" || artist().trim() !== "");

  return (
    <form
      class={styles.form}
      onSubmit={(event) => {
        event.preventDefault();
        if (!ready()) return;
        setBusy(true);
        void Promise.resolve(props.onSubmit(title().trim(), artist().trim())).finally(() =>
          setBusy(false),
        );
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
function AddBar(props: { setlists: Setlists; playback: Playback; anchor?: HTMLElement }) {
  const [bar, setBar] = createSignal<HTMLElement>();
  const [query, setQuery] = createSignal("");
  const [fixedAt, setFixedAt] = createSignal<number>();
  const [naming, setNaming] = createSignal(false);
  const [kind, setKind] = createSignal<Kind>("song");
  const suggestions = createSuggestions(props.setlists);
  const at = () => fixedAt() ?? Math.floor(props.playback.position());

  function clear() {
    setQuery("");
    setFixedAt(undefined);
    setNaming(false);
    suggestions.clear();
  }

  async function add(
    row: { title: string; artist: string | null; nonSong: boolean },
    links: SongLink[],
  ) {
    const start = at();
    clear();
    const added = await props.setlists.add({ start, ...row, links: links.map(sent) });
    if (!added) return;
    flush();
    const shown = props.setlists.rows().findLast((row) => row.start?.at === start);
    if (shown) document.getElementById(rowId(shown))?.scrollIntoView({ block: "center" });
  }

  return (
    <div
      ref={setBar}
      id="setlist-add"
      class={styles.add}
      onFocusOut={() =>
        // The time swaps its button for an input, so only the settled focus counts.
        setTimeout(() => {
          if (!bar()?.contains(document.activeElement) && !naming()) clear();
        })
      }
    >
      <TimeField
        label="추가할 시간"
        value={at()}
        max={limit(props.playback)}
        onChange={setFixedAt}
      />
      <Icon name="search" />
      <Combobox
        label="곡명으로 찾아 추가"
        query={query()}
        onQueryChange={(value) => {
          if (value && fixedAt() === undefined) setFixedAt(at());
          setQuery(value);
          suggestions.look(value, pause);
        }}
        options={suggestions.found().map((song, index) => ({
          value: String(index),
          label: song.title,
          description: song.artist,
        }))}
        matched
        optionIcon="music"
        onSelect={(index) => {
          const song = suggestions.found()[Number(index)];
          if (song) void add({ title: song.title, artist: song.artist, nonSong: false }, [song]);
        }}
        createLabel="새로 추가"
        onCreate={() => {
          setKind("song");
          setNaming(true);
        }}
        bare
        side="top"
        anchor={props.anchor ?? bar()}
      />
      <Popover
        title="새로 추가"
        titleLook="heading"
        open={naming()}
        onOpenChange={(open) => {
          if (!open) clear();
        }}
        side="top"
        anchor={props.anchor ?? bar()}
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
            onSubmit={async (title, artist) => {
              if (kind() === "other") return add({ title, artist: null, nonSong: true }, []);
              const created = await createSong(props.setlists, title, artist);
              if (created) await add({ title, artist, nonSong: false }, [created]);
            }}
          />
        </div>
      </Popover>
    </div>
  );
}
