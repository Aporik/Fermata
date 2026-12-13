import { createMemo, Errored, For, Loading } from "solid-js";
import type { ChannelDetails } from "../desktop/bindings";
import { ChannelDetailsDialog } from "./channel-details-dialog";
import styles from "./channel-screen.module.css";
import type { ChannelSource } from "./channel-source";
import { Button } from "./components/button";
import { formatClock, formatDate } from "./format";
import { ChannelHeader } from "./layout/channel-header";
import { Page, Panel } from "./layout/panel";
import { VideoCard } from "./layout/video-card";
import { VideoGrid } from "./layout/video-grid";

export function ChannelScreen(props: { source: ChannelSource }) {
  return (
    <div class={styles.screen}>
      <Panel>
        <Page>
          <Errored
            fallback={(_, retry) => (
              <div class={styles.notice} role="alert">
                <p>채널을 불러오지 못했어요.</p>
                <Button icon="refresh" onClick={retry}>
                  다시 시도
                </Button>
              </div>
            )}
          >
            <Loading
              fallback={
                <p class={[styles.notice, styles.loading]} role="status">
                  채널을 불러오고 있어요.
                </p>
              }
            >
              <LoadedChannel source={props.source} />
            </Loading>
          </Errored>
        </Page>
      </Panel>
    </div>
  );
}

function LoadedChannel(props: { source: ChannelSource }) {
  const channel = createMemo(() => props.source.load());
  return <Channel channel={channel()} />;
}

function Channel(props: { channel: ChannelDetails }) {
  return (
    <>
      <ChannelHeader
        name={props.channel.name}
        meta={`항목 ${props.channel.items.length}개`}
        actions={<ChannelDetailsDialog channel={props.channel} />}
      />
      <div class={styles.items}>
        <VideoGrid>
          <For each={props.channel.items}>
            {(item) => (
              <VideoCard
                title={item.title}
                badge={formatClock(item.durationSeconds)}
                meta={<time datetime={item.publishedOn}>{formatDate(item.publishedOn)}</time>}
              />
            )}
          </For>
        </VideoGrid>
      </div>
      <p class={styles.note}>예시 데이터로 채운 화면이에요.</p>
    </>
  );
}
