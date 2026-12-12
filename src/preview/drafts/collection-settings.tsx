import { createSignal, createStore, For, Show } from "solid-js";
import { Button } from "../../ui/components/button";
import { CancelButton, Dialog } from "../../ui/components/dialog";
import { Select } from "../../ui/components/select";
import { SwitchControl } from "../../ui/components/switch";
import styles from "./collection-settings.module.css";
import type { Channel, Video } from "./fixtures";

const qualities = [
  { value: "best", label: "최고 화질" },
  { value: "1080", label: "1080p까지" },
  { value: "720", label: "720p까지" },
  { value: "480", label: "480p까지" },
  { value: "audio", label: "오디오만" },
];

interface Row {
  label: string;
  kind?: Video["kind"];
  on: boolean;
  quality?: string;
}

/** Takes the choices of `from` into `to`. */
const copyChoices = (to: Row[], from: readonly Row[]) => {
  for (const [index, { on, quality }] of from.entries()) {
    to[index].on = on;
    to[index].quality = quality;
  }
};

const defaults = (): Row[] => [
  { label: "영상", kind: "video", on: true, quality: "best" },
  { label: "라이브 · 다시보기", kind: "live", on: true, quality: "best" },
  { label: "Shorts", kind: "short", on: true, quality: "1080" },
  { label: "게시글", on: true },
  { label: "재생목록", on: false },
];

/** What the app collects from a channel by itself. Nothing changes before `적용`. */
export function CollectionSettings(props: { channel: Channel; videos: Video[] }) {
  const [open, setOpen] = createSignal(false);
  const count = (kind: Video["kind"]) =>
    props.videos.filter((video) => video.kind === kind && video.channelId === props.channel.id)
      .length;
  const [saved, setSaved] = createStore(defaults());
  const [rows, setRows] = createStore(defaults());
  const changed = () =>
    rows.some((row, index) => row.on !== saved[index].on || row.quality !== saved[index].quality);

  return (
    <Dialog
      title="수집 관리"
      open={open()}
      onOpenChange={(next) => {
        if (next) setRows((draft) => copyChoices(draft, saved));
        setOpen(next);
      }}
      trigger={(trigger) => (
        <Button {...trigger} icon="manage">
          관리
        </Button>
      )}
      actions={
        <>
          <CancelButton />
          <Button
            variant="primary"
            disabled={!changed()}
            onClick={() => {
              setSaved((draft) => copyChoices(draft, rows));
              setOpen(false);
            }}
          >
            적용
          </Button>
        </>
      }
    >
      <table class={styles.table}>
        <thead>
          <tr>
            <th scope="col">콘텐츠</th>
            <th scope="col">자동 수집</th>
            <th scope="col">화질</th>
          </tr>
        </thead>
        <tbody>
          <For each={rows}>
            {(row, index) => (
              <tr data-off={row.on ? undefined : ""}>
                <th scope="row">
                  {row.label}
                  <Show when={row.kind}>
                    {(kind) => <span class={styles.count}>{count(kind())}개</span>}
                  </Show>
                </th>
                <td>
                  <SwitchControl
                    label={`${row.label} 자동 수집`}
                    checked={row.on}
                    onChange={(on) => setRows((draft) => void (draft[index()].on = on))}
                  />
                </td>
                <td>
                  <Show when={row.quality}>
                    {(quality) => (
                      <Select
                        label={`${row.label} 화질`}
                        labelHidden
                        value={quality()}
                        options={qualities}
                        disabled={!row.on}
                        onChange={(value) =>
                          setRows((draft) => void (draft[index()].quality = value))
                        }
                      />
                    )}
                  </Show>
                </td>
              </tr>
            )}
          </For>
        </tbody>
      </table>
    </Dialog>
  );
}
