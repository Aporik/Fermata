import type { JSX } from "@solidjs/web";
import { DialogClose } from "@ui-sdk/solid/dialog";
import { toast } from "@ui-sdk/solid/toast";
import { createMemo, createSignal, onSettled, Repeat, Show } from "solid-js";
import type { ItemId, UserWorkDto } from "../desktop/bindings";
import type { LibrarySource } from "../library/source";
import { firstTime, noteHref } from "../organize/moments";
import { fail, type Organizer } from "../organize/organizer";
import { TimedText } from "../organize/timed-text";
import { Button, IconButton } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { toastError } from "../ui/components/error-text";
import { ContextMenu, MenuItem, MenuSeparator } from "../ui/components/menu";
import { SelectMark } from "../ui/components/select-mark";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { Thumbnail } from "../ui/components/thumbnail";
import { Viewer } from "../ui/components/viewer";
import { createKept } from "../ui/layout/kept-scroll";
import { BAR_COVERS } from "../ui/layout/list-bar";
import { columnsIn, masonry } from "../ui/layout/placed";
import type { ListControls } from "../ui/layout/grid-keys";
import { PlacedList } from "../ui/layout/placed-list";
import { PublishedDate } from "../videos/published-date";
import { askToDelete } from "./ask-to-delete";
import { createNoteHeights, excerptOf } from "./note-heights";
import styles from "./notes.module.css";
import { RecordArea, RecordAreaSkeleton, type Narrow } from "./record-area";
import { copiedNote, sortNotes, titleOf, type Note, type NoteSort } from "./view";

const sorts: { value: NoteSort; label: string }[] = [
  { value: "newest", label: "최신순" },
  { value: "oldest", label: "오래된순" },
  { value: "title", label: "제목순" },
];

const keyOf = (note: Note) => note.id;
const GAP = 12;
/** The narrowest a card gets while there is room for more columns. */
const LEAST = 240;

const hrefOf = ({ item }: Note, seconds: number | undefined) => item && noteHref(item, seconds);

async function copy(note: Note) {
  try {
    await navigator.clipboard.writeText(copiedNote(note));
    toast.success("메모를 복사했어요.");
  } catch (error) {
    toastError("메모를 복사하지 못했어요.", error);
  }
}

/** Opens Watch with the note beside it, at `seconds` or at the note's first time. */
function watch(note: Note, seconds = firstTime(note.text)) {
  const href = hrefOf(note, seconds);
  if (href) location.hash = href;
}

/** The person's notes as a wall of cards, each as tall as its text. */
export function Notes(props: {
  /** What the search and the channel leave. */
  notes: Note[];
  /** How many there are without them. */
  total: number;
  narrow: Narrow;
  organizer: Organizer;
  library: LibrarySource;
  /** What an item holds after an edit here. */
  onSaved: (item: ItemId, saved: UserWorkDto) => void;
}) {
  const [sort, setSort] = createKept<NoteSort>("records notes sort", "newest");
  const [viewed, setViewed] = createSignal<string>();
  const [open, setOpen] = createSignal(false);
  let list: ListControls | undefined;
  let ruler!: HTMLDivElement;
  const [heightsOf, forget] = createNoteHeights(() => ruler);
  /** Counts what changed how text is set. */
  const [set, setSet] = createSignal(0);
  onSettled(() => {
    // The first text on the page may come before its font does.
    const again = () => {
      forget();
      setSet((count) => count + 1);
    };
    document.fonts.addEventListener("loadingdone", again);
    return () => document.fonts.removeEventListener("loadingdone", again);
  });

  const shown = createMemo(() => sortNotes(props.notes, sort()));
  const current = () => shown().find((note) => keyOf(note) === viewed());

  /** Asks first, since a deleted note cannot come back. Resolves whether all of them are gone. */
  async function remove(notes: Note[]) {
    if (!(await askToDelete("메모", notes.map(titleOf), "되돌릴 수 없어요."))) return false;
    try {
      for (const { id } of notes)
        props.onSaved(
          id,
          await props.organizer.enqueue(() => props.organizer.source().setNotes(id, "")),
        );
      return true;
    } catch (error) {
      fail(error, "메모를 삭제하지 못했어요.");
      return false;
    }
  }

  return (
    <>
      <Show
        when={props.total > 0}
        fallback={
          <Empty icon="write" title="메모가 없어요">
            영상 옆 메모에서 적을 수 있어요.
          </Empty>
        }
      >
        <div ref={(element) => (ruler = element)} class={styles.ruler} aria-hidden="true" />
        <RecordArea
          narrow={props.narrow}
          sort={sort()}
          sorts={sorts}
          onSort={setSort}
          items={shown()}
          key={keyOf}
          actions={(notes, end) => (
            <IconButton
              icon="trash"
              label="삭제"
              size="sm"
              disabled={!notes().length}
              onClick={() => void remove(notes()).then((over) => over && end())}
            />
          )}
        >
          {(selection) => (
            <PlacedList
              ref={(controls) => (list = controls)}
              label="메모"
              items={shown()}
              key={keyOf}
              place={(width) => {
                set();
                const columns = columnsIn(width, LEAST, GAP);
                return masonry(heightsOf(shown(), columns.width), columns, GAP);
              }}
              covered={BAR_COVERS}
              chosen={selection.chosen()}
              onChoose={selection.setChosen}
            >
              {(note, style) => (
                <NoteCard
                  note={note()}
                  style={style()}
                  image={imageOf(props.library, note())}
                  selection={selection.of(keyOf(note()))}
                  onOpen={() => {
                    setViewed(keyOf(note()));
                    setOpen(true);
                  }}
                  onDelete={() => void remove([note()])}
                />
              )}
            </PlacedList>
          )}
        </RecordArea>
      </Show>
      <Viewer
        label="메모 보기"
        open={open() && current() !== undefined}
        onOpenChange={setOpen}
        origin={() => list?.cardOf(viewed() ?? "")}
        onDelete={() => {
          const note = current();
          if (note) void remove([note]);
        }}
      >
        <Show when={current()}>
          {(note) => (
            <WholeNote
              note={note()}
              image={imageOf(props.library, note())}
              onDelete={() => void remove([note()])}
            />
          )}
        </Show>
      </Viewer>
    </>
  );
}

const imageOf = (library: LibrarySource, { item }: Note) => item && library.thumbnailUrl(item);

/** The video of a note and when the note was last changed. */
function NoteSource(props: { note: Note; image: string | undefined; large?: boolean }) {
  return (
    <div class={styles.source} data-large={props.large ? "" : undefined}>
      <span class={styles.thumbnail}>
        <Thumbnail shape="compact" image={props.image} />
      </span>
      <div class={styles.names}>
        <p class={styles.title}>{titleOf(props.note)}</p>
        <p class={styles.meta}>
          <Show when={props.note.item}>
            {(item) => <span class={styles.channel}>{item().channelName}</span>}
          </Show>
          <PublishedDate published={{ precision: "exact", at: props.note.edited }} />
        </p>
      </div>
    </div>
  );
}

function NoteCard(props: {
  note: Note;
  style: JSX.CSSProperties;
  image: string | undefined;
  selection: { selected: boolean; onToggle?: () => void } | undefined;
  onOpen: () => void;
  onDelete: () => void;
}) {
  const label = () => `${titleOf(props.note)} 메모`;
  return (
    <ContextMenu
      disabled={props.selection !== undefined}
      menu={
        <>
          <MenuItem
            icon="film"
            disabled={!hrefOf(props.note, undefined)}
            onSelect={() => watch(props.note)}
          >
            원래 영상으로
          </MenuItem>
          <MenuSeparator />
          <MenuItem icon="copy" onSelect={() => void copy(props.note)}>
            메모 복사
          </MenuItem>
          <MenuSeparator />
          <MenuItem icon="trash" danger onSelect={props.onDelete}>
            삭제
          </MenuItem>
        </>
      }
      render={(trigger, content) => (
        <li
          {...trigger}
          class={styles.card}
          style={props.style}
          data-selected={props.selection?.selected ? "" : undefined}
          data-selecting={props.selection ? "" : undefined}
        >
          <div class={styles.text}>
            <TimedText
              text={excerptOf(props.note.text)}
              disabled={!hrefOf(props.note, undefined)}
              onSeek={(seconds) => watch(props.note, seconds)}
            />
          </div>
          <NoteSource note={props.note} image={props.image} />
          <Show
            when={props.selection}
            fallback={
              <button
                type="button"
                data-card=""
                class={styles.target}
                aria-label={label()}
                onClick={props.onOpen}
              />
            }
          >
            {(selection) => (
              <>
                <button
                  type="button"
                  role="checkbox"
                  aria-checked={selection().selected ? "true" : "false"}
                  data-card=""
                  class={styles.target}
                  aria-label={label()}
                  onClick={() => selection().onToggle?.()}
                />
                <SelectMark plain selected={selection().selected} />
              </>
            )}
          </Show>
          {content}
        </li>
      )}
    />
  );
}

function WholeNote(props: { note: Note; image: string | undefined; onDelete: () => void }) {
  const plays = () => hrefOf(props.note, undefined) !== undefined;
  return (
    <div class={styles.whole}>
      <header class={styles.header}>
        <NoteSource large note={props.note} image={props.image} />
        <DialogClose
          render={(close) => <IconButton {...close} icon="close" label="닫기" keys="Esc" />}
        />
      </header>
      <div class={styles.reading} tabindex={0} role="region" aria-label="메모 내용">
        <TimedText
          text={props.note.text}
          disabled={!plays()}
          onSeek={(seconds) => watch(props.note, seconds)}
        />
      </div>
      <footer class={styles.footer}>
        <span class={styles.delete}>
          <Button icon="trash" variant="ghost" onClick={props.onDelete}>
            삭제
          </Button>
        </span>
        <Button icon="copy" variant="ghost" onClick={() => void copy(props.note)}>
          메모 복사
        </Button>
        <Button icon="film" disabled={!plays()} onClick={() => watch(props.note)}>
          원래 영상으로
        </Button>
      </footer>
    </div>
  );
}

/** Lines of the notes to come, card by card. */
const places = [3, 1, 6, 2, 4, 2, 5, 1, 3, 4, 2, 6];

export function NotesSkeleton(props: { label: string }) {
  return (
    <RecordAreaSkeleton>
      <div class={[styles.places, skeleton.place]} role="status" aria-label={props.label}>
        <Repeat count={places.length}>
          {(card) => (
            <div class={styles.placeCard}>
              <Repeat count={places[card]}>
                {(line) => <Bar width={`${90 - ((card + line) % 4) * 14}%`} />}
              </Repeat>
              <div class={styles.placeSource}>
                <Bar width="60%" />
              </div>
            </div>
          )}
        </Repeat>
      </div>
    </RecordAreaSkeleton>
  );
}
