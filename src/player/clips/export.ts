import { toast } from "@ui-sdk/solid/toast";
import type { ExportMode, ExportTarget, Exported, ItemId } from "../../desktop/bindings";
import type { PlayerSource } from "../source";
import { toastError } from "../../ui/components/error-text";

/** Where the last export went. The next one starts there until Fermata quits. */
let lastFolder: string | null = null;

/** Asks for a folder and writes a clip or a song there, with its progress and a cancel in a toast. */
export async function exportTo(options: {
  source: Pick<PlayerSource, "pickExportFolder" | "exportClip" | "cancelExport">;
  item: ItemId;
  target: ExportTarget;
  /** Names what is written in the toast. */
  name: string;
  mode: ExportMode;
}) {
  const { source, item, target, name, mode } = options;
  let toastId: string | undefined;
  try {
    const folder = await source.pickExportFolder(lastFolder);
    if (folder === null) return;
    lastFolder = folder;
    const id = toast.loading("내보내는 중", {
      description: name,
      action: {
        label: "취소",
        onAction: () => void source.cancelExport(target.id).catch(() => undefined),
      },
    });
    toastId = id;
    let shown = 0;
    const result = await source.exportClip(item, target, mode, folder, (share) => {
      const percent = Math.min(Math.floor(share * 100), 99);
      if (percent <= shown) return;
      shown = percent;
      toast.update(id, { title: `내보내는 중 ${percent}%` });
    });
    toast.dismiss(id);
    tell(result);
  } catch (error) {
    if (toastId !== undefined) toast.dismiss(toastId);
    toastError("내보내지 못했어요.", error);
  }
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
