import { For } from "solid-js";
import type { Clip, ExportMode, VersionId } from "../../desktop/bindings";
import { IconButton } from "../../ui/components/button";
import { Menu, MenuItem, MenuSeparator, MenuSub } from "../../ui/components/menu";
import { formatClock } from "../../ui/format";
import styles from "./clips.module.css";

/** What a watch page lends the item's clips. */
export interface ClipTools {
  /**
   * The version that plays now, which a clip marked now is made on. `undefined` while a version
   * plays alone, whose seconds are not the item's clock, so no clip is marked there.
   */
  version: VersionId | undefined;
  /** The item has a picture, so its clips export with one. */
  video: boolean;
  onOpen: (clip: Clip) => void;
  onExport: (clip: Clip, mode: ExportMode) => void;
}

/** An item's clips in the order they were made. A clip plays from its start when chosen. */
export function ClipList(props: {
  clips: Clip[];
  /** The item has a picture, so its clips export with one. */
  video: boolean;
  onOpen: (clip: Clip) => void;
  onRename: (clip: Clip) => void;
  onExport: (clip: Clip, mode: ExportMode) => void;
  onDelete: (clip: Clip) => void;
}) {
  return (
    <ul class={styles.list} aria-label="클립">
      <For each={props.clips} keyed={(clip) => clip.id}>
        {(clip) => (
          <li class={styles.row}>
            <button type="button" class={styles.open} onClick={() => props.onOpen(clip())}>
              <span class={styles.name}>{clip().name}</span>
              <span class={styles.range}>
                {formatClock(clip().start ?? 0)}–{formatClock(clip().end ?? 0)}
              </span>
            </button>
            <Menu
              align="end"
              trigger={(trigger) => (
                <IconButton {...trigger} icon="more" label="클립 메뉴" size="sm" />
              )}
            >
              <MenuItem icon="edit" onSelect={() => props.onRename(clip())}>
                이름 변경
              </MenuItem>
              <MenuSub icon="download" label="내보내기">
                <MenuItem
                  icon="film"
                  disabled={!props.video}
                  onSelect={() => props.onExport(clip(), "copy")}
                >
                  원본 그대로
                </MenuItem>
                <MenuItem
                  icon="clip"
                  disabled={!props.video}
                  onSelect={() => props.onExport(clip(), "exact")}
                >
                  정확하게 자르기
                </MenuItem>
                <MenuItem icon="music" onSelect={() => props.onExport(clip(), "sound")}>
                  소리만
                </MenuItem>
              </MenuSub>
              <MenuSeparator />
              <MenuItem icon="trash" danger onSelect={() => props.onDelete(clip())}>
                삭제
              </MenuItem>
            </Menu>
          </li>
        )}
      </For>
    </ul>
  );
}
