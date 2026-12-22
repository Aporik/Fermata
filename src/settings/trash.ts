import { toast } from "@ui-sdk/solid/toast";
import { createSignal } from "solid-js";
import type { ItemId, TrashDto, TrashEntryDto, VersionId } from "../desktop/bindings";
import { bytes } from "../import/format";
import { daysLeft } from "../live/describe";
import type { LiveSource } from "../live/source";
import { confirm } from "../ui/components/dialog";
import { toastError } from "../ui/components/error-text";
import { createReading } from "../ui/reading";

export type Trash = ReturnType<typeof createTrash>;

/** The Archive's `trash/`: discarded files to restore or to delete for good. */
export function createTrash(options: {
  source: () => LiveSource;
  /** The trash changed, and the media of `restored` may be back. */
  onChanged: (restored: ItemId[]) => void;
}) {
  const reading = createReading<TrashDto>({
    read: async () => {
      const { size, entries } = await options.source().trash();
      // What goes first comes first, and what waits for the person comes last.
      return { size, entries: entries.toSorted((a, b) => expiry(a) - expiry(b)) };
    },
  });
  /** The path of the entry that comes back, or `all` while the trash is emptied. */
  const [running, setRunning] = createSignal<string>();
  async function run(
    name: string,
    words: { done: string; failed: string },
    restored: ItemId[],
    task: () => Promise<void>,
  ) {
    if (running()) return;
    setRunning(name);
    try {
      await task();
      toast.success(words.done);
    } catch (error) {
      toastError(words.failed, error);
    } finally {
      options.onChanged(restored);
      await reading.reload();
      setRunning(undefined);
    }
  }
  return {
    reading,
    running,
    restore: (path: string, item: ItemId, version: VersionId) =>
      run(path, { done: "복원했어요.", failed: "복원하지 못했어요." }, [item], () =>
        options.source().restore(item, version),
      ),
    async empty(found: TrashDto) {
      const agreed = await confirm({
        title: "휴지통을 비울까요?",
        description: "휴지통의 파일을 지금 지워요. 지운 파일은 복원할 수 없어요.",
        detail: describeTrash(found),
        confirmLabel: "비우기",
        danger: true,
      });
      if (!agreed) return;
      const words = { done: "휴지통을 비웠어요.", failed: "휴지통을 비우지 못했어요." };
      await run("all", words, [], () =>
        options.source().deleteTrash(found.entries.map((entry) => entry.path)),
      );
    },
  };
}

/** Such as `3개 · 4.1 GB`. */
export function describeTrash({ size, entries }: TrashDto) {
  if (!entries.length) return "비어 있음";
  return `${entries.length}개` + (size === null ? "" : ` · ${bytes(size)}`);
}

export function deletion(expires: string) {
  const days = daysLeft(expires);
  return days ? `${days}일 뒤 삭제` : "곧 삭제";
}

const expiry = ({ version }: TrashEntryDto) =>
  version?.expires ? Date.parse(version.expires) : Number.MAX_SAFE_INTEGER;
