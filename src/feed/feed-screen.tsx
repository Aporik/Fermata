import { createSignal, Errored, For, Loading, Show } from "solid-js";
import type { ChannelItemView, FeedItem, ItemId } from "../desktop/bindings";
import { ItemCard } from "../channels/item-card";
import type { Downloads } from "../downloads/downloads";
import type { Live } from "../live/live";
import { LiveReview } from "../live/review";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { PageTitle } from "../ui/components/heading";
import { Page, Panel } from "../ui/layout/panel";
import { VideoGrid, VideoGridSkeleton } from "../ui/layout/video-grid";
import styles from "./feed-screen.module.css";

/** New items of subscribed channels, newest first, with their save state. */
export function FeedScreen(props: {
  items: FeedItem[];
  downloads: Downloads;
  live: Live;
  thumbnailUrl: (item: ChannelItemView) => string | undefined;
  open: (item: ItemId) => Promise<void>;
  automation: boolean;
  onAutomation: () => void;
}) {
  const [problem, setProblem] = createSignal<string>();
  function open(id: ItemId) {
    setProblem(undefined);
    props.open(id).catch((error: unknown) => setProblem(String(error)));
  }
  return (
    <Panel>
      <Page>
        <PageTitle>새 항목</PageTitle>
        <Show when={problem()}>
          {(message) => (
            <div class={styles.problem}>
              <Alert
                tone="danger"
                title="요청을 처리하지 못했어요"
                action={<Button onClick={() => setProblem(undefined)}>닫기</Button>}
              >
                {message()}
              </Alert>
            </div>
          )}
        </Show>
        <LiveReview live={props.live} />
        <div class={styles.list}>
          <Errored
            fallback={(error, retry) => (
              <Alert
                tone="danger"
                title="새 항목을 불러오지 못했어요"
                action={<Button onClick={retry}>다시 시도</Button>}
              >
                {String(error())}
              </Alert>
            )}
          >
            <Loading fallback={<VideoGridSkeleton label="새 항목 불러오는 중" />}>
              <Show
                when={props.items.length > 0}
                fallback={
                  <Empty
                    icon="feed"
                    title="아직 새 항목이 없어요"
                    action={
                      <Show when={!props.automation}>
                        <Button icon="play" onClick={() => props.onAutomation()}>
                          자동 갱신 켜기
                        </Button>
                      </Show>
                    }
                  >
                    {props.automation
                      ? "구독한 채널에 새 영상이나 라이브가 올라오면 여기에 나타나요."
                      : "자동 갱신을 켜면 구독한 채널의 새 영상과 라이브가 여기에 나타나요."}
                  </Empty>
                }
              >
                <VideoGrid>
                  <For each={props.items} keyed={(row) => row.item.id}>
                    {(row) => (
                      <ItemCard
                        item={row().item}
                        channel={{ id: row().channel, name: row().channelName }}
                        downloads={props.downloads}
                        live={props.live}
                        thumbnailUrl={props.thumbnailUrl}
                        onOpen={open}
                      />
                    )}
                  </For>
                </VideoGrid>
              </Show>
            </Loading>
          </Errored>
        </div>
      </Page>
    </Panel>
  );
}
