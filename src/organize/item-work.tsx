import { createSignal, onSettled, Show } from "solid-js";
import type { Clip, ClipInput, ItemId, UserWorkDto, VersionId } from "../desktop/bindings";
import { ClipList, type ClipTools } from "../player/clips/clip-list";
import { IconButton } from "../ui/components/button";
import { confirm } from "../ui/components/dialog";
import { formatClock } from "../ui/format";
import { SaveToCollection } from "./new-collection";
import { Notes } from "./notes";
import { fail, useOrganizer } from "./organizer";
import { RenameDialog } from "./rename-dialog";
import { TagsButton } from "./tags-button";
import styles from "./item-work.module.css";

/** Notes are saved this long after typing stops, and when writing ends. */
const pause = 1000;
/** Seconds a clip lasts at least. */
const MIN_CLIP = 0.5;

/** The person's favorite mark, collections, tags, and notes of the item beside the player. */
export function ItemWork(props: {
  item: ItemId;
  /** Where playback is, in the item's clock. */
  position: number;
  onSeek: (seconds: number) => void;
  /** Marks, opens, and exports clips, on a watch page that plays the item. */
  clips?: ClipTools;
}) {
  const organizer = useOrganizer();
  return (
    <Show when={organizer}>
      {(organizer) => {
        const [work, setWork] = createSignal<UserWorkDto>();
        const [notes, setNotes] = createSignal("");
        /** The notes as last sent, so an unchanged text is not sent again. */
        let sent = "";
        /** Only the answer to the latest tag edit is shown. */
        let tagEdits = 0;
        /** Where a clip being marked starts, until its end is marked. */
        const [marking, setMarking] = createSignal<{ start: number; version: VersionId }>();
        const [renaming, setRenaming] = createSignal<Clip>();

        function saveClip(clip: ClipInput) {
          return organizer()
            .enqueue(() => organizer().source().saveClip(props.item, clip))
            .then((saved) => {
              setWork((current) => current && { ...current, clips: saved.clips });
              return saved;
            });
        }

        /** Marks the start, then the end, of a new clip, and asks for its name. */
        function mark(version: VersionId) {
          const started = marking();
          if (!started) {
            setMarking({ start: props.position, version });
            return;
          }
          setMarking(undefined);
          const start = Math.min(started.start, props.position);
          const end = Math.max(started.start, props.position);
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
          organizer()
            .enqueue(() => organizer().source().deleteClip(props.item, clip.id))
            .then(
              (saved) => setWork((current) => current && { ...current, clips: saved.clips }),
              fail,
            );
        }
        let timer: ReturnType<typeof setTimeout> | undefined;

        function saveNotes() {
          clearTimeout(timer);
          const text = notes();
          if (!work() || text === sent) return;
          const before = sent;
          sent = text;
          organizer()
            .enqueue(() => organizer().source().setNotes(props.item, text))
            .catch((error: unknown) => {
              // The next pause tries again.
              if (sent === text) sent = before;
              fail(error);
            });
        }

        function setTags(tags: string[]) {
          const edit = ++tagEdits;
          setWork((current) => current && { ...current, tags });
          organizer()
            .enqueue(() => organizer().source().setTags(props.item, tags))
            .then(
              (saved) => {
                if (edit === tagEdits)
                  setWork((current) => current && { ...current, tags: saved.tags });
              },
              (error: unknown) => {
                fail(error);
                void organizer()
                  .enqueue(() => organizer().source().userWork(props.item))
                  .then((saved) => {
                    if (edit === tagEdits) setWork(saved);
                  }, fail);
              },
            );
        }

        onSettled(() => {
          let disposed = false;
          // Through the queue, so a save still on its way from an earlier visit lands first.
          organizer()
            .enqueue(() => organizer().source().userWork(props.item))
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

        return (
          <section class={styles.work} aria-label="내 기록">
            <Show when={work()}>
              {(found) => (
                <>
                  <div class={styles.bar}>
                    <TagsButton
                      tags={found().tags}
                      known={() => organizer().source().tags()}
                      onChange={setTags}
                    />
                    <div class={styles.tools} role="toolbar" aria-label="정리">
                      <Show when={props.clips}>
                        {(tools) => (
                          <IconButton
                            icon="clip"
                            label={
                              marking()
                                ? `클립 끝 표시 · ${formatClock(marking()?.start ?? 0)}부터`
                                : "클립 시작 표시"
                            }
                            shape="tool"
                            active={marking() !== undefined}
                            disabled={tools().version === undefined}
                            onClick={() => {
                              const version = tools().version;
                              if (version) mark(version);
                            }}
                          />
                        )}
                      </Show>
                      <IconButton
                        icon={organizer().isFavorite(props.item) ? "favorited" : "favorite"}
                        label={
                          organizer().isFavorite(props.item)
                            ? "즐겨찾기에서 빼기"
                            : "즐겨찾기에 추가"
                        }
                        shape="tool"
                        onClick={() =>
                          organizer().setFavorite(props.item, !organizer().isFavorite(props.item))
                        }
                      />
                      <SaveToCollection organizer={organizer()} item={props.item} />
                    </div>
                  </div>
                  <Show when={props.clips && found().clips.length > 0 ? props.clips : undefined}>
                    {(tools) => (
                      <ClipList
                        clips={found().clips}
                        video={tools().video}
                        onOpen={(clip) => tools().onOpen(clip)}
                        onRename={setRenaming}
                        onExport={(clip, mode) => tools().onExport(clip, mode)}
                        onDelete={(clip) => void remove(clip)}
                      />
                    )}
                  </Show>
                  <Notes
                    text={notes()}
                    position={props.position}
                    onChange={(text) => {
                      setNotes(text);
                      clearTimeout(timer);
                      timer = setTimeout(saveNotes, pause);
                    }}
                    onDone={saveNotes}
                    onSeek={props.onSeek}
                  />
                </>
              )}
            </Show>
            <RenameDialog
              label="클립 이름"
              name={renaming()?.name}
              onClose={() => setRenaming(undefined)}
              onSave={(name) => {
                const clip = renaming();
                if (clip) rename(clip, name);
              }}
            />
          </section>
        );
      }}
    </Show>
  );
}
