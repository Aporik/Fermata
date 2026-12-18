import { createSignal, onSettled, Show } from "solid-js";
import type { ItemId, UserWorkDto } from "../desktop/bindings";
import { IconButton } from "../ui/components/button";
import { SaveToCollection } from "./new-collection";
import { Notes } from "./notes";
import { fail, useOrganizer } from "./organizer";
import { TagsButton } from "./tags-button";
import styles from "./item-work.module.css";

/** Notes are saved this long after typing stops, and when writing ends. */
const pause = 1000;

/** The person's favorite mark, collections, tags, and notes of the item beside the player. */
export function ItemWork(props: {
  item: ItemId;
  /** Where playback is, in the item's clock. */
  position: number;
  onSeek: (seconds: number) => void;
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
          </section>
        );
      }}
    </Show>
  );
}
