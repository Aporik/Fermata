import type { JSX } from "@solidjs/web";
import {
  createEffect,
  createMemo,
  createSignal,
  Errored,
  For,
  Loading,
  Match,
  refresh,
  Show,
  Switch,
  useContext,
} from "solid-js";
import type { AccountSource } from "../account/source";
import { ItemCard } from "../channels/item-card";
import type { ChannelsSource } from "../channels/source";
import type { ChannelSummary, HomeItem, HomeList } from "../desktop/bindings";
import type { Downloads } from "../downloads/downloads";
import { itemStep } from "../downloads/step";
import { isOpen } from "../live/describe";
import type { Live } from "../live/live";
import { channelContext } from "../player/playlist/entries";
import { follow } from "../player/playlist/playlist";
import type { YtDlp } from "../settings/yt-dlp";
import { Alert } from "../ui/components/alert";
import { BrandMark } from "../ui/components/brand";
import { Button } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import { Empty } from "../ui/components/empty";
import { PageTitle, SectionHead } from "../ui/components/heading";
import { Icon } from "../ui/components/icon";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { statuses } from "../ui/components/status";
import { formatClock } from "../ui/format";
import { Page, Panel } from "../ui/layout/panel";
import { createKept } from "../ui/layout/kept-scroll";
import { GridColumns, VideoGrid, VideoGridSkeleton } from "../ui/layout/video-grid";
import type { Hidden } from "../videos/hidden";
import { Videos } from "../videos/video-actions";
import { Growing } from "./growing";
import styles from "./home-screen.module.css";
import { byDay, homeListHref, homeLists } from "./lists";
import { Notices } from "./notices";

/** Rows of each list on Home itself. */
const ROWS = { airing: 2, unfinished: 1, new: 2, saved: 3 };

interface Shared {
  source: ChannelsSource;
  /** Changes whenever something listed here may have, which reads the lists again in place. */
  changes: number;
  downloads: Downloads;
  live: Live;
}

/** What airs, what the person left halfway, what is new and what was saved last. */
export function HomeScreen(
  props: Shared & {
    /** Shows this list whole instead. */
    list?: HomeList;
    channels: ChannelSummary[];
    account: AccountSource;
    ytDlp: YtDlp;
    /** `undefined` until it is known. */
    automation: boolean | undefined;
    onAutomation: () => void;
    onAdd: () => void;
  },
) {
  return (
    <Panel>
      <Page>
        <Show
          when={props.list}
          keyed
          fallback={
            <>
              <PageTitle>홈</PageTitle>
              <Notices account={props.account} downloads={props.downloads} ytDlp={props.ytDlp} />
              <Shown fallback={<OverviewSkeleton />}>
                <Overview {...props} />
              </Shown>
            </>
          }
        >
          {(list) => <ListPage {...props} list={list} />}
        </Show>
      </Page>
    </Panel>
  );
}

function Shown(props: { fallback: JSX.Element; children: JSX.Element }) {
  return (
    <Errored
      fallback={(error, retry) => (
        <div class={styles.list}>
          <Alert
            tone="danger"
            title="홈을 불러오지 못했어요"
            action={<Button onClick={retry}>다시 시도</Button>}
          >
            <ErrorText error={error()} />
          </Alert>
        </div>
      )}
    >
      <Loading fallback={props.fallback}>{props.children}</Loading>
    </Errored>
  );
}

/** Any list can come first, so its title waits with it. */
function OverviewSkeleton() {
  return (
    <section class={styles.section}>
      <div class={skeleton.place}>
        <SectionHead>
          <Bar width="72px" />
        </SectionHead>
      </div>
      <VideoGridSkeleton label="홈 불러오는 중" />
    </section>
  );
}

function ListSkeleton(props: { list: HomeList }) {
  const grid = () => <VideoGridSkeleton label={`${homeLists[props.list]} 불러오는 중`} />;
  return (
    <div class={styles.list}>
      <Show when={props.list === "saved"} fallback={grid()}>
        <section class={styles.day}>
          <h3 class={skeleton.place}>
            <Bar width="48px" />
          </h3>
          {grid()}
        </section>
      </Show>
    </div>
  );
}

/** `rows` without the ones hidden since they were read. */
function visible(rows: HomeItem[], hidden: Hidden) {
  return rows.filter((row) => !hidden.has(row.item.id));
}

/** Reads `read` now, and again whenever `changes` does while the last answer stays. */
function createRead<T>(read: () => Promise<T>, changes: () => number) {
  const answer = createMemo(read);
  let first = true;
  createEffect(changes, () => {
    if (!first) void refresh(answer);
    first = false;
  });
  return answer;
}

function Overview(props: Parameters<typeof HomeScreen>[0]) {
  const { hidden } = useContext(Videos);
  const home = createRead(
    () => props.source.home(),
    () => props.changes,
  );
  const [columns, setColumns] = createSignal(5);
  const [allAiring, setAllAiring] = createKept("all airing", false);
  /** A recording that ended keeps its item here until the lists are read again. */
  const airing = createMemo(() =>
    visible(home().airing, hidden).filter(
      ({ item }) => item.airing || isOpen(props.live.recording(item.id)),
    ),
  );
  const folds = () => airing().length > columns() * ROWS.airing;
  const rows = (list: HomeList) => visible(home()[list], hidden).slice(0, columns() * ROWS[list]);
  const empty = () =>
    !airing().length && !rows("unfinished").length && !rows("new").length && !rows("saved").length;
  const subscribed = () => props.channels.some((channel) => channel.subscribed);
  /** Without automation nothing new would appear. */
  const idle = () => subscribed() && props.automation === false;
  const Automate = () => (
    <Button icon="play" onClick={() => props.onAutomation()}>
      자동 갱신 켜기
    </Button>
  );
  return (
    <>
      <GridColumns onChange={setColumns} />
      <Switch>
        <Match when={empty() && !subscribed()}>
          <div class={styles.start}>
            <BrandMark size={56} />
            <h2>보존할 채널을 추가하세요</h2>
            <Button variant="primary" icon="add" onClick={() => props.onAdd()}>
              채널 추가
            </Button>
          </div>
        </Match>
        <Match when={empty()}>
          <Empty
            icon="film"
            title="아직 볼 영상이 없어요"
            action={
              <Show when={idle()}>
                <Automate />
              </Show>
            }
          >
            라이브 일정과 새 영상, 보존한 영상이 여기에 나타나요.
          </Empty>
        </Match>
        <Match when={true}>
          <Show when={airing().length}>
            <Section
              title="라이브·예정"
              action={
                <Show when={folds()}>
                  <button
                    type="button"
                    class={styles.more}
                    aria-expanded={allAiring() ? "true" : "false"}
                    onClick={() => setAllAiring(!allAiring())}
                  >
                    {allAiring() ? "접기" : "모두 보기"}
                    <Show when={!allAiring()}>
                      <span>{airing().length}</span>
                    </Show>
                    <Icon name="chevronDown" />
                  </button>
                </Show>
              }
            >
              <VideoGrid>
                <For
                  each={allAiring() ? airing() : airing().slice(0, columns() * ROWS.airing)}
                  keyed={(row) => row.item.id}
                >
                  {(row) => <AiringCard {...props} row={row()} />}
                </For>
              </VideoGrid>
            </Section>
          </Show>
          <Show when={rows("unfinished").length}>
            <Section title={homeLists.unfinished} action={<More list="unfinished" />}>
              <Cards {...props} list="unfinished" rows={rows("unfinished")} />
            </Section>
          </Show>
          <Show when={rows("new").length || idle()}>
            <Section
              title={homeLists.new}
              action={
                <Show when={rows("new").length}>
                  <More list="new" />
                </Show>
              }
            >
              <Show
                when={rows("new").length}
                fallback={
                  <Alert tone="info" title="자동 갱신이 꺼져 있어요" action={<Automate />} />
                }
              >
                <Cards {...props} list="new" rows={rows("new")} />
              </Show>
            </Section>
          </Show>
          <Show when={rows("saved").length}>
            <Section title={homeLists.saved} note="동영상·라이브" action={<More list="saved" />}>
              <Cards {...props} list="saved" rows={rows("saved")} />
            </Section>
          </Show>
        </Match>
      </Switch>
    </>
  );
}

function ListPage(props: Shared & { list: HomeList }) {
  const { hidden } = useContext(Videos);
  const read = createRead(
    () => props.source.homeList(props.list),
    () => props.changes,
  );
  const rows = createMemo(() => visible(read(), hidden));
  return (
    <>
      <PageTitle parent={{ label: "홈", href: "#home" }}>{homeLists[props.list]}</PageTitle>
      <Shown fallback={<ListSkeleton list={props.list} />}>
        <div class={styles.list}>
          <Show
            when={rows().length}
            fallback={
              <Empty icon="film" title="영상이 없어요">
                {nothing[props.list]}
              </Empty>
            }
          >
            <Growing length={rows().length}>
              {(count) => <Cards {...props} rows={rows().slice(0, count())} all={rows()} />}
            </Growing>
          </Show>
        </div>
      </Shown>
    </>
  );
}

const nothing: Record<HomeList, string> = {
  unfinished: "보다가 멈춘 영상이 여기에 나타나요.",
  new: "구독한 채널에 새로 올라온 영상이 여기에 나타나요.",
  saved: "보존한 영상이 여기에 나타나요.",
};

function Section(props: {
  title: string;
  note?: string;
  action?: JSX.Element;
  children: JSX.Element;
}) {
  return (
    <section class={styles.section}>
      <SectionHead note={props.note} action={props.action}>
        {props.title}
      </SectionHead>
      {/* The grid measures this box, which fills the row. */}
      <div>{props.children}</div>
    </section>
  );
}

function More(props: { list: HomeList }) {
  return (
    <a
      class={styles.more}
      href={homeListHref(props.list)}
      aria-label={`${homeLists[props.list]} 모두 보기`}
    >
      모두 보기
      <Icon name="chevronRight" />
    </a>
  );
}

/** The first `rows` of a list. Watch plays through `all` of it. */
function Cards(props: Shared & { list: HomeList; rows: HomeItem[]; all?: HomeItem[] }) {
  function context() {
    const all = props.all ?? props.rows;
    const found = channelContext(
      homeLists[props.list],
      all.map((row) => row.item),
      (item) => isOpen(props.live.recording(item)),
      (item) => props.source.thumbnailUrl(item),
    );
    // The list mixes channels, so each entry names its own.
    const entries = found.entries.map((entry, index) => ({
      ...entry,
      channel: all[index].channelName,
    }));
    return { ...found, entries };
  }
  const Grid = (grid: { rows: HomeItem[]; from: number }) => (
    <VideoGrid>
      <For each={grid.rows} keyed={(row) => row.item.id}>
        {(row, index) => (
          <ItemCard
            item={row().item}
            channel={{ id: row().channel, name: row().channelName }}
            badge={
              props.list === "unfinished" && row().secondsLeft !== null
                ? `${formatClock(row().secondsLeft ?? 0)} 남음`
                : undefined
            }
            date={props.list === "new" ? undefined : "hidden"}
            downloads={props.downloads}
            live={props.live}
            thumbnailUrl={(item) => props.source.thumbnailUrl(item)}
            onWatch={() => follow(context, grid.from + index())}
          />
        )}
      </For>
    </VideoGrid>
  );
  return (
    <Show when={props.list === "saved"} fallback={<Grid rows={props.rows} from={0} />}>
      <For each={byDay(props.rows)} keyed={(day) => day.label}>
        {(day) => (
          <section class={styles.day}>
            <h3>{day().label}</h3>
            <Grid rows={day().rows} from={day().from} />
          </section>
        )}
      </For>
    </Show>
  );
}

/** A stream with its own state on top and its recording's in the corner. */
function AiringCard(props: Shared & { row: HomeItem }) {
  const item = () => props.row.item;
  const step = createMemo(() => itemStep(props.downloads, props.live, item().id));
  const recording = () => {
    const current = step();
    return current?.from === "recording" ? statuses[current.status].label : undefined;
  };
  const status = () => {
    const { airing } = item();
    if (!airing || (step() && !recording())) return undefined;
    return airing === "live" ? "live" : "scheduled";
  };
  return (
    <ItemCard
      item={item()}
      channel={{ id: props.row.channel, name: props.row.channelName }}
      status={status()}
      badge={recording()}
      date={item().airing === "upcoming" ? "timed" : "hidden"}
      downloads={props.downloads}
      live={props.live}
      thumbnailUrl={(shown) => props.source.thumbnailUrl(shown)}
    />
  );
}
