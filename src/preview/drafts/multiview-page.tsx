import { createMemo, createSignal, For, mapArray, Show } from "solid-js";
import type { JSX } from "@solidjs/web";
import { Button, IconButton } from "../../ui/components/button";
import { Dialog } from "../../ui/components/dialog";
import { SearchField } from "../../ui/components/field";
import { Empty } from "../../ui/components/empty";
import { Popover } from "../../ui/components/popover";
import { Select } from "../../ui/components/select";
import { Slider } from "../../ui/components/slider";
import { Thumbnail } from "../../ui/components/thumbnail";
import { formatClock } from "../../ui/format";
import { Panel } from "../../ui/layout/panel";
import { ChatMessages } from "./chat";
import { later } from "./later";
import { findChannel, findVideo, library, setLibrary, toggleMultiview } from "./library";
import { layoutsFor, type Layout, type Rect } from "./multiview-layouts";
import styles from "./multiview-page.module.css";
import { createPlayback, type Playback } from "./playback";

// Outlives the page, like the videos themselves.
const [layoutIndex, setLayoutIndex] = createSignal(0);
const [solo, setSolo] = createSignal(true);
/** Ids of the videos with sound. Until the user decides, `solo` does. */
const [chosenLoud, setChosenLoud] = createSignal<string[]>();

const place = (rect: Rect): JSX.CSSProperties => ({
  left: `${rect.x * 100}%`,
  top: `${rect.y * 100}%`,
  width: `${rect.width * 100}%`,
  height: `${rect.height * 100}%`,
});

const cellName = (layout: Layout) =>
  [`영상 ${layout.videos.length}칸`, layout.chats.length > 0 ? `채팅 ${layout.chats.length}칸` : ""]
    .filter(Boolean)
    .join(" · ");

export function MultiviewPage() {
  const ids = () => library.multiview;
  const empty = () => ids().length === 0;
  const layout = createMemo(() => {
    const layouts = layoutsFor(Math.max(ids().length, 1));
    return layouts[layoutIndex()] ?? layouts[0];
  });
  const loud = () => chosenLoud() ?? (solo() ? ids().slice(0, 1) : ids());
  const cells = createMemo(
    mapArray(ids, (id) => {
      const video = findVideo(id);
      return {
        video,
        playback: createPlayback(
          video.durationSeconds,
          Math.floor(video.durationSeconds * (video.watched ?? 0)),
          [],
        ),
      };
    }),
  );
  const playing = () => cells().some((cell) => cell.playback.playing());
  /** The video of each chat. Without a choice it follows the order on the stage. */
  const [chatVideos, setChatVideos] = createSignal<(string | undefined)[]>([]);
  const chatVideo = (index: number) => {
    const chosen = chatVideos()[index];
    return chosen && ids().includes(chosen) ? chosen : (ids()[index] ?? ids()[0]);
  };
  let stage: HTMLDivElement | undefined;

  function toggleSound(id: string) {
    if (loud().includes(id)) setChosenLoud(loud().filter((other) => other !== id));
    else setChosenLoud(solo() ? [id] : [...loud(), id]);
  }

  return (
    <Panel fixed>
      <div class={styles.page}>
        <div class={styles.toolbar} role="toolbar" aria-label="멀티뷰">
          <AddVideos />
          <LayoutPicker
            disabled={empty()}
            count={ids().length}
            current={layout()}
            onSelect={setLayoutIndex}
          />
          <SwapCells disabled={ids().length < 2} layout={layout()} />
          <Button
            variant="ghost"
            size="sm"
            icon="eraser"
            disabled={empty()}
            onClick={() => {
              setLibrary((draft) => void draft.multiview.splice(0));
              setLayoutIndex(0);
              setChosenLoud(undefined);
            }}
          >
            <Label>초기화</Label>
          </Button>
          <span class={styles.end}>
            <Button
              variant="ghost"
              size="sm"
              icon={playing() ? "pause" : "play"}
              disabled={empty()}
              onClick={() => {
                const on = !playing();
                for (const { playback } of cells())
                  if (playback.playing() !== on) playback.toggle();
              }}
            >
              <Label>{playing() ? "모두 일시정지" : "모두 재생"}</Label>
            </Button>
            <Button
              variant={solo() ? "secondary" : "ghost"}
              size="sm"
              icon="volume"
              aria-pressed={solo() ? "true" : "false"}
              onClick={() => {
                if (!solo()) setChosenLoud(loud().slice(0, 1));
                setSolo(!solo());
              }}
            >
              <Label>한 영상만 소리 켜기</Label>
            </Button>
            <Button
              variant="ghost"
              size="sm"
              icon="fullscreen"
              disabled={empty()}
              onClick={() => void stage?.requestFullscreen()}
            >
              <Label>전체 화면</Label>
            </Button>
          </span>
        </div>
        <div class={styles.stage} ref={(element) => (stage = element)}>
          <Show when={empty()}>
            <div class={styles.empty}>
              <Empty icon="multiview" title="넣은 영상이 없어요">
                위에서 영상을 추가하거나 영상 메뉴에서 넣을 수 있어요.
              </Empty>
            </div>
          </Show>
          <For each={cells()}>
            {(cell, index) => (
              <div class={styles.cell} style={place(layout().videos[index()])}>
                <section class={styles.card} aria-label={cell.video.title}>
                  <header class={styles.bar}>
                    <IconButton
                      icon={loud().includes(cell.video.id) ? "volume" : "muted"}
                      label={loud().includes(cell.video.id) ? "소리 끄기" : "소리 켜기"}
                      size="sm"
                      onClick={() => toggleSound(cell.video.id)}
                    />
                    <IconButton
                      icon="refresh"
                      label="새로고침"
                      size="sm"
                      onClick={() => cell.playback.seek(0)}
                    />
                    <IconButton
                      icon="close"
                      label="멀티뷰에서 빼기"
                      size="sm"
                      onClick={() => toggleMultiview(cell.video.id)}
                    />
                  </header>
                  <Screen
                    poster={cell.video.thumbnail}
                    title={cell.video.title}
                    playback={cell.playback}
                    muted={!loud().includes(cell.video.id)}
                    onToggleSound={() => toggleSound(cell.video.id)}
                  />
                </section>
              </div>
            )}
          </For>
          <Show when={!empty()}>
            <For each={layout().chats} keyed={false}>
              {(rect, index) => (
                <div class={styles.cell} style={place(rect())}>
                  <section class={styles.card} aria-label="채팅">
                    <header class={[styles.bar, styles.chatBar]}>
                      <Select
                        label="채팅을 볼 영상"
                        labelHidden
                        bare
                        value={chatVideo(index)}
                        options={cells().map(({ video }) => ({
                          value: video.id,
                          label: video.title,
                        }))}
                        onChange={(id) => {
                          const next = [...chatVideos()];
                          next[index] = id;
                          setChatVideos(next);
                        }}
                      />
                    </header>
                    <div class={styles.chat}>
                      <ChatMessages />
                    </div>
                  </section>
                </div>
              )}
            </For>
          </Show>
        </div>
      </div>
    </Panel>
  );
}

/** The text of a toolbar button. Only a screen reader gets it where it does not fit. */
function Label(props: { children: JSX.Element }) {
  return <span class={styles.label}>{props.children}</span>;
}

/** The parts of the player that a cell has room for. */
function Screen(props: {
  poster?: string;
  title: string;
  playback: Playback;
  muted: boolean;
  onToggleSound: () => void;
}) {
  const [volume, setVolume] = createSignal(100);
  const { playing, position, duration, toggle, seek } = props.playback;
  return (
    <div class={styles.screen} data-playing={playing() ? "" : undefined}>
      <Show when={props.poster}>{(poster) => <img src={poster()} alt="" draggable="false" />}</Show>
      {/* The play button does the same for the keyboard. */}
      <div class={styles.surface} onClick={toggle} />
      <div class={styles.controls}>
        <Slider
          kind="seek"
          label={`${props.title} 재생 위치`}
          value={position()}
          max={duration || 1}
          format={(value) => `${formatClock(value)} / ${formatClock(duration)}`}
          onChange={seek}
        />
        <div class={styles.row}>
          <IconButton
            icon={playing() ? "pause" : "play"}
            label={playing() ? "일시정지" : "재생"}
            shape="player"
            onClick={toggle}
          />
          <span class={styles.volume}>
            <IconButton
              icon={props.muted ? "muted" : "volume"}
              label={props.muted ? "음소거 해제" : "음소거"}
              shape="player"
              onClick={() => props.onToggleSound()}
            />
            <span class={styles.level}>
              <Slider
                kind="volume"
                label={`${props.title} 음량`}
                value={props.muted ? 0 : volume()}
                max={100}
                format={(value) => `${value}%`}
                onChange={(value) => {
                  if (props.muted) props.onToggleSound();
                  setVolume(value);
                }}
              />
            </span>
          </span>
          <span class={styles.time}>
            {formatClock(position())} / {formatClock(duration)}
          </span>
        </div>
      </div>
    </div>
  );
}

function AddVideos() {
  const [link, setLink] = createSignal("");
  const broadcasts = () => library.videos.filter((video) => video.broadcast?.state === "live");
  const valid = () => /^https?:\/\/(www\.youtube\.com|youtu\.be)\/\S+/.test(link().trim());

  function add() {
    if (!valid()) return;
    // The draft cannot open a link, so it takes the next video that is not on the stage.
    const next = library.videos.find(
      (video) => video.savedOn && video.kind === "live" && !library.multiview.includes(video.id),
    );
    if (next) toggleMultiview(next.id);
    else later();
    setLink("");
  }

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
      <h3 class={styles.head}>YouTube 링크</h3>
      <div class={styles.link}>
        <SearchField
          label="YouTube 링크"
          placeholder="https://www.youtube.com/watch?v=..."
          icon="youtube"
          value={link()}
          onInput={setLink}
          onSubmit={add}
        />
        <Button variant="primary" disabled={!valid()} onClick={add}>
          영상 추가
        </Button>
      </div>
      <h3 class={styles.head}>진행 중인 라이브</h3>
      <ul class={styles.broadcasts}>
        <For
          each={broadcasts()}
          fallback={<li class={styles.none}>지금 방송 중인 채널이 없어요.</li>}
        >
          {(video) => (
            <li>
              <button
                type="button"
                class={styles.broadcast}
                aria-pressed={library.multiview.includes(video.id) ? "true" : "false"}
                onClick={() => toggleMultiview(video.id)}
              >
                <Thumbnail
                  image={video.thumbnail}
                  status="live"
                  badge={library.multiview.includes(video.id) ? "추가함" : undefined}
                />
                <span class={styles.title}>{video.title}</span>
                <span class={styles.channel}>{findChannel(video.channelId).name}</span>
              </button>
            </li>
          )}
        </For>
      </ul>
    </Dialog>
  );
}

function LayoutPicker(props: {
  disabled: boolean;
  count: number;
  current: Layout;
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
        <For each={layoutsFor(Math.max(props.count, 1))}>
          {(layout, index) => (
            <button
              type="button"
              class={styles.layout}
              aria-pressed={layoutIndex() === index() ? "true" : "false"}
              onClick={() => {
                props.onSelect(index());
                setOpen(false);
              }}
            >
              <span class={styles.preview}>
                <For each={layout.videos}>{(rect) => <span style={place(rect)} />}</For>
                <For each={layout.chats}>{(rect) => <span data-chat="" style={place(rect)} />}</For>
              </span>
              {cellName(layout)}
            </button>
          )}
        </For>
      </div>
    </Popover>
  );
}

/** Two cells trade places by dragging one onto the other, or by pressing one after the other. */
function SwapCells(props: { disabled: boolean; layout: Layout }) {
  const [picked, setPicked] = createSignal<number>();

  function swap(from: number, to: number) {
    setPicked(undefined);
    if (from === to) return;
    setLibrary((draft) => {
      const { multiview } = draft;
      [multiview[from], multiview[to]] = [multiview[to], multiview[from]];
    });
  }

  return (
    <Dialog
      title="자리 바꾸기"
      description="칸을 끌어 옮기거나 두 칸을 차례로 눌러 자리를 바꿔 보세요."
      onOpenChange={() => setPicked(undefined)}
      trigger={(trigger) => (
        <Button {...trigger} variant="ghost" size="sm" icon="swap" disabled={props.disabled}>
          <Label>자리 바꾸기</Label>
        </Button>
      )}
    >
      <div class={[styles.preview, styles.swap]}>
        <For each={library.multiview}>
          {(id, index) => (
            <button
              type="button"
              draggable="true"
              style={place(props.layout.videos[index()])}
              aria-pressed={picked() === index() ? "true" : "false"}
              onClick={() => {
                const from = picked();
                if (from === undefined) setPicked(index());
                else swap(from, index());
              }}
              onDragStart={() => setPicked(index())}
              onDragOver={(event) => event.preventDefault()}
              onDrop={(event) => {
                event.preventDefault();
                swap(picked() ?? index(), index());
              }}
              onDragEnd={() => setPicked(undefined)}
            >
              <span>{findVideo(id).title}</span>
            </button>
          )}
        </For>
        <For each={props.layout.chats}>
          {(rect) => (
            <span data-chat="" style={place(rect)}>
              채팅
            </span>
          )}
        </For>
      </div>
    </Dialog>
  );
}
