import { createMemo, createSignal, For, Show, Switch, Match } from "solid-js";
import type { ChannelDetail, ChannelId, ChannelItemView, ItemId } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { SectionHead } from "../ui/components/heading";
import { Popover } from "../ui/components/popover";
import { StatusChip } from "../ui/components/status";
import { Tooltip } from "../ui/components/tooltip";
import { formatClock } from "../ui/format";
import { ChannelHeader } from "../ui/layout/channel-header";
import { VideoGrid, VideoGridSkeleton } from "../ui/layout/video-grid";
import { VideoCard } from "../ui/layout/video-card";
import type { ChannelsSource, Scan } from "./source";
import { formatPublished, groupItemsByDate } from "./date";
import { RenameDialog } from "./rename-dialog";
import { LinkSourceDialog } from "./link-source-dialog";
import styles from "./channel-view.module.css";

export function ChannelView(props: {
  source: ChannelsSource;
  channel: ChannelDetail;
  scan?: Scan;
  paused: boolean;
  onPause: () => void;
  onVisit: (id: ChannelId) => void;
  dateLayout?: "inline" | "grouped";
}) {
  const [dialog, setDialog] = createSignal<"rename" | "link">();
  const [problem, setProblem] = createSignal<string>();
  const saved = createMemo(() => props.channel.items.filter((item) => item.hasMedia).length);
  const linked = () => props.channel.sources.length > 0;
  const active = () => !!props.scan?.active;
  function visit(id: ChannelId) {
    setDialog(undefined);
    props.onVisit(id);
  }
  function run(task: Promise<void>) {
    setProblem(undefined);
    void task.catch((error) => setProblem(String(error)));
  }
  const refresh = () => run(props.source.refresh(props.channel.id, false));
  const open = (id: ItemId) => run(props.source.openItem(id));
  const groups = createMemo(() =>
    props.dateLayout === "grouped" ? groupItemsByDate(props.channel.items) : [],
  );
  return (
    <div class={styles.view}>
      <ChannelHeader
        name={props.channel.name}
        meta={
          <div class={styles.meta}>
            <span>항목 {props.channel.items.length}개</span>
            <Show when={saved()}>
              <span>보존 {saved()}개</span>
            </Show>
            <Show when={linked()} fallback={<span>로컬 채널</span>}>
              <Popover
                title="연결된 YouTube 소스"
                trigger={(trigger) => (
                  <Button
                    {...trigger}
                    size="sm"
                    variant="ghost"
                    icon="youtube"
                    trailingIcon="chevronDown"
                  >
                    YouTube 소스 {props.channel.sources.length}개
                  </Button>
                )}
              >
                <ul class={styles.sources}>
                  <For each={props.channel.sources}>{(source) => <li>{source.id}</li>}</For>
                </ul>
              </Popover>
              <span>{props.channel.subscribed ? "구독 중" : "미구독"}</span>
            </Show>
          </div>
        }
        actions={
          <>
            <Button
              icon="refresh"
              disabled={!linked() || active()}
              aria-busy={active() ? "true" : undefined}
              onClick={refresh}
            >
              {active() ? "갱신 중" : "갱신"}
            </Button>
            <Button icon="edit" onClick={() => setDialog("rename")}>
              이름 변경
            </Button>
            <Button icon="link" onClick={() => setDialog("link")}>
              YouTube 소스 연결
            </Button>
            <Button
              variant="ghost"
              icon={props.paused ? "play" : "pause"}
              onClick={() => props.onPause()}
            >
              {props.paused ? "자동 갱신 재개" : "자동 갱신 일시정지"}
            </Button>
          </>
        }
      />
      <Show when={active() && props.scan?.full && props.channel.items.length > 0}>
        <div class={styles.progress} role="status">
          <StatusChip status="collecting" /> · 페이지 {props.scan?.pages} · 항목{" "}
          {props.scan?.observed}개 확인
        </div>
      </Show>
      <Show when={props.scan?.feedError}>
        {(message) => (
          <Alert tone="warning" title="RSS 피드를 읽지 못했어요">
            {message()} {active() ? "채널 탭에서 계속 수집하고 있어요." : ""}
          </Alert>
        )}
      </Show>
      <Show when={props.scan?.error}>
        {(message) => (
          <Alert tone="danger" title="채널을 갱신하지 못했어요">
            {message()}
          </Alert>
        )}
      </Show>
      <Show when={problem()}>
        {(message) => (
          <Alert tone="danger" title="요청을 처리하지 못했어요">
            {message()}
          </Alert>
        )}
      </Show>
      <Switch>
        <Match when={!props.channel.items.length && active()}>
          <VideoGridSkeleton label="항목 수집 중" />
        </Match>
        <Match when={!props.channel.items.length}>
          <Empty
            icon="film"
            title="아직 항목이 없어요"
            action={
              <Show when={linked()}>
                <Button icon="refresh" onClick={refresh}>
                  갱신
                </Button>
              </Show>
            }
          >
            {linked()
              ? "채널을 갱신해 새 항목을 확인해 보세요."
              : "파일을 가져오면 여기에 표시돼요."}
          </Empty>
        </Match>
        <Match when={props.dateLayout === "grouped"}>
          <For each={groups()} keyed={(group) => group.label}>
            {(group) => (
              <section class={styles.group}>
                <SectionHead count={group().items.length}>{group().label}</SectionHead>
                <ChannelItemsGrid
                  items={group().items}
                  source={props.source}
                  grouped
                  onOpen={open}
                />
              </section>
            )}
          </For>
        </Match>
        <Match when={true}>
          <ChannelItemsGrid
            items={props.channel.items}
            source={props.source}
            grouped={false}
            onOpen={open}
          />
        </Match>
      </Switch>
      <Show when={dialog() === "rename"}>
        <RenameDialog
          source={props.source}
          channel={props.channel}
          onClose={() => setDialog(undefined)}
          onSaved={() => visit(props.channel.id)}
        />
      </Show>
      <Show when={dialog() === "link"}>
        <LinkSourceDialog
          source={props.source}
          id={props.channel.id}
          onClose={() => setDialog(undefined)}
          onVisit={visit}
        />
      </Show>
    </div>
  );
}

function PublishedDate(props: { item: ChannelItemView; grouped: boolean }) {
  const date = createMemo(() => formatPublished(props.item.published));
  const label = () => {
    const value = date();
    if (!props.grouped) return value.label;
    if (value.precision === "exact") return value.time;
    return value.precision === "day" ? "시각 미상" : "";
  };
  return (
    <Show when={label() || date().precision === "approximate"}>
      <span>
        <Tooltip
          label={date().tooltip}
          render={(trigger) => (
            <span {...trigger} aria-label={date().label} tabindex={0} class={styles.date}>
              {label()}
              <Show when={date().precision === "approximate"}>
                <span class={styles.estimate}>추정</span>
              </Show>
            </span>
          )}
        />
      </span>
    </Show>
  );
}

function ChannelItemsGrid(props: {
  items: ChannelItemView[];
  source: ChannelsSource;
  grouped: boolean;
  onOpen: (id: ItemId) => void;
}) {
  function duration(seconds: number | null) {
    return seconds === null ? undefined : formatClock(seconds);
  }
  return (
    <VideoGrid>
      <For each={props.items} keyed={(item) => item.id}>
        {(item) => (
          <VideoCard
            title={item().title}
            image={props.source.thumbnailUrl(item())}
            badge={duration(item().durationSeconds)}
            status={item().missingMedia ? "fileMissing" : item().hasMedia ? "saved" : undefined}
            onOpen={
              item().hasMedia && !item().missingMedia ? () => props.onOpen(item().id) : undefined
            }
            meta={<PublishedDate item={item()} grouped={props.grouped} />}
          />
        )}
      </For>
    </VideoGrid>
  );
}
