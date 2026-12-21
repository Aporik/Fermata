import { Tabs, TabsPanel } from "@ui-sdk/solid/tabs";
import { createMemo, Errored, For, Loading, Show } from "solid-js";
import { ChannelAvatar } from "../channels/channel-avatar";
import type { ChannelSinging, Insights } from "../desktop/bindings";
import type { LibrarySource } from "../library/source";
import { SingingFacts } from "../songs/facts";
import { playSong } from "../songs/play";
import { ArtistRanks, SongRankRow, SongRanks } from "../songs/ranks";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { ErrorText } from "../ui/components/error-text";
import { PageTitle, SectionHead } from "../ui/components/heading";
import { LineTabs } from "../ui/components/line-tabs";
import { Page, Panel } from "../ui/layout/panel";
import { createKept } from "../ui/layout/kept-scroll";
import { ResultRowsSkeleton } from "../ui/layout/result-row";
import styles from "./insights-screen.module.css";

type Tab = "songs" | "artists" | "channels";

/** Songs, artists and singing across the Archive. */
export function InsightsScreen(props: { library: LibrarySource }) {
  const insights = createMemo(() => props.library.insights());
  return (
    <Panel>
      <Page>
        <PageTitle>인사이트</PageTitle>
        <Errored
          fallback={(error, retry) => (
            <Alert
              tone="danger"
              title="인사이트를 불러오지 못했어요"
              action={<Button onClick={retry}>다시 시도</Button>}
            >
              <ErrorText error={error()} />
            </Alert>
          )}
        >
          <Loading fallback={<ResultRowsSkeleton label="인사이트 불러오는 중" />}>
            <Show
              when={insights().songs.length > 0 || insights().channels.length > 0}
              fallback={
                <Empty icon="insights" title="아직 부른 노래가 없어요">
                  세트리스트가 모이면 여기에 나타나요.
                </Empty>
              }
            >
              <Content insights={insights()} library={props.library} />
            </Show>
          </Loading>
        </Errored>
      </Page>
    </Panel>
  );
}

function Content(props: { insights: Insights; library: LibrarySource }) {
  const [tab, setTab] = createKept<Tab>("insights tab", "songs");
  const play = (key: string) => void playSong(props.library, key);
  return (
    <div class={styles.content}>
      <Show when={props.insights.trending.length > 0}>
        <section aria-label="요즘 부른 노래">
          <SectionHead note="최근 30일">요즘 부른 노래</SectionHead>
          <ol class={styles.trending}>
            <For each={props.insights.trending}>
              {(song, index) => (
                <SongRankRow song={song} place={index() + 1} trend onPlay={() => play(song.key)} />
              )}
            </For>
          </ol>
        </section>
      </Show>
      <Tabs
        value={tab()}
        onValueChange={(value) =>
          setTab(value === "artists" || value === "channels" ? value : "songs")
        }
      >
        <LineTabs
          label="인사이트 목록"
          tabs={[
            { value: "songs", label: "노래", count: props.insights.songs.length },
            { value: "artists", label: "아티스트", count: props.insights.artists.length },
            { value: "channels", label: "채널", count: props.insights.channels.length },
          ]}
        />
        <TabsPanel value="songs" class={styles.panel}>
          <SongRanks songs={props.insights.songs} scoped onPlay={play} />
        </TabsPanel>
        <TabsPanel value="artists" class={styles.panel}>
          <ArtistRanks artists={props.insights.artists} />
        </TabsPanel>
        <TabsPanel value="channels" class={styles.panel}>
          <ul class={styles.channels}>
            <For each={props.insights.channels}>
              {(channel) => <ChannelRow channel={channel} />}
            </For>
          </ul>
        </TabsPanel>
      </Tabs>
    </div>
  );
}

function ChannelRow(props: { channel: ChannelSinging }) {
  return (
    <li>
      <a class={styles.channel} href={`#channel/${props.channel.channel.id}`}>
        <ChannelAvatar
          channel={props.channel.channel.id}
          name={props.channel.channel.name}
          size="md"
        />
        <span class={styles.channelName}>{props.channel.channel.name}</span>
        <SingingFacts singing={props.channel} />
      </a>
    </li>
  );
}
