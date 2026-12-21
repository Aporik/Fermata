import { createMemo, For, Show } from "solid-js";
import type { ChannelSummary } from "../desktop/bindings";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { PageTitle, SectionHead } from "../ui/components/heading";
import { StatusChip } from "../ui/components/status";
import { ChannelAvatar } from "./channel-avatar";
import type { Scan } from "./source";
import styles from "./channels-app.module.css";

export function ChannelsList(props: {
  channels: ChannelSummary[];
  scans: Record<string, Scan | undefined>;
  /** Whether Fermata looks for new items of registered channels by itself. */
  automation: boolean;
  onAdd: () => void;
}) {
  /** A channel of the person's own files is theirs as much as one they subscribed to. */
  const isRegistered = (channel: ChannelSummary) => channel.subscribed || !channel.sources.length;
  const registered = createMemo(() => props.channels.filter(isRegistered));
  /** Kept for their files alone, such as the uploader of a video saved by its address. */
  const kept = createMemo(() => props.channels.filter((channel) => !isRegistered(channel)));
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
      <PageTitle action={add("sm")}>채널</PageTitle>
      <Section
        title="등록 채널"
        channels={registered()}
        scans={props.scans}
        automation={props.automation}
      />
      <Section
        title="보관 중인 미등록 채널"
        channels={kept()}
        scans={props.scans}
        automation={props.automation}
      />
    </Show>
  );
}

function Section(props: {
  title: string;
  channels: ChannelSummary[];
  scans: Record<string, Scan | undefined>;
  automation: boolean;
}) {
  return (
    <Show when={props.channels.length}>
      <section class={styles.section}>
        <SectionHead count={props.channels.length}>{props.title}</SectionHead>
        <ul class={styles.grid}>
          <For each={props.channels} keyed={(channel) => channel.id}>
            {(channel) => (
              <li>
                <a href={`#channel/${channel().id}`} class={styles.card}>
                  <ChannelAvatar channel={channel().id} name={channel().name} size="lg" />
                  <div class={styles.text}>
                    <h2>{channel().name}</h2>
                    <p>
                      {!channel().sources.length
                        ? "로컬 채널 · "
                        : channel().subscribed
                          ? `${props.automation ? "자동 갱신" : "자동 갱신 꺼짐"} · `
                          : ""}
                      보존 {channel().savedCount}개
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
      </section>
    </Show>
  );
}
