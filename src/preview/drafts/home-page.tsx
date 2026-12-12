import { createMemo, For, Match, Show, Switch } from "solid-js";
import type { JSX } from "@solidjs/web";
import { Alert } from "../../ui/components/alert";
import { Button } from "../../ui/components/button";
import { Empty } from "../../ui/components/empty";
import { PageTitle, SectionHead } from "../../ui/components/heading";
import { Icon } from "../../ui/components/icon";
import { formatClock } from "../../ui/format";
import { Page, Panel } from "../../ui/layout/panel";
import { VideoGrid } from "../../ui/layout/video-grid";
import { formatDay } from "./day";
import type { Video } from "./fixtures";
import styles from "./home-page.module.css";
import { later } from "./later";
import { library } from "./library";
import { homeLists, href } from "./route";
import { Card } from "./video-list";

const firstSaved = 10;

export function HomePage(props: { list?: keyof typeof homeLists }) {
  const visible = createMemo(() => library.videos.filter((video) => !video.hidden));
  const broadcasts = () =>
    visible()
      .filter((video) => video.broadcast)
      .sort((a, b) => a.broadcast!.startsAt.localeCompare(b.broadcast!.startsAt));
  const started = () => visible().filter((video) => video.watched);
  const saved = () =>
    visible()
      .filter((video) => video.savedOn && video.kind !== "short")
      .sort((a, b) => b.savedOn!.localeCompare(a.savedOn!));
  const waiting = () => library.videos.filter((video) => video.status === "signInNeeded").length;

  return (
    <Panel>
      <Page>
        <Switch>
          <Match when={props.list === "continue"}>
            <PageTitle
              parent={{ label: "홈", href: href({ page: "home" }) }}
              count={started().length}
            >
              {homeLists.continue}
            </PageTitle>
            <div class={styles.list}>
              <Started videos={started()} />
            </div>
          </Match>
          <Match when={props.list === "recent"}>
            <PageTitle
              parent={{ label: "홈", href: href({ page: "home" }) }}
              count={saved().length}
            >
              {homeLists.recent}
            </PageTitle>
            <div class={styles.list}>
              <Days videos={saved()} />
            </div>
          </Match>
          <Match when={true}>
            <PageTitle>홈</PageTitle>
            <Show when={waiting()}>
              <div class={styles.alert}>
                <Alert
                  tone="warning"
                  icon="key"
                  title="쿠키가 만료됐어요"
                  action={
                    <Button variant="outline" onClick={later}>
                      다시 인증
                    </Button>
                  }
                >
                  회원 전용 영상 {waiting()}개를 받지 못하고 있어요.
                </Alert>
              </div>
            </Show>
            <Show when={broadcasts().length > 0}>
              <Section title="라이브·예정">
                <VideoGrid>
                  <For each={broadcasts()}>
                    {(video) => (
                      <Card
                        video={video}
                        channel={video.channelId}
                        dateHidden={video.broadcast?.state === "live"}
                      />
                    )}
                  </For>
                </VideoGrid>
              </Section>
            </Show>
            <Show when={started().length > 0}>
              <Section title={homeLists.continue} more={href({ page: "home", list: "continue" })}>
                <Started videos={started()} oneRow />
              </Section>
            </Show>
            <Show
              when={saved().length > 0}
              fallback={
                <Empty icon="download" title="아직 보존한 영상이 없어요">
                  등록한 채널의 영상을 받으면 여기에 나타나요.
                </Empty>
              }
            >
              <Section
                title={homeLists.recent}
                note="영상·라이브"
                more={href({ page: "home", list: "recent" })}
              >
                <Days videos={saved().slice(0, firstSaved)} />
              </Section>
            </Show>
          </Match>
        </Switch>
      </Page>
    </Panel>
  );
}

function Section(props: { title: string; note?: string; more?: string; children: JSX.Element }) {
  return (
    <section class={styles.section}>
      <SectionHead
        note={props.note}
        action={
          <Show when={props.more}>
            {(more) => (
              <a class={styles.more} href={more()} aria-label={`${props.title} 모두 보기`}>
                모두 보기
                <Icon name="chevronRight" />
              </a>
            )}
          </Show>
        }
      >
        {props.title}
      </SectionHead>
      {props.children}
    </section>
  );
}

/** Videos that stopped halfway, with the time that is left. */
function Started(props: { videos: Video[]; oneRow?: boolean }) {
  return (
    <VideoGrid oneRow={props.oneRow}>
      <For each={props.videos}>
        {(video) => (
          <Card
            video={video}
            channel={video.channelId}
            badge={`${formatClock(video.durationSeconds * (1 - (video.watched ?? 0)))} 남음`}
            dateHidden
            wide
          />
        )}
      </For>
    </VideoGrid>
  );
}

/** Videos under the day that their files arrived. */
function Days(props: { videos: Video[] }) {
  const days = () => [...new Set(props.videos.map((video) => video.savedOn!))];
  return (
    <For each={days()}>
      {(day) => (
        <section class={styles.day}>
          <h3>{formatDay(day)}</h3>
          <VideoGrid>
            <For each={props.videos.filter((video) => video.savedOn === day)}>
              {(video) => <Card video={video} channel={video.channelId} dateHidden />}
            </For>
          </VideoGrid>
        </section>
      )}
    </For>
  );
}
