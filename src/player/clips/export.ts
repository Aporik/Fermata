import { toast } from "@ui-sdk/solid/toast";
import type { ExportMode, ExportTarget, Exported, ItemId } from "../../desktop/bindings";
import type { PlayerSource } from "../source";
import { toastError } from "../../ui/components/error-text";

/** Where the last export went. The next one starts there until Fermata quits. */
let lastFolder: string | null = null;

interface Export {
  item: ItemId;
  target: ExportTarget;
  /** Names what is written in the toast. */
  name: string;
}

type ExportSource = Pick<PlayerSource, "pickExportFolder" | "exportClip" | "cancelExport">;

/** Asks for a folder and writes a clip or a song there, with its progress and a cancel in a toast. */
export function exportTo({
  source,
  mode,
  ...one
}: Export & { source: ExportSource; mode: ExportMode }) {
  return exportAll({ source, mode, exports: [one] });
}

/** Asks for one folder and writes `exports` there, one after another. Resolves once it has begun. */
export async function exportAll(options: {
  source: ExportSource;
  exports: Export[];
  mode: ExportMode;
  /** Names of what was chosen too but cannot be written, for the toast at the end. */
  left?: string[];
}): Promise<boolean> {
  const { source, exports, mode, left = [] } = options;
  let folder: string | null;
  try {
    folder = await source.pickExportFolder(lastFolder);
  } catch (error) {
    toastError("내보내지 못했어요.", error);
    return false;
  }
  if (folder === null) return false;
  lastFolder = folder;
  void writeAll(source, exports, mode, folder, left);
  return true;
}

async function writeAll(
  source: ExportSource,
  exports: Export[],
  mode: ExportMode,
  folder: string,
  left: string[],
) {
  let current: Export | undefined;
  let cancelled = false;
  const id = toast.loading("내보내는 중", {
    description: exports[0]?.name,
    action: {
      label: "취소",
      onAction: () => {
        cancelled = true;
        if (current) void source.cancelExport(current.target.id).catch(() => undefined);
      },
    },
  });
  const files: Exported[] = [];
  /** The names of those that were not written, and what tells why the first one failed. */
  const missed = [...left];
  let explain: (() => void) | undefined;
  const miss = (name: string, why: () => void) => {
    missed.push(name);
    explain ??= why;
  };
  for (const [index, one] of exports.entries()) {
    if (cancelled) break;
    current = one;
    const place = exports.length > 1 ? ` (${index + 1}/${exports.length})` : "";
    toast.update(id, { title: `내보내는 중${place}`, description: one.name });
    let shown = 0;
    try {
      const result = await source.exportClip(one.item, one.target, mode, folder, (share) => {
        const percent = Math.min(Math.floor(share * 100), 99);
        if (percent <= shown) return;
        shown = percent;
        toast.update(id, { title: `내보내는 중 ${percent}%${place}` });
      });
      if (result.kind === "saved") files.push(result);
      else if (result.kind !== "cancelled") miss(one.name, () => tell(result));
      // The folder is wrong for all of them.
      if (result.kind === "insideArchive") break;
    } catch (error) {
      miss(one.name, () => toastError("내보내지 못했어요.", error));
    }
  }
  toast.dismiss(id);
  if (files.length > 1) toast.success(`${files.length}개를 내보냈어요.`, { description: folder });
  else for (const result of files) tell(result);
  if (exports.length + left.length > 1 && missed.length)
    toast.error(`${missed.length}개를 내보내지 못했어요.`, { description: missed.join(", ") });
  // One reason is enough to act on.
  explain?.();
}

function tell(result: Exported) {
  switch (result.kind) {
    case "saved":
      toast.success("내보냈어요.", { description: result.file });
      break;
    case "cancelled":
      break;
    case "insideArchive":
      toast.error("아카이브 안에는 내보낼 수 없어요.");
      break;
    case "mixed":
      toast.error("원본 그대로 내보낼 수 없어요.", {
        description: "형식이 다른 파일이 이어져 있어요. 정확하게 잘라 내보내 주세요.",
      });
      break;
    case "empty":
      toast.error("내보낼 장면이 없어요.");
      break;
    case "failed":
      toastError("내보내지 못했어요.", result.detail);
      break;
    default: {
      const _exhaustive: never = result;
      return _exhaustive;
    }
  }
}
