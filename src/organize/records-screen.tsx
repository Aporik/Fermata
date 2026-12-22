import { Tabs, TabsPanel } from "@ui-sdk/solid/tabs";
import {
  createMemo,
  createSignal,
  Errored,
  For,
  Loading,
  Match,
  onSettled,
  Show,
  Switch,
} from "solid-js";
import type {
  Clip,
  ExportMode,
  ItemId,
  ItemRecordsDto,
  LibraryItem,
  RecordsDto,
  ScreenshotDto,
} from "../desktop/bindings";
import { PublishedDate } from "../videos/published-date";
import type { LibrarySource } from "../library/source";
import { exportTo } from "../player/clips/export";
import type { PlayerSource } from "../player/source";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { confirm } from "../ui/components/dialog";
import { Empty } from "../ui/components/empty";
import { ErrorText } from "../ui/components/error-text";
import { PageTitle } from "../ui/components/heading";
import { LineTabs } from "../ui/components/line-tabs";
import { MenuItem, MenuSeparator, MenuSub } from "../ui/components/menu";
import { More } from "../ui/components/more";
import { Bar } from "../ui/components/skeleton";
import { createKept } from "../ui/layout/kept-scroll";
import { formatClock } from "../ui/format";
import { Page, Panel } from "../ui/layout/panel";
import { ResultRow, ResultRowsSkeleton } from "../ui/layout/result-row";
import { VideoCard } from "../ui/layout/video-card";
import { VideoGrid, VideoGridSkeleton } from "../ui/layout/video-grid";
import { VideoRow, VideoRowsSkeleton } from "../ui/layout/video-row";
import { clipHref, firstTime, noteHref, screenshotHref } from "./moments";
import { fail, type Organizer } from "./organizer";
import styles from "./records-screen.module.css";
import { RenameDialog } from "./rename-dialog";
import { TimedText } from "./timed-text";

/** Records a tab shows before the person asks for more. */
const PAGE = 100;
/** Lines of a note a row shows before the person asks for the rest. */
const NOTE_LINES = 6;

type RecordTab = "screenshots" | "clips" | "notes";
const recordTabs: RecordTab[] = ["screenshots", "clips", "notes"];
const tabLabels: Record<RecordTab, string> = {
  screenshots: "스크린샷",
  clips: "클립",
  notes: "메모",
};

/** The tab last chosen, kept until Fermata quits. */
const [chosenTab, setChosenTab] = createSignal<RecordTab>();

/** A clip with the item it lies in, which is missing once the Archive no longer holds it. */
interface ItemClip {
  id: ItemId;
  item: LibraryItem | undefined;
  /** The item has a picture. */
  video: boolean;
  clip: Clip;
}

interface Sources {
  organizer: Organizer;
  library: LibrarySource;
  player: PlayerSource;
}

/** The person's screenshots, clips and notes across every item. */
export function RecordsScreen(props: Sources) {
  // Through the queue, so notes and screenshots still being saved are listed.
  const found = createMemo(() => props.organizer.enqueue(() => props.organizer.source().records()));
  return (
    <Panel>
      <Page>
        <PageTitle>내 기록</PageTitle>
        <Errored
          fallback={(error, retry) => (
            <Alert
              tone="danger"
              title="내 기록을 불러오지 못했어요"
              action={<Button onClick={retry}>다시 시도</Button>}
            >
              <ErrorText error={error()} />
            </Alert>
          )}
        >
          <Loading fallback={<RecordsSkeleton tab={chosenTab() ?? "screenshots"} />}>
            <Records
              found={found()}
              organizer={props.organizer}
              library={props.library}
              player={props.player}
            />
          </Loading>
        </Errored>
      </Page>
    </Panel>
  );
}

function chooseTab(value: unknown) {
  const tab = recordTabs.find((tab) => tab === value);
  if (tab) setChosenTab(tab);
}

function RecordsSkeleton(props: { tab: RecordTab }) {
  const label = "내 기록 불러오는 중";
  return (
    <Tabs value={props.tab} onValueChange={chooseTab}>
      <div class={styles.tabs}>
        <LineTabs
          label="기록 종류"
          tabs={recordTabs.map((value) => ({ value, label: tabLabels[value], count: null }))}
        />
      </div>
      <Switch>
        <Match when={props.tab === "screenshots"}>
          <div class={styles.grid}>
            <VideoGridSkeleton label={label} />
          </div>
        </Match>
        <Match when={props.tab === "clips"}>
          <div class={styles.waiting}>
            <VideoRowsSkeleton label={label} plain />
          </div>
        </Match>
        <Match when={props.tab === "notes"}>
          <div class={styles.rows}>
            <ResultRowsSkeleton label={label}>
              {() => (
                <>
                  <div class={styles.source}>
                    <Bar width="120px" />
                  </div>
                  <div class={styles.note}>
                    <Bar width="50%" />
                    <Bar width="35%" />
                  </div>
                </>
              )}
            </ResultRowsSkeleton>
          </div>
        </Match>
      </Switch>
    </Tabs>
  );
}

function Records(props: Sources & { found: RecordsDto }) {
  const items = createMemo(() => new Map(props.found.items.map((item) => [item.id, item])));
  /** Clips of items edited here, as saved. The list keeps its order until the screen reopens. */
  const [edited, setEdited] = createSignal(new Map<ItemId, Clip[]>());
  const clips = createMemo(() =>
    props.found.work.flatMap((work) =>
      (edited().get(work.item) ?? work.clips).map((clip): ItemClip => ({
        id: work.item,
        item: items().get(work.item),
        video: work.video,
        clip,
      })),
    ),
  );
  const notes = createMemo(() => props.found.work.filter((work) => work.notes.trim()));
  const count = (tab: RecordTab) =>
    ({
      screenshots: props.found.screenshots.length,
      clips: clips().length,
      notes: notes().length,
    })[tab];
  // Opens on what there is, and stays there when its last record is deleted.
  const first = createMemo((): RecordTab => {
    if (props.found.screenshots.length > 0) return "screenshots";
    if (props.found.work.some((work) => work.clips.length > 0)) return "clips";
    return props.found.work.length > 0 ? "notes" : "screenshots";
  });
  return (
    <Tabs value={chosenTab() ?? first()} onValueChange={chooseTab}>
      <div class={styles.tabs}>
        <LineTabs
          label="기록 종류"
          tabs={recordTabs.map((value) => ({
            value,
            label: tabLabels[value],
            count: count(value),
          }))}
        />
      </div>
      <TabsPanel value="screenshots">
        <Screenshots
          shots={props.found.screenshots}
          items={items()}
          imageOf={(shot) => props.organizer.source().screenshotUrl(shot.id)}
        />
      </TabsPanel>
      <TabsPanel value="clips">
        <Clips
          clips={clips()}
          organizer={props.organizer}
          library={props.library}
          player={props.player}
          onSaved={(item, saved) => setEdited((before) => new Map(before).set(item, saved))}
        />
      </TabsPanel>
      <TabsPanel value="notes">
        <NoteList notes={notes()} items={items()} library={props.library} />
      </TabsPanel>
    </Tabs>
  );
}

function Screenshots(props: {
  shots: ScreenshotDto[];
  items: Map<ItemId, LibraryItem>;
  imageOf: (shot: ScreenshotDto) => string;
}) {
  const [shown, setShown] = createKept("shots", PAGE);
  return (
    <Show
      when={props.shots.length > 0}
      fallback={
        <Empty icon="capture" title="스크린샷이 없어요">
          플레이어에서 찍으면 여기에 모여요.
        </Empty>
      }
    >
      <div class={styles.grid}>
        <VideoGrid>
          <For each={props.shots.slice(0, shown())} keyed={(shot) => shot.id}>
            {(shot) => {
              const item = () => props.items.get(shot().item);
              return (
                <VideoCard
                  // The file is named after the item, which the Archive may no longer hold.
                  title={item()?.title ?? shot().file.replace(/\.png$/i, "")}
                  href={screenshotHref(shot())}
                  dim={!shot().playable}
                  image={shot().saved ? props.imageOf(shot()) : undefined}
                  status={shot().saved ? undefined : "fileMissing"}
                  badge={formatClock(shot().seconds ?? 0)}
                  meta={<Show when={item()}>{(found) => <span>{found().channelName}</span>}</Show>}
                />
              );
            }}
          </For>
        </VideoGrid>
        <More shown={shown()} total={props.shots.length} onMore={() => setShown(shown() + PAGE)} />
      </div>
    </Show>
  );
}

function Clips(
  props: Sources & { clips: ItemClip[]; onSaved: (item: ItemId, clips: Clip[]) => void },
) {
  const [shown, setShown] = createKept("clips", PAGE);
  const [renaming, setRenaming] = createSignal<ItemClip>();
  /** The clip last opened, which alone may still move the page. */
  let opening: Clip | undefined;
  onSettled(() => () => (opening = undefined));

  async function open({ id, clip }: ItemClip) {
    opening = clip;
    try {
      const place = await props.player.placeClip(id, clip.id);
      if (opening === clip) location.hash = clipHref(id, place);
    } catch (error) {
      if (opening === clip) fail(error, "클립을 열지 못했어요.");
    }
  }

  function rename({ id, clip }: ItemClip, name: string) {
    props.organizer
      .enqueue(() => props.organizer.source().saveClip(id, { ...clip, name }))
      .then((saved) => props.onSaved(id, saved.clips), fail);
  }

  /** Asks first, since a deleted clip cannot come back. */
  async function remove({ id, clip }: ItemClip) {
    const agreed = await confirm({
      title: `'${clip.name}' 클립을 삭제할까요?`,
      description: "삭제한 클립은 되돌릴 수 없어요.",
      confirmLabel: "삭제",
      danger: true,
    });
    if (!agreed) return;
    props.organizer
      .enqueue(() => props.organizer.source().deleteClip(id, clip.id))
      .then((saved) => props.onSaved(id, saved.clips), fail);
  }

  function write({ id, clip }: ItemClip, mode: ExportMode) {
    void exportTo({
      source: props.player,
      item: id,
      target: { kind: "clip", id: clip.id },
      name: clip.name,
      mode,
    });
  }

  return (
    <>
      <Show
        when={props.clips.length > 0}
        fallback={
          <Empty icon="clip" title="클립이 없어요">
            플레이어 아래 가위 버튼으로 시작과 끝을 표시해요.
          </Empty>
        }
      >
        <ul class={styles.rows}>
          <For each={props.clips.slice(0, shown())} keyed={(found) => found.clip.id}>
            {(found) => (
              <ClipRow
                found={found()}
                library={props.library}
                onOpen={() => void open(found())}
                onRename={() => setRenaming(found())}
                onExport={(mode) => write(found(), mode)}
                onDelete={() => void remove(found())}
              />
            )}
          </For>
        </ul>
        <More shown={shown()} total={props.clips.length} onMore={() => setShown(shown() + PAGE)} />
      </Show>
      <RenameDialog
        label="클립 이름"
        name={renaming()?.clip.name}
        onClose={() => setRenaming(undefined)}
        onSave={(name) => {
          const found = renaming();
          if (found) rename(found, name);
        }}
      />
    </>
  );
}

function ClipRow(props: {
  found: ItemClip;
  library: LibrarySource;
  onOpen: () => void;
  onRename: () => void;
  onExport: (mode: ExportMode) => void;
  onDelete: () => void;
}) {
  const item = () => props.found.item;
  const clip = () => props.found.clip;
  /** Opening and exporting read the saved media. */
  const plays = () => item()?.media === "saved";
  const pictured = () => plays() && props.found.video;
  return (
    <VideoRow
      size="row"
      title={clip().name}
      onOpen={plays() ? props.onOpen : undefined}
      dim={!plays()}
      image={imageOf(props.library, item())}
      status={item()?.media === "fileMissing" ? "fileMissing" : undefined}
      badge={`${formatClock(clip().start ?? 0)}–${formatClock(clip().end ?? 0)}`}
      meta={
        <Show when={item()}>
          {(item) => (
            <>
              <span>{item().title}</span>
              <span>{item().channelName}</span>
            </>
          )}
        </Show>
      }
      menuLabel="클립 메뉴"
      menu={() => (
        <>
          <MenuItem icon="edit" onSelect={props.onRename}>
            이름 변경
          </MenuItem>
          <MenuSub icon="download" label="내보내기">
            <MenuItem icon="film" disabled={!pictured()} onSelect={() => props.onExport("copy")}>
              원본 그대로
            </MenuItem>
            <MenuItem icon="clip" disabled={!pictured()} onSelect={() => props.onExport("exact")}>
              정확하게 자르기
            </MenuItem>
            <MenuItem icon="music" disabled={!plays()} onSelect={() => props.onExport("sound")}>
              소리만
            </MenuItem>
          </MenuSub>
          <MenuSeparator />
          <MenuItem icon="trash" danger onSelect={props.onDelete}>
            삭제
          </MenuItem>
        </>
      )}
    />
  );
}

function NoteList(props: {
  notes: ItemRecordsDto[];
  items: Map<ItemId, LibraryItem>;
  library: LibrarySource;
}) {
  const [shown, setShown] = createKept("notes", PAGE);
  return (
    <Show
      when={props.notes.length > 0}
      fallback={
        <Empty icon="write" title="메모가 없어요">
          영상 옆 메모에 적으면 여기에 모여요.
        </Empty>
      }
    >
      <ul class={styles.rows}>
        <For each={props.notes.slice(0, shown())} keyed={(note) => note.item}>
          {(note) => (
            <NoteRow
              notes={note().notes}
              item={props.items.get(note().item)}
              library={props.library}
            />
          )}
        </For>
      </ul>
      <More shown={shown()} total={props.notes.length} onMore={() => setShown(shown() + PAGE)} />
    </Show>
  );
}

function NoteRow(props: { notes: string; item: LibraryItem | undefined; library: LibrarySource }) {
  const [whole, setWhole] = createSignal(false);
  const lines = createMemo(() => props.notes.trim().split("\n"));
  const href = (seconds: number | undefined) => props.item && noteHref(props.item, seconds);
  const opens = createMemo(() => href(firstTime(props.notes)));
  return (
    <ResultRow
      title={props.item?.title ?? "아카이브에 없는 항목"}
      href={opens()}
      dim={!opens()}
      image={imageOf(props.library, props.item)}
      status={props.item?.media === "fileMissing" ? "fileMissing" : undefined}
    >
      <Show when={props.item}>
        {(item) => (
          <p class={styles.source}>
            {item().channelName} · <PublishedDate published={item().published} />
          </p>
        )}
      </Show>
      <div class={styles.note}>
        <For each={whole() ? lines() : lines().slice(0, NOTE_LINES)} keyed={false}>
          {(line) => (
            <p>
              <TimedText
                text={line()}
                disabled={!opens()}
                onSeek={(seconds) => {
                  const to = href(seconds);
                  if (to) location.hash = to;
                }}
              />
            </p>
          )}
        </For>
      </div>
      <Show when={!whole() && lines().length > NOTE_LINES}>
        <div class={styles.rest}>
          <Button size="sm" variant="ghost" onClick={() => setWhole(true)}>
            더 보기
          </Button>
        </div>
      </Show>
    </ResultRow>
  );
}

function imageOf(library: LibrarySource, item: LibraryItem | undefined) {
  return item && library.thumbnailUrl(item);
}
