import { Tabs, TabsPanel } from "@ui-sdk/solid/tabs";
import { Show } from "solid-js";
import { GlassTabs } from "../../ui/components/segmented";
import { Chat } from "./chat";
import type { Video } from "./fixtures";
import { Notes } from "./notes";
import type { Playback } from "./playback";
import { panelTab, setPanelTab } from "./preferences";
import { QueueList, type Queue } from "./queue-list";
import { SetlistTab } from "./setlist-tab";
import type { Setlists } from "./setlists";
import styles from "./watch-panel.module.css";

export function WatchPanel(props: {
  video: Video;
  queue: Queue;
  playback: Playback;
  setlists: Setlists;
  notes: string;
  onNotesChange: (text: string) => void;
}) {
  const live = () => props.video.kind === "live";
  const tabs = () => [
    ...(live()
      ? [
          { value: "chat", label: "채팅" },
          { value: "songs", label: "세트리스트" },
        ]
      : []),
    { value: "queue", label: "재생목록" },
    { value: "notes", label: "메모" },
  ];
  // The last choice stays, as long as the video has that tab.
  const tab = () =>
    tabs().find(({ value }) => value === panelTab())?.value ??
    (live() && !props.queue.playlist ? "chat" : "queue");

  return (
    <aside class={styles.panel} aria-label="보조 패널">
      <Tabs
        class={styles.tabs}
        value={tab()}
        onValueChange={(value) => setPanelTab(value as string)}
      >
        <div class={styles.bar}>
          <GlassTabs label="보조 패널" tabs={tabs()} />
        </div>
        <Show when={live()}>
          <TabsPanel class={styles.scroll} value="chat">
            <Chat playback={props.playback} />
          </TabsPanel>
          <TabsPanel class={styles.scroll} value="songs">
            <SetlistTab setlists={props.setlists} playback={props.playback} />
          </TabsPanel>
        </Show>
        <TabsPanel class={styles.scroll} value="queue">
          <QueueList queue={props.queue} current={props.video.id} />
        </TabsPanel>
        <TabsPanel class={styles.scroll} value="notes">
          <Notes text={props.notes} onChange={props.onNotesChange} playback={props.playback} />
        </TabsPanel>
      </Tabs>
    </aside>
  );
}
