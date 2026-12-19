import { createSignal, Show } from "solid-js";
import type { ExportMode } from "../../desktop/bindings";
import { Button } from "../../ui/components/button";
import { CancelButton, Dialog } from "../../ui/components/dialog";
import { Segmented } from "../../ui/components/segmented";
import { StatusChip } from "../../ui/components/status";
import { TimeField } from "../../ui/components/time-field";
import type { Row } from "../setlists/setlists";
import type { Track } from "../tracks";
import styles from "./song-export.module.css";

/** A setlist row and its performance on the player's bar. */
export interface Performance {
  row: Row;
  track: Track;
}

/** What is written, in seconds on the bar. */
export interface SongRange {
  start: number;
  end: number;
  title: string;
  artist: string | null;
}

const modes = [
  { value: "copy", label: "원본 그대로", icon: "film" },
  { value: "exact", label: "정확하게 자르기", icon: "clip" },
  { value: "sound", label: "소리만", icon: "music" },
] satisfies { value: ExportMode; label: string; icon: "film" | "clip" | "music" }[];

/** Asks for the range and form of a performance's file. Stays mounted, so a menu can open it. */
export function SongExportDialog(props: {
  /** The performance to write, while the dialog is open. */
  song: Performance | undefined;
  /** Seconds of the bar, or `Infinity` while unknown. */
  duration: number;
  position: () => number;
  /** The item has a picture. */
  video: boolean;
  onClose: () => void;
  onExport: (range: SongRange, mode: ExportMode) => void;
}) {
  const [start, setStart] = createSignal<number>();
  const [end, setEnd] = createSignal<number>();
  const [mode, setMode] = createSignal<ExportMode>();
  // Whole seconds that hold the whole track, within the media.
  const first = () => Math.max(Math.floor(props.song?.track.start ?? 0), 0);
  const last = () => Math.min(Math.ceil(props.song?.track.end ?? 0), props.duration);
  const from = () => start() ?? first();
  const until = () => end() ?? last();
  const chosen = () => mode() ?? (props.video ? "copy" : "sound");
  const songs = () => props.song?.row.songs ?? [];
  const title = () =>
    songs()
      .map((song) => song.title)
      .join(" + ");
  const artist = () => {
    const artists = [...new Set(songs().flatMap((song) => (song.artist ? [song.artist] : [])))];
    return artists.length > 0 ? artists.join(", ") : null;
  };

  function close() {
    setStart(undefined);
    setEnd(undefined);
    setMode(undefined);
    props.onClose();
  }

  function write() {
    if (from() >= until()) return;
    props.onExport({ start: from(), end: until(), title: title(), artist: artist() }, chosen());
    close();
  }

  const now = { icon: "position", label: "현재 위치", seconds: () => props.position() } as const;

  return (
    <Dialog
      open={props.song !== undefined}
      title="이 곡 추출"
      description={artist() ? `${title()} - ${artist()}` : title()}
      onOpenChange={(open) => !open && close()}
      actions={
        <>
          <CancelButton />
          <Button variant="primary" disabled={from() >= until()} onClick={write}>
            내보내기
          </Button>
        </>
      }
    >
      <div class={styles.form}>
        <div class={styles.bounds}>
          <span class={styles.bound}>
            시작
            <TimeField
              label="시작"
              value={from()}
              max={props.duration}
              onChange={setStart}
              presets={[now]}
            />
          </span>
          <span class={styles.bound}>
            끝
            <TimeField
              label="끝"
              value={until()}
              max={props.duration}
              onChange={setEnd}
              presets={[now]}
            />
            <Show when={end() === undefined && props.song?.track.estimated}>
              <StatusChip status="estimated" />
            </Show>
          </span>
        </div>
        <Show when={props.video}>
          <Segmented label="내보낼 형식" value={chosen()} options={modes} onChange={setMode} />
        </Show>
      </div>
    </Dialog>
  );
}
