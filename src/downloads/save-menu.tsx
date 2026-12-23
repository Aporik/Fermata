import { For, Show } from "solid-js";
import type { DownloadStatusDto, FailureReason, QualityDto } from "../desktop/bindings";
import type { IconName } from "../ui/components/icon";
import { MenuItem, MenuSub } from "../ui/components/menu";
import { AgainLabel } from "./again-label";

const qualities: { label: string; icon: IconName; quality: QualityDto }[] = [
  { label: "최고 화질", icon: "download", quality: { kind: "best" } },
  { label: "1080p 이하", icon: "download", quality: { kind: "height", height: 1080 } },
  { label: "720p 이하", icon: "download", quality: { kind: "height", height: 720 } },
  { label: "480p 이하", icon: "download", quality: { kind: "height", height: 480 } },
  { label: "360p 이하", icon: "download", quality: { kind: "height", height: 360 } },
  { label: "오디오만", icon: "music", quality: { kind: "audio" } },
];

/** One menu item per quality that a save can ask for. */
export function QualityItems(props: { onSave: (quality: QualityDto) => void }) {
  return (
    <For each={qualities}>
      {(option) => (
        <MenuItem icon={option.icon} onSelect={() => props.onSave(option.quality)}>
          {option.label}
        </MenuItem>
      )}
    </For>
  );
}

function isRunning(status: DownloadStatusDto | undefined) {
  return !!status && status.state !== "failed";
}

/** A save fetches chat only when info.json lists a replay, so these failures mark a broadcast. */
const chatFailures = new Set<FailureReason>([
  "noChatReplay",
  "chatOff",
  "chatRejected",
  "chatLimited",
  "chatNetwork",
  "chatChanged",
]);

/**
 * Whether a video menu offers its full chat, which only a broadcast has. A chat failure also marks
 * one that no listing does, such as a premiere, and some of its messages point to this menu item.
 */
export function offersChat(broadcast: boolean, status: DownloadStatusDto | undefined) {
  if (broadcast) return true;
  if (status?.state !== "failed" && status?.state !== "retrying" && status?.state !== "blocked")
    return false;
  return chatFailures.has(status.reason);
}

/** Saving a video or its chat, or cancelling the save that runs. */
export function SaveMenuItems(props: {
  status: DownloadStatusDto | undefined;
  /** The item has media, so a save is another one. */
  saved: boolean;
  /** Offers saving the full chat. See {@link offersChat}. */
  chat: boolean;
  /** The item has a chat file. */
  chatSaved: boolean | undefined;
  /** The item's replay is being saved, which saving by hand would not change. */
  promoting?: boolean;
  onSave: (quality: QualityDto) => void;
  onSaveChat: () => void;
  /** What cancelling stops. */
  cancelLabel: string;
  onCancel: () => void;
}) {
  const saves = () => (
    <>
      <MenuSub
        icon="download"
        label={props.saved ? "다시 다운로드" : "다운로드"}
        disabled={props.promoting}
      >
        <QualityItems onSave={(quality) => props.onSave(quality)} />
      </MenuSub>
      <Show when={props.chat}>
        {/* Keeps every earlier chat file, including the Top chat that R1 saved. */}
        <MenuItem icon="comment" onSelect={() => props.onSaveChat()}>
          <AgainLabel done={props.chatSaved} first="채팅 다운로드" again="채팅 다시 다운로드" />
        </MenuItem>
      </Show>
    </>
  );
  return (
    <Show when={isRunning(props.status)} fallback={saves()}>
      {/* Saving by hand runs a waiting retry now. */}
      <Show when={props.status?.state === "retrying"}>{saves()}</Show>
      {/* Publishing moves files into the Archive and cannot stop halfway. */}
      <MenuItem
        icon="close"
        disabled={props.status?.state === "publishing"}
        onSelect={() => props.onCancel()}
      >
        {props.cancelLabel}
      </MenuItem>
    </Show>
  );
}
