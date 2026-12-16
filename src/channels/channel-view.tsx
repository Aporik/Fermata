import { createMemo, createSignal, For, Show, Switch, Match } from "solid-js";
import type {
  ChannelDetail,
  ChannelId,
  ChannelItemView,
  DownloadStatusDto,
  ItemId,
} from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { describe } from "../downloads/describe";
import type { Downloads } from "../downloads/downloads";
import { isRunning, SaveMenuItems } from "../downloads/save-menu";
import { Empty } from "../ui/components/empty";
import { MenuItem, MenuSeparator } from "../ui/components/menu";
import { Popover } from "../ui/components/popover";
import { StatusChip } from "../ui/components/status";
import { Tooltip } from "../ui/components/tooltip";
import { formatClock } from "../ui/format";
import { ChannelHeader } from "../ui/layout/channel-header";
import { VideoGrid, VideoGridSkeleton } from "../ui/layout/video-grid";
import { VideoCard } from "../ui/layout/video-card";
import type { ChannelsSource, Scan } from "./source";
import { formatPublished } from "./date";
import { RenameDialog } from "./rename-dialog";
import { LinkSourceDialog } from "./link-source-dialog";
import styles from "./channel-view.module.css";

export function ChannelView(props: {
  source: ChannelsSource;
  downloads: Downloads;
  channel: ChannelDetail;
  scan?: Scan;
  automation: boolean;
  onAutomation: () => void;
  onVisit: (id: ChannelId) => void;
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
              icon={props.automation ? "pause" : "play"}
              onClick={() => props.onAutomation()}
            >
              {props.automation ? "자동 갱신 끄기" : "자동 갱신 켜기"}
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
        <Match when={true}>
          <ChannelItemsGrid
            items={props.channel.items}
            source={props.source}
            downloads={props.downloads}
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

function PublishedDate(props: { item: ChannelItemView }) {
  const date = createMemo(() => formatPublished(props.item.published));
  return (
    <span>
      <Tooltip
        label={date().tooltip}
        render={(trigger) => (
          <span {...trigger} aria-label={date().label} tabindex={0} class={styles.date}>
            {date().label}
            <Show when={date().precision === "approximate"}>
              <span class={styles.estimate}>추정</span>
            </Show>
          </span>
        )}
      />
    </span>
  );
}

function ChannelItemsGrid(props: {
  items: ChannelItemView[];
  source: ChannelsSource;
  downloads: Downloads;
  onOpen: (id: ItemId) => void;
}) {
  function duration(seconds: number | null) {
    return seconds === null ? undefined : formatClock(seconds);
  }
  function status(item: ChannelItemView) {
    const download = props.downloads.status(item.id);
    if (download) return isRunning(download) ? "downloading" : "failed";
    return item.missingMedia ? "fileMissing" : item.hasMedia ? "saved" : undefined;
  }
  const playable = (item: ChannelItemView) => item.hasMedia && !item.missingMedia;
  const saveable = (item: ChannelItemView) => item.source?.provider === "youtube";
  return (
    <VideoGrid>
      <For each={props.items} keyed={(item) => item.id}>
        {(item) => (
          <VideoCard
            title={item().title}
            image={props.source.thumbnailUrl(item())}
            badge={duration(item().durationSeconds)}
            status={status(item())}
            onOpen={playable(item()) ? () => props.onOpen(item().id) : undefined}
            menu={
              saveable(item()) || playable(item())
                ? () => (
                    <>
                      <Show when={saveable(item())}>
                        <SaveMenuItems
                          status={props.downloads.status(item().id)}
                          onSave={(quality) => props.downloads.save(item().id, quality)}
                          onSaveChat={() => props.downloads.saveChat(item().id)}
                          onCancel={() => props.downloads.cancel(item().id)}
                        />
                      </Show>
                      <Show when={saveable(item()) && playable(item())}>
                        <MenuSeparator />
                      </Show>
                      <Show when={playable(item())}>
                        <MenuItem icon="play" onSelect={() => props.onOpen(item().id)}>
                          열기
                        </MenuItem>
                      </Show>
                    </>
                  )
                : undefined
            }
            meta={
              <>
                <PublishedDate item={item()} />
                <Show when={props.downloads.status(item().id)}>
                  {(download) => (
                    <span role="status" title={failureDetail(download())}>
                      {describe(download())}
                    </span>
                  )}
                </Show>
              </>
            }
          />
        )}
      </For>
    </VideoGrid>
  );
}

function failureDetail(status: DownloadStatusDto) {
  return status.state === "failed" ? status.detail : undefined;
}
