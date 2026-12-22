import { toast } from "@ui-sdk/solid/toast";
import { createSignal } from "solid-js";
import type { DeletedDto, ItemId } from "../desktop/bindings";
import type { LiveSource } from "../live/source";
import { fail } from "../organize/organizer";
import { confirm } from "../ui/components/dialog";
import type { Video } from "./video-actions";

/** Moves saved files to the trash and back. */
export type Deletion = ReturnType<typeof createDeletion>;

export function createDeletion(options: {
  source: () => Pick<LiveSource, "deleteMedia" | "restore">;
  /** Runs after each change, for lists that the Archive fills. */
  onChanged: () => void;
}) {
  const [changed, setChanged] = createSignal<ReadonlySet<ItemId>>();
  function report(items: ItemId[]) {
    setChanged(new Set(items));
    options.onChanged();
  }

  async function restore(deleted: DeletedDto[]) {
    let problem: unknown;
    for (const { item, version } of deleted) {
      try {
        await options.source().restore(item, version);
      } catch (error) {
        problem ??= error;
      }
    }
    if (problem !== undefined) fail(problem, "복원하지 못했어요.");
    report(deleted.map(({ item }) => item));
  }

  /** Asks first. Returns whether the person agreed. */
  async function ask(videos: Video[]) {
    const one = videos.length === 1 ? videos[0] : undefined;
    const agreed = await confirm({
      title: one ? "영상을 삭제할까요?" : `영상 ${videos.length}개를 삭제할까요?`,
      description:
        "저장한 파일을 휴지통으로 옮기고 7일 뒤에 지워요. 제목과 설명, 메모, 클립, 채팅은 남아요.",
      detail: one?.title,
      confirmLabel: "삭제",
      danger: true,
    });
    if (agreed) void remove(videos);
    return agreed;
  }

  async function remove(videos: Video[]) {
    try {
      const { deleted, problem } = await options.source().deleteMedia(videos.map(({ id }) => id));
      if (deleted.length)
        toast.success(`${deleted.length}개를 삭제했어요.`, {
          action: { label: "되돌리기", onAction: () => void restore(deleted) },
        });
      if (problem !== null)
        fail(problem, `${videos.length - deleted.length}개를 삭제하지 못했어요.`);
    } catch (error) {
      fail(error, "삭제하지 못했어요.");
    }
    report(videos.map(({ id }) => id));
  }

  return {
    ask,
    /** Tells that the media of `items` moved outside `ask`, as when Settings restores one. */
    report,
    /** The items whose media last went to the trash or came back, a new set with each change. */
    changed,
  };
}
