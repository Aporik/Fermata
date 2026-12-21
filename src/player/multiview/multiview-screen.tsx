import type { JSX } from "@solidjs/web";
import {
  createMemo,
  createSignal,
  createStore,
  Errored,
  For,
  Loading,
  onSettled,
  Show,
  untrack,
} from "solid-js";
import type { ItemId, LibraryItem } from "../../desktop/bindings";
import type { LibrarySource } from "../../library/source";
import { Button } from "../../ui/components/button";
import { Dialog } from "../../ui/components/dialog";
import { Empty } from "../../ui/components/empty";
import { SearchField } from "../../ui/components/field";
import { Popover } from "../../ui/components/popover";
import { Thumbnail } from "../../ui/components/thumbnail";
import { formatClock } from "../../ui/format";
import { Panel } from "../../ui/layout/panel";
import { fold } from "../../organize/fold";
import type { Engine } from "../engine";
import type { PlayerSource } from "../source";
import { Cell } from "./cell";
import { layoutsFor, type Layout, type Rect } from "./layouts";
import { linkedVideo } from "./link";
import { multiview, type Entry } from "./multiview";
import styles from "./multiview-screen.module.css";

/** Typing waits this long before it searches. Enter searches at once. */
const pause = 150;

const place = (rect: Rect | undefined): JSX.CSSProperties =>
  rect
    ? {
        left: `${rect.x * 100}%`,
        top: `${rect.y * 100}%`,
        width: `${rect.width * 100}%`,
        height: `${rect.height * 100}%`,
      }
    : { display: "none" };

const length = (seconds: number | null) => (seconds === null ? undefined : formatClock(seconds));

/** Plays several videos at once, saved ones and ones online, each with its own sound. */
export function MultiviewScreen(props: { source: PlayerSource; library: LibrarySource }) {
  const entries = multiview.entries;
  const empty = () => entries().length === 0;
  const layouts = createMemo(() => layoutsFor(Math.max(entries().length, 1)));
  const layout = () => layouts()[multiview.layoutIndex()] ?? layouts()[0];
  // The cells keep one order in the page, so a swap moves no video and none of them reloads.
  const settled = createMemo(() => entries().toSorted((a, b) => (a.id < b.id ? -1 : 1)));
  const slot = (id: ItemId) => entries().findIndex((entry) => entry.id === id);
  const engines = new Map<ItemId, Engine>();
  const [playing, setPlaying] = createStore<Record<ItemId, boolean>>({});
  const anyPlaying = () => entries().some((entry) => playing[entry.id]);
  const [full, setFull] = createSignal(false);

  // The whole page goes to fullscreen, so what the toolbar opens shows over it too.
  function toggleFull() {
    if (document.fullscreenElement) void document.exitFullscreen();
    else if (!empty()) void document.documentElement.requestFullscreen();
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
          <LayoutPicker
            layouts={layouts()}
            current={layout()}
            disabled={layouts().length < 2}
            onSelect={multiview.setLayoutIndex}
          />
          <SwapCells disabled={entries().length < 2} layout={layout()} />
          <Button
            variant="ghost"
            size="sm"
            icon="eraser"
            disabled={empty()}
            onClick={() => multiview.clear()}
          >
            <Label>초기화</Label>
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
              <Label>{full() ? "전체 화면 종료" : "전체 화면"}</Label>
            </Button>
          </span>
        </div>
        <div class={styles.stage}>
          <Show when={empty()}>
            <div class={styles.empty}>
              <Empty icon="multiview" title="넣은 영상이 없어요">
                위에서 영상을 추가하거나 영상 메뉴에서 넣을 수 있어요.
              </Empty>
            </div>
          </Show>
          <For each={settled()} keyed={(entry) => entry.id}>
            {(entry) => {
              const { id } = untrack(entry);
              return (
                <div class={styles.cell} style={place(layout()[slot(id)])}>
                  <Cell
                    entry={entry()}
                    source={props.source}
                    loud={multiview.loud().includes(id)}
                    onToggleSound={() => multiview.toggleSound(id)}
                    onRemove={() => multiview.remove(id)}
                    onTitle={(title) => multiview.rename(id, title)}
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
                </div>
              );
            }}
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
          label="제목, 채널 이름, 태그 또는 YouTube 링크"
          value={draft()}
          onInput={(value) => {
            setDraft(value);
            search(value, pause);
          }}
          onSubmit={() => search(draft(), 0)}
        />
      </div>
      <Errored fallback={(error) => <p class={styles.none}>{String(error())}</p>}>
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
    <ul class={styles.found} role="status" aria-label="불러오는 중">
      <For each={[0, 1, 2]}>
        {() => (
          <li>
            <Thumbnail />
          </li>
        )}
      </For>
    </ul>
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
  const results = createMemo(() =>
    props.library.search({ text: props.text, filter: "saved", tag: null }),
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
          {(item) => <ItemResult library={props.library} item={item()} />}
        </For>
      </ul>
    </>
  );
}

const youtubeId = ({ source }: LibraryItem) =>
  source?.provider === "youtube" ? source.id : undefined;

/** An item, which plays the YouTube video `online`, or else its saved file. */
function ItemResult(props: { library: LibrarySource; item: LibraryItem; online?: string }) {
  return (
    <Result
      entry={{
        id: props.item.id,
        title: props.item.title,
        online: props.online,
      }}
      image={props.library.thumbnailUrl(props.item)}
      badge={length(props.item.durationSeconds)}
      channel={props.item.channelName}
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

function LayoutPicker(props: {
  layouts: Layout[];
  current: Layout;
  disabled: boolean;
  onSelect: (index: number) => void;
}) {
  const [open, setOpen] = createSignal(false);
  return (
    <Popover
      title="레이아웃 변경"
      open={open()}
      onOpenChange={setOpen}
      trigger={(trigger) => (
        <Button {...trigger} variant="ghost" size="sm" icon="multiview" disabled={props.disabled}>
          <Label>레이아웃</Label>
        </Button>
      )}
    >
      <div class={styles.layouts}>
        <For each={props.layouts}>
          {(layout, index) => (
            <button
              type="button"
              class={styles.layout}
              aria-label={`레이아웃 ${index() + 1}`}
              aria-pressed={props.current === layout ? "true" : "false"}
              onClick={() => {
                props.onSelect(index());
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

/**
 * Two cells trade places by pressing one after the other. WebView2 in Tauri keeps HTML drag and drop
 * for files, so cells do not drag.
 */
function SwapCells(props: { disabled: boolean; layout: Layout }) {
  const [picked, setPicked] = createSignal<number>();

  function swap(from: number, to: number) {
    setPicked(undefined);
    multiview.swap(from, to);
  }

  return (
    <Dialog
      title="자리 바꾸기"
      description="두 칸을 차례로 눌러 자리를 바꿔 보세요."
      onOpenChange={() => setPicked(undefined)}
      trigger={(trigger) => (
        <Button {...trigger} variant="ghost" size="sm" icon="swap" disabled={props.disabled}>
          <Label>자리 바꾸기</Label>
        </Button>
      )}
    >
      <div class={[styles.preview, styles.swap]}>
        <For each={multiview.entries()}>
          {(entry: Entry, index) => (
            <button
              type="button"
              style={place(props.layout[index()])}
              aria-pressed={picked() === index() ? "true" : "false"}
              onClick={() => {
                const from = picked();
                if (from === undefined) setPicked(index());
                else swap(from, index());
              }}
            >
              <span>{entry.title}</span>
            </button>
          )}
        </For>
      </div>
    </Dialog>
  );
}
