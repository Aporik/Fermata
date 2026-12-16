import { For, Show } from "solid-js";
import type { DownloadStatusDto, QualityDto } from "../desktop/bindings";
import type { IconName } from "../ui/components/icon";
import { MenuItem, MenuSub } from "../ui/components/menu";

const qualities: { label: string; icon: IconName; quality: QualityDto }[] = [
  { label: "최고 화질", icon: "download", quality: { kind: "best" } },
  { label: "1080p 이하", icon: "download", quality: { kind: "height", height: 1080 } },
  { label: "720p 이하", icon: "download", quality: { kind: "height", height: 720 } },
  { label: "480p 이하", icon: "download", quality: { kind: "height", height: 480 } },
  { label: "360p 이하", icon: "download", quality: { kind: "height", height: 360 } },
  { label: "오디오만", icon: "music", quality: { kind: "audio" } },
];

export function isRunning(status: DownloadStatusDto | undefined) {
  return !!status && status.state !== "failed";
}

/** The first group of a video menu: saving it, or cancelling the save that runs. */
export function SaveMenuItems(props: {
  status: DownloadStatusDto | undefined;
  onSave: (quality: QualityDto) => void;
  onCancel: () => void;
}) {
  const save = (label: string) => (
    <MenuSub icon="download" label={label}>
      <For each={qualities}>
        {(option) => (
          <MenuItem icon={option.icon} onSelect={() => props.onSave(option.quality)}>
            {option.label}
          </MenuItem>
        )}
      </For>
    </MenuSub>
  );
  return (
    <Show when={isRunning(props.status)} fallback={save("저장")}>
      {/* Saving by hand runs a waiting retry now. */}
      <Show when={props.status?.state === "retrying" && props.status.at !== null}>
        {save("지금 저장")}
      </Show>
      {/* Publishing moves files into the Archive and cannot stop halfway. */}
      <MenuItem
        icon="close"
        disabled={props.status?.state === "publishing"}
        onSelect={() => props.onCancel()}
      >
        저장 취소
      </MenuItem>
    </Show>
  );
}
