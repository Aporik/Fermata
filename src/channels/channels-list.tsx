import { For, Show } from "solid-js";
import type { ChannelSummary } from "../desktop/bindings";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { PageTitle } from "../ui/components/heading";
import { StatusChip } from "../ui/components/status";
import { ChannelAvatar } from "./channel-avatar";
import type { Scan } from "./source";
import styles from "./channels-app.module.css";

export function ChannelsList(props: {
  channels: ChannelSummary[];
  scans: Record<string, Scan | undefined>;
  onAdd: () => void;
}) {
  const add = (size?: "sm") => (
    <Button variant="primary" size={size} icon="add" onClick={() => props.onAdd()}>
      채널 추가
    </Button>
  );
  return (
    <Show
      when={props.channels.length}
      fallback={
        <Empty title="등록한 채널이 없어요" icon="people" action={add()}>
          YouTube 채널이나 로컬 채널을 추가해 보세요.
        </Empty>
      }
    >
      <PageTitle count={props.channels.length} action={add("sm")}>
        채널
      </PageTitle>
      <ul class={styles.grid}>
        <For each={props.channels} keyed={(channel) => channel.id}>
          {(channel) => (
            <li>
              <a href={`#channel/${channel().id}`} class={styles.card}>
                <ChannelAvatar channel={channel().id} name={channel().name} size="lg" />
                <div class={styles.text}>
                  <h2>{channel().name}</h2>
                  <p>
                    항목 {channel().itemCount}개 ·{" "}
                    {channel().sources.length
                      ? `YouTube 소스 ${channel().sources.length}개`
                      : "로컬 채널"}
                  </p>
                </div>
                <Show when={props.scans[channel().id]?.active}>
                  <StatusChip status="collecting" />
                </Show>
              </a>
            </li>
          )}
        </For>
      </ul>
    </Show>
  );
}
