import type { JSX } from "@solidjs/web";
import { createMemo, Show, useContext } from "solid-js";
import type { QualityDto } from "../desktop/bindings";
import { QualityItems } from "../downloads/save-menu";
import { itemStep } from "../downloads/step";
import { SaveToCollection } from "../organize/new-collection";
import { useOrganizer } from "../organize/organizer";
import { IconButton } from "../ui/components/button";
import { Menu } from "../ui/components/menu";
import { Videos, type Video } from "./video-actions";

/** What selection mode does with `videos`. `children` go before deleting. */
export function SelectionActions(props: {
  videos: Video[];
  /** The person's own list that shows them. */
  list?: string;
  onDone: () => void;
  children?: JSX.Element;
}) {
  const organizer = useOrganizer();
  const { downloads, live, hidden, deletion } = useContext(Videos);
  /** Each read of the prop can filter the whole list again. */
  const videos = createMemo(() => props.videos);
  /** The ones that a save would fetch: on YouTube, not saved, over, and without a job under way. */
  const unsaved = createMemo(() =>
    videos().filter((video) => {
      if (!video.youtube || video.media !== "metadataOnly" || video.airing) return false;
      const step = itemStep(downloads, live, video.id);
      return !step || step.status === "failed";
    }),
  );
  function save(quality: QualityDto) {
    for (const video of unsaved()) downloads.save(video.id, quality);
    props.onDone();
  }
  const ids = createMemo(() => videos().map((video) => video.id));
  /** Only hidden ones are chosen, which can show again. */
  const allHidden = createMemo(() => ids().length > 0 && ids().every(hidden.has));
  function hide() {
    hidden.set(ids(), !allHidden());
    props.onDone();
  }
  const saved = () => videos().filter((video) => video.media === "saved");
  async function remove() {
    if (await deletion.ask(saved())) props.onDone();
  }
  return (
    <>
      <Menu
        align="end"
        trigger={(trigger) => (
          <IconButton
            {...trigger}
            icon="download"
            label="다운로드"
            size="sm"
            disabled={!unsaved().length}
          />
        )}
      >
        <QualityItems onSave={save} />
      </Menu>
      <Show when={organizer}>
        {(organizer) => (
          <SaveToCollection
            organizer={organizer()}
            items={ids()}
            except={props.list}
            onSaved={props.onDone}
            trigger={(trigger) => (
              <IconButton
                {...trigger}
                icon="playlistAdd"
                label="재생목록에 저장"
                size="sm"
                disabled={!videos().length}
              />
            )}
          />
        )}
      </Show>
      <IconButton
        icon={allHidden() ? "show" : "hide"}
        label={allHidden() ? "다시 보이기" : "숨기기"}
        size="sm"
        disabled={!videos().length}
        onClick={hide}
      />
      {props.children}
      <IconButton
        icon="trash"
        label="삭제"
        size="sm"
        disabled={!saved().length}
        onClick={() => void remove()}
      />
    </>
  );
}
