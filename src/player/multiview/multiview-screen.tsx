import type { JSX } from "@solidjs/web";
import {
  createMemo,
  createSignal,
  createStore,
  Errored,
  For,
  Loading,
  onSettled,
  Repeat,
  Show,
  untrack,
} from "solid-js";
import type { ItemId, LibraryItem, LibraryQuery } from "../../desktop/bindings";
import { latestOnly } from "../../library/latest-only";
import type { LibrarySource } from "../../library/source";
import { Button } from "../../ui/components/button";
import { Dialog } from "../../ui/components/dialog";
import { Empty } from "../../ui/components/empty";
import { ErrorText } from "../../ui/components/error-text";
import { SearchField } from "../../ui/components/field";
import { Popover } from "../../ui/components/popover";
import { Bar } from "../../ui/components/skeleton";
import skeleton from "../../ui/components/skeleton.module.css";
import { Thumbnail } from "../../ui/components/thumbnail";
import { formatClock } from "../../ui/format";
import { createFullscreenToggle } from "../../ui/layout/fullscreen";
import { Panel } from "../../ui/layout/panel";
import { fold } from "../../organize/fold";
import type { Engine } from "../engine";
import type { PlayerSource } from "../source";
import { Cell } from "./cell";
import { ChatCell } from "./chat-cell";
import { place } from "./frame";
import { linkedVideo } from "./link";
import { multiview, type Entry } from "./multiview";
import styles from "./multiview-screen.module.css";

/** Typing waits this long before it searches. Enter searches at once. */
const pause = 150;

const length = (seconds: number | null) => (seconds === null ? undefined : formatClock(seconds));

/** Plays several videos at once, saved ones and ones online, each with its own sound. */
export function MultiviewScreen(props: { source: PlayerSource; library: LibrarySource }) {
  const entries = multiview.entries;
  const empty = () => entries().length === 0;
  // The cells keep one order in the page, so a swap moves no video and none of them reloads.
  const settled = createMemo(() => entries().toSorted((a, b) => (a.id < b.id ? -1 : 1)));
  const engines = new Map<ItemId, Engine>();
  const [playing, setPlaying] = createStore<Record<ItemId, boolean>>({});
  const [positions, setPositions] = createStore<Record<ItemId, number>>({});
  const anyPlaying = () => entries().some((entry) => playing[entry.id]);
  const [full, setFull] = createSignal(false);
  const toggleFullscreen = createFullscreenToggle();

  // The whole page goes to fullscreen, so what the toolbar opens shows over it too.
  function toggleFull() {
    if (document.fullscreenElement || !empty()) void toggleFullscreen(document.documentElement);
  }
  onSettled(() => {
    const change = () => setFull(document.fullscreenElement !== null);
    const press = (event: KeyboardEvent) => {
      if (event.code !== "KeyF" || event.repeat || event.defaultPrevented) return;
      if (event.ctrlKey || event.altKey || event.metaKey || event.shiftKey) return;
      const { target } = event;
      // A slider keeps the focus after a press and has no use for the key.
      const busy = "input:not([type='range']), dialog, [role='dialog'], [popover]";
      if (target instanceof Element && target.closest(busy)) return;
      event.preventDefault();
      toggleFull();
    };
    document.addEventListener("fullscreenchange", change);
    addEventListener("keydown", press);
    return () => {
      document.removeEventListener("fullscreenchange", change);
      removeEventListener("keydown", press);
      if (document.fullscreenElement) void document.exitFullscreen();
    };
  });

  function playAll() {
    const on = !anyPlaying();
    for (const engine of engines.values())
      if (on) engine.play();
      else engine.pause();
  }

  return (
    <Panel fixed>
      <div class={styles.page} data-full={full() ? "" : undefined}>
        <div class={styles.toolbar} role="toolbar" aria-label="멀티뷰">
          <AddItems library={props.library} />
          <LayoutPicker />
          <SwapCells />
          <Button
            variant="ghost"
            size="sm"
            icon="eraser"
            disabled={empty()}
            onClick={() => multiview.clear()}
          >
            <Label>모두 빼기</Label>
          </Button>
          <span class={styles.end}>
            <Button
              variant="ghost"
              size="sm"
              icon={anyPlaying() ? "pause" : "play"}
              disabled={empty()}
              onClick={playAll}
            >
              <Label>{anyPlaying() ? "모두 일시정지" : "모두 재생"}</Label>
            </Button>
            <Button
              variant={multiview.solo() ? "secondary" : "ghost"}
              size="sm"
              icon="volume"
              aria-pressed={multiview.solo() ? "true" : "false"}
              onClick={() => multiview.setSolo(!multiview.solo())}
            >
              <Label>한 영상만 소리 켜기</Label>
            </Button>
            <Button
              variant="ghost"
              size="sm"
              icon={full() ? "fullscreenExit" : "fullscreen"}
              disabled={empty() && !full()}
              onClick={toggleFull}
            >
              <Label>{full() ? "전체 화면 나가기" : "전체 화면"}</Label>
            </Button>
          </span>
        </div>
        <div class={styles.stage} data-stage data-dragging={multiview.dragged() ? "" : undefined}>
          <Show when={empty()}>
            <div class={styles.empty}>
              <Empty icon="multiview" title="추가한 영상이 없어요" />
            </div>
          </Show>
          <For each={settled()} keyed={(entry) => entry.id}>
            {(entry) => {
              const { id } = untrack(entry);
              return (
                <Cell
                  entry={entry()}
                  source={props.source}
                  loud={multiview.loud().includes(id)}
                  onToggleSound={() => multiview.toggleSound(id)}
                  onRemove={() => multiview.remove(id)}
                  onPosition={(seconds) =>
                    setPositions((draft) => {
                      draft[id] = seconds;
                    })
                  }
                  onEngine={(engine) => {
                    if (engine) engines.set(id, engine);
                    else engines.delete(id);
                  }}
                  onPlaying={(on) =>
                    setPlaying((draft) => {
                      draft[id] = on;
                    })
                  }
                />
              );
            }}
          </For>
          <For each={multiview.chats()} keyed={(chat) => chat.id}>
            {(chat) => (
              <ChatCell chat={chat()} source={props.source} position={positions[chat().of] ?? 0} />
            )}
          </For>
        </div>
      </div>
    </Panel>
  );
}

/** The text of a toolbar button. Only a screen reader gets it where it does not fit. */
function Label(props: { children: JSX.Element }) {
  return <span class={styles.label}>{props.children}</span>;
}

/** Puts videos on the stage or takes them off, while the others play on. */
function AddItems(props: { library: LibrarySource }) {
  const [draft, setDraft] = createSignal("");
  const [text, setText] = createSignal("");
  let timer: number | undefined;
  function search(value: string, delay: number) {
    window.clearTimeout(timer);
    timer = window.setTimeout(() => setText(value.trim()), delay);
  }
  onSettled(() => () => window.clearTimeout(timer));

  return (
    <Dialog
      title="영상 추가"
      wide
      trigger={(trigger) => (
        <Button {...trigger} variant="primary" size="sm" icon="add">
          영상 추가
        </Button>
      )}
    >
      <div class={styles.find}>
        <SearchField
          label="제목, 채널 이름, 태그, 노래 또는 YouTube 링크"
          value={draft()}
          onInput={(value) => {
            setDraft(value);
            search(value, pause);
          }}
          onSubmit={() => search(draft(), 0)}
        />
      </div>
      <Errored
        fallback={(error) => (
          <p class={styles.none}>
            <ErrorText error={error()} />
          </p>
        )}
      >
        <Loading fallback={<FoundSkeleton />}>
          <Show
            when={linkedVideo(text())}
            fallback={<Found library={props.library} text={text()} />}
          >
            {(video) => <Linked library={props.library} video={video()} />}
          </Show>
        </Loading>
      </Errored>
    </Dialog>
  );
}

function FoundSkeleton() {
  return (
    <div class={[styles.found, skeleton.place]} role="status" aria-label="불러오는 중">
      <Repeat count={6}>
        {() => (
          <div aria-hidden="true">
            <Thumbnail place />
            <div class={styles.title}>
              <Bar width="85%" />
            </div>
            <div class={styles.channel}>
              <Bar width="45%" />
            </div>
          </div>
        )}
      </Repeat>
    </div>
  );
}

/** The video of a link, saved or not. */
function Linked(props: { library: LibrarySource; video: string }) {
  const item = createMemo(() => props.library.byVideo(props.video));
  return (
    <ul class={styles.found}>
      <Show
        when={item()}
        fallback={
          <Result entry={{ id: props.video, title: "YouTube 영상", online: props.video }} />
        }
      >
        {(item) => (
          <ItemResult
            library={props.library}
            item={item()}
            online={item().media === "saved" ? undefined : props.video}
          />
        )}
      </Show>
    </ul>
  );
}

/** What is on air now, then saved items, both as `text` narrows them. */
function Found(props: { library: LibrarySource; text: string }) {
  const onAir = createMemo(() => props.library.onAir());
  const live = () => {
    const words = fold(props.text).split(/\s+/);
    return onAir().filter((item) => {
      const name = fold(`${item.title} ${item.channelName}`);
      return youtubeId(item) && words.every((word) => name.includes(word));
    });
  };
  const search = latestOnly((query: LibraryQuery) => props.library.search(query));
  const results = createMemo(() =>
    search({
      scope: { text: props.text, channel: null, sort: "newest", limit: 200 },
      filter: "saved",
      kind: null,
      tag: null,
    }),
  );
  // The filter also finds items whose file is missing, which cannot play.
  const saved = () => results().items.filter((item) => item.media === "saved");
  return (
    <>
      <Show when={live().length}>
        <h3 class={styles.kind}>지금 라이브</h3>
        <ul class={styles.found}>
          <For each={live()} keyed={(item) => item.id}>
            {(item) => (
              <ItemResult library={props.library} item={item()} online={youtubeId(item())} />
            )}
          </For>
        </ul>
        <h3 class={styles.kind}>저장한 영상</h3>
      </Show>
      <ul class={styles.found}>
        <For
          each={saved()}
          keyed={(item) => item.id}
          fallback={<li class={styles.none}>찾은 영상이 없어요.</li>}
        >
          {(item) => (
            <ItemResult
              library={props.library}
              item={item()}
              song={results().lines[item().id]?.songs[0]?.title}
            />
          )}
        </For>
      </ul>
    </>
  );
}

const youtubeId = ({ source }: LibraryItem) =>
  source?.provider === "youtube" ? source.id : undefined;

/** An item, which plays the YouTube video `online`, or else its saved file. */
function ItemResult(props: {
  library: LibrarySource;
  item: LibraryItem;
  online?: string;
  /** The song it was found by. */
  song?: string;
}) {
  return (
    <Result
      entry={{
        id: props.item.id,
        title: props.item.title,
        online: props.online,
      }}
      image={props.library.thumbnailUrl(props.item)}
      badge={length(props.item.durationSeconds)}
      channel={[props.item.channelName, props.song].filter(Boolean).join(" · ")}
    />
  );
}

function Result(props: { entry: Entry; image?: string; badge?: string; channel?: string }) {
  const inside = () => multiview.has(props.entry.id);
  return (
    <li>
      <button
        type="button"
        class={styles.result}
        aria-pressed={inside() ? "true" : "false"}
        onClick={() => multiview.toggle(props.entry)}
      >
        <Thumbnail image={props.image} badge={inside() ? "추가함" : props.badge} />
        <span class={styles.title}>{props.entry.title}</span>
        <span class={styles.channel}>{props.channel}</span>
      </button>
    </li>
  );
}

function LayoutPicker() {
  const layouts = createMemo(() => multiview.layouts());
  const disabled = () => layouts().length < 2 && multiview.layoutIndex() !== undefined;
  const [open, setOpen] = createSignal(false);
  return (
    <Popover
      title="레이아웃"
      titleLook="hidden"
      open={open()}
      onOpenChange={setOpen}
      trigger={(trigger) => (
        <Button {...trigger} variant="ghost" size="sm" icon="multiview" disabled={disabled()}>
          <Label>레이아웃</Label>
        </Button>
      )}
    >
      <div class={styles.layouts}>
        <For each={layouts()}>
          {(layout, index) => (
            <button
              type="button"
              class={styles.layout}
              aria-label={`레이아웃 ${index() + 1}`}
              aria-pressed={multiview.layoutIndex() === index() ? "true" : "false"}
              onClick={() => {
                multiview.setLayoutIndex(index());
                setOpen(false);
              }}
            >
              <span class={styles.preview}>
                <For each={layout}>{(rect) => <span style={place(rect)} />}</For>
              </span>
            </button>
          )}
        </For>
      </div>
    </Popover>
  );
}

/** Two cells trade places by pressing one after the other. */
function SwapCells() {
  const [picked, setPicked] = createSignal<string>();
  const disabled = () => multiview.entries().length + multiview.chats().length < 2;
  const cells = () => [
    ...multiview.entries().map(({ id, title }) => ({ id, title })),
    ...multiview.chats().map(({ id, of }) => ({
      id,
      title: `채팅 · ${multiview.entries().find((entry) => entry.id === of)?.title}`,
    })),
  ];

  function pick(id: string) {
    const other = picked();
    if (other === undefined) {
      setPicked(id);
      return;
    }
    setPicked(undefined);
    if (other !== id) multiview.swap(other, id);
  }

  return (
    <Dialog
      title="자리 바꾸기"
      description="두 칸을 차례로 누르세요."
      onOpenChange={() => setPicked(undefined)}
      trigger={(trigger) => (
        <Button {...trigger} variant="ghost" size="sm" icon="swap" disabled={disabled()}>
          <Label>자리 바꾸기</Label>
        </Button>
      )}
    >
      <div class={[styles.preview, styles.swap]}>
        <For each={cells()} keyed={(cell) => cell.id}>
          {(cell) => (
            <button
              type="button"
              style={place(multiview.rects()[cell().id])}
              aria-pressed={picked() === cell().id ? "true" : "false"}
              onClick={() => pick(cell().id)}
            >
              <span>{cell().title}</span>
            </button>
          )}
        </For>
      </div>
    </Dialog>
  );
}
