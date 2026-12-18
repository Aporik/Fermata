import { createSignal, onSettled } from "solid-js";
import type { Clip, ClipInput, ItemId, UserWorkDto, VersionId } from "../desktop/bindings";
import { confirm } from "../ui/components/dialog";
import { fail, type Organizer } from "./organizer";

/** Notes are saved this long after typing stops, and when writing ends. */
const PAUSE_MS = 1000;
/** Seconds a clip lasts at least. */
const MIN_CLIP = 0.5;

export type ItemWork = ReturnType<typeof createItemWork>;

/**
 * The person's tags, clips, and notes of the item on a watch page, read when the page opens and
 * saved as they change.
 */
export function createItemWork(options: {
  organizer: Organizer;
  item: () => ItemId;
  /** Where playback is, in the item's clock. */
  position: () => number;
}) {
  const organizer = options.organizer;
  const [work, setWork] = createSignal<UserWorkDto>();
  const [notes, setNotes] = createSignal("");
  /** The notes as last sent, so an unchanged text is not sent again. */
  let sent = "";
  /** Only the answer to the latest tag edit is shown. */
  let tagEdits = 0;
  /** Where a clip being marked starts, until its end is marked. */
  const [marking, setMarking] = createSignal<{ start: number; version: VersionId }>();
  /** The clip whose name is being asked for. */
  const [renaming, setRenaming] = createSignal<Clip>();
  let timer: ReturnType<typeof setTimeout> | undefined;

  function saveClip(clip: ClipInput) {
    return organizer
      .enqueue(() => organizer.source().saveClip(options.item(), clip))
      .then((saved) => {
        setWork((current) => current && { ...current, clips: saved.clips });
        return saved;
      });
  }

  /** Marks the start, then the end, of a new clip, and asks for its name. */
  function mark(version: VersionId) {
    const started = marking();
    const position = options.position();
    if (!started) {
      setMarking({ start: position, version });
      return;
    }
    setMarking(undefined);
    const start = Math.min(started.start, position);
    const end = Math.max(started.start, position);
    // Pressed twice in place: nothing to keep.
    if (end - start < MIN_CLIP) return;
    const name = `클립 ${(work()?.clips.length ?? 0) + 1}`;
    saveClip({ id: null, name, version: started.version, start, end }).then(
      (saved) => setRenaming(saved.clips.at(-1)),
      fail,
    );
  }

  function rename(clip: Clip, name: string) {
    saveClip({ ...clip, name }).catch(fail);
  }

  /** Asks first, since a deleted clip cannot come back. */
  async function remove(clip: Clip) {
    const agreed = await confirm({
      title: `'${clip.name}' 클립을 삭제할까요?`,
      description: "삭제한 클립은 되돌릴 수 없어요.",
      confirmLabel: "삭제",
      danger: true,
    });
    if (!agreed) return;
    organizer
      .enqueue(() => organizer.source().deleteClip(options.item(), clip.id))
      .then((saved) => setWork((current) => current && { ...current, clips: saved.clips }), fail);
  }

  function saveNotes() {
    clearTimeout(timer);
    const text = notes();
    if (!work() || text === sent) return;
    const before = sent;
    sent = text;
    organizer
      .enqueue(() => organizer.source().setNotes(options.item(), text))
      .catch((error: unknown) => {
        // The next pause tries again.
        if (sent === text) sent = before;
        fail(error);
      });
  }

  function writeNotes(text: string) {
    setNotes(text);
    clearTimeout(timer);
    timer = setTimeout(saveNotes, PAUSE_MS);
  }

  function setTags(tags: string[]) {
    const edit = ++tagEdits;
    const item = options.item();
    setWork((current) => current && { ...current, tags });
    organizer
      .enqueue(() => organizer.source().setTags(item, tags))
      .then(
        (saved) => {
          if (edit === tagEdits) setWork((current) => current && { ...current, tags: saved.tags });
        },
        (error: unknown) => {
          fail(error);
          void organizer
            .enqueue(() => organizer.source().userWork(item))
            .then((saved) => {
              if (edit === tagEdits) setWork(saved);
            }, fail);
        },
      );
  }

  onSettled(() => {
    let disposed = false;
    // Through the queue, so a save still on its way from an earlier visit lands first.
    organizer
      .enqueue(() => organizer.source().userWork(options.item()))
      .then(
        (found) => {
          if (disposed) return;
          sent = found.notes;
          setNotes(found.notes);
          setWork(found);
        },
        (error: unknown) => fail(error, "기록을 불러오지 못했어요."),
      );
    return () => {
      disposed = true;
      saveNotes();
    };
  });

  return {
    /** `undefined` until the first read lands. */
    work,
    notes,
    writeNotes,
    saveNotes,
    setTags,
    marking,
    mark,
    renaming,
    setRenaming,
    rename,
    remove,
  };
}
