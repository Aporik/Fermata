import { SingingMenuItem } from "../downloads/singing";
import { TranscriptMenuItem } from "../downloads/transcripts";
import {
  createEffect,
  createMemo,
  createSignal,
  Errored,
  Loading,
  onSettled,
  Show,
} from "solid-js";
import { toast } from "@ui-sdk/solid/toast";
import { formatPublished } from "../channels/date";
import type { Clip, ItemId, SummaryClaim, VersionId } from "../desktop/bindings";
import { listen as startListening, trackEntries } from "../listen/entries";
import { createItemWork, type ItemWork } from "../organize/item-work";
import { SaveToCollection } from "../organize/new-collection";
import { Notes } from "../organize/notes";
import type { Organizer } from "../organize/organizer";
import { RenameDialog } from "../organize/rename-dialog";
import { TagsButton, type Singing } from "../organize/tags-button";
import { Alert } from "../ui/components/alert";
import { Avatar } from "../ui/components/avatar";
import { Button, IconButton } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { Menu, MenuItem, MenuSeparator } from "../ui/components/menu";
import { formatClock } from "../ui/format";
import { Panel } from "../ui/layout/panel";
import { SidePanel, SidePanelTab } from "../ui/layout/side-panel";
import { ChatTab, createChat } from "./chat/chat-panel";
import { ClipList } from "./clips/clip-list";
import { exportTo } from "./clips/export";
import { SongExportDialog, type Performance } from "./clips/song-export";
import { MultiviewMenuItem } from "./multiview/menu-item";
import { heardLength } from "./online/heard";
import { playbackOf } from "./playback";
import { Player, type Media, type PlayerControls } from "./player";
import { chatMap } from "./program";
import { SetlistTab } from "./setlists/setlist-tab";
import { createSetlists } from "./setlists/setlists";
import { ITEM_CLOCK, remoteClock, sameClock, type Clock } from "./setlists/source";
import type { PlayerSource } from "./source";
import { createSummary } from "./summaries/summaries";
import { SummaryTab } from "./summaries/summary-tab";
import { tracksOf } from "./tracks";
import { Citation } from "./transcripts/citation";
import { TranscriptTab } from "./transcripts/transcript-tab";
import { createTranscript } from "./transcripts/transcripts";
import styles from "./player-screen.module.css";

type PanelTab = "chat" | "setlist" | "transcript" | "summary" | "clips" | "notes";

/** The panel tab last chosen, kept from one item to the next while the item has it. */
const [chosenTab, setChosenTab] = createSignal<PanelTab>();

/**
 * The watch page of one item, which plays its representative version, or a live item's bar of
 * broadcast time across its versions.
 */
export function PlayerScreen(props: {
  item: ItemId;
  /** Where playback starts in the item's clock, in place of where it was left. */
  start?: number;
  /** Plays the online video even where the item has media, from `start` in its seconds. */
  online?: boolean;
  /**
   * Opens the `스크립트` tab on this transcript source, which shows in place of the person's
   * choice for this visit without being saved, as a script search hit asks.
   */
  transcript?: string;
  summary?: boolean;
  source: PlayerSource;
  organizer: Organizer;
}) {
  const playable = createMemo(() => props.source.playable(props.item));
  /** Online where the item has no media or the route asks for it. */
  const playback = createMemo(() =>
    playbackOf({
      item: props.item,
      playable: playable(),
      source: props.source,
      online: props.online ?? false,
    }),
  );
  /**
   * The saved version that plays, which positions, chat, clips, screenshots, loudness, extraction
   * and multiview need. `null` online, which has none of them.
   */
  const local = createMemo(() => {
    const found = playback();
    return found?.on === "item" ? found.version : null;
  });
  /** The same, for playback events, which arrive outside any tracking scope. */
  let playingLocal = false;
  createEffect(
    () => local() !== null,
    (now) => {
      playingLocal = now;
    },
  );
  /** The app plays the item itself. */
  const seekable = createMemo(() => {
    const found = playback();
    return found !== undefined && found.on !== "outside";
  });
  const program = createMemo(() => {
    const found = playback();
    return found?.on === "item" && found.media.kind === "program" ? found.media.program : undefined;
  });
  const [problem, setProblem] = createSignal<string>();
  /** In the item's clock: seconds on a live item's bar, else the file's seconds. */
  const [position, setPosition] = createSignal(0);
  const chatClock = createMemo(() => {
    const live = program();
    return live ? chatMap(live) : undefined;
  });
  const [duration, setDuration] = createSignal(0);
  const [playing, setPlaying] = createSignal(false);
  /** The performance whose export is being set up. */
  const [extracting, setExtracting] = createSignal<Performance>();
  const [gain, setGain] = createSignal(1);
  /** Another version that plays alone, in its own seconds, where a clip lies outside the page's. */
  const [alone, setAlone] = createSignal<{ version: VersionId; start: number }>();
  /** The same, for playback events, which arrive outside any tracking scope. */
  let playingAlone = false;
  function showAlone(shown: { version: VersionId; start: number } | undefined) {
    playingAlone = shown !== undefined;
    setAlone(shown);
  }
  /** Where the page's own playback starts again after a version played alone. */
  const [back, setBack] = createSignal<number>();
  const [controls, setControls] = createSignal<PlayerControls>();
  const work = createItemWork({
    organizer: props.organizer,
    item: () => props.item,
    position,
  });
  // Saved at most every few seconds, the last position always, and when the page closes.
  let reported: number | undefined;
  let savedAt = Date.now();
  let pending: ReturnType<typeof setTimeout> | undefined;

  function save() {
    clearTimeout(pending);
    pending = undefined;
    if (reported === undefined) return;
    savedAt = Date.now();
    props.source.savePosition(props.item, reported).catch(() => undefined);
  }

  function moved(seconds: number) {
    // A version played alone counts its own seconds, not the item's.
    if (playingAlone) return;
    setPosition(seconds);
    // Where the item was left is a place on its own clock.
    if (!playingLocal) return;
    reported = seconds;
    const wait = savedAt + SAVE_EVERY_MS - Date.now();
    if (wait <= 0) save();
    else pending ??= setTimeout(save, wait);
  }

  onSettled(() => () => save());

  function seek(seconds: number, play?: boolean) {
    controls()?.seek(seconds, play);
  }

  /** Seeks in the item's clock, returning from a version that plays alone. */
  function seekItem(seconds: number) {
    if (!playingAlone) return seek(seconds);
    setBack(seconds);
    showAlone(undefined);
  }

  /** The version shown at `seconds`, which a clip marked there is made on. */
  function versionAt(seconds: number): VersionId | undefined {
    const version = local();
    if (alone() || version === null) return undefined;
    const piece = playable().program?.pieces.find(
      (found) => (found.start ?? 0) <= seconds && seconds < (found.end ?? 0),
    );
    return piece ? (piece.sound?.version ?? piece.version) : version;
  }

  /** Null names the item's bar. A particular version uses its own seconds, even on a live item. */
  function playAt(version: VersionId | null, start: number) {
    const shown = alone();
    if (version === null) {
      if (!shown) return seek(start, true);
      setBack(start);
      showAlone(undefined);
    } else if (shown?.version === version) {
      seek(start, true);
    } else {
      if (!shown) setBack(position());
      showAlone({ version, start });
    }
  }

  async function openClip(clip: Clip) {
    try {
      const place = await props.source.placeClip(props.item, clip.id);
      playAt(place.version, place.start ?? 0);
    } catch (error) {
      toast.error("클립을 열지 못했어요.", { description: String(error) });
    }
  }

  // The representative's loudness sets the whole item's, so a program keeps one level across its
  // files. Until it is measured the item plays as it is.
  createEffect(
    () => local(),
    (version) => {
      if (version === null) {
        setGain(1);
        return;
      }
      let current = true;
      void props.source
        .gain(props.item, version)
        .catch(() => null)
        .then((found) => {
          if (current) setGain(found ?? 1);
        });
      return () => {
        current = false;
      };
    },
  );

  // The webview would seek it to the wrong place.
  createEffect(
    () => seekable(),
    (inApp) => {
      if (!inApp) props.source.open(props.item).catch((error) => setProblem(String(error)));
    },
  );

  const { chat, close: closeChat } = createChat(() => ({
    item: props.item,
    version: local(),
    source: props.source.chat,
  }));
  /** The clock setlists place on, with the length an online player reported before. */
  const clock = createMemo(
    (): Clock => {
      const found = playback();
      if (found?.on !== "remote") return ITEM_CLOCK;
      return remoteClock(duration() || heardLength(found.media.online.video));
    },
    { equals: sameClock },
  );
  const setlists = createSetlists({
    item: () => props.item,
    source: props.source.setlists,
    clock,
  });
  const transcript = createTranscript({
    alone: () => alone()?.version ?? null,
    hasMedia: () => playable().version !== null,
    item: () => props.item,
    source: props.source.transcripts,
    clock,
    saved: () => local() !== null,
    pick: () => props.transcript,
  });
  const summary = createSummary({
    saved: () => local() !== null || playback()?.on === "outside",
    transcript,
    read: async () => {
      const found = await props.source.summary(props.item);
      return seekable()
        ? found
        : { ...found, claims: found.claims.map((claim) => ({ ...claim, seek: null })) };
    },
  });
  const [citation, setCitation] = createSignal<{ claim: SummaryClaim; stale: boolean }>();

  function playCitation(claim: SummaryClaim) {
    const target = claim.seek;
    if (target?.start != null) playAt(target.version, target.start);
  }
  /** The citation shown, while the page plays the saved item it belongs to. */
  const opened = () => (summary.visible() ? citation() : undefined);
  /** The `singing` tag, which the setlist holds and Tags shows and sets. */
  const singing = createMemo((): Singing | undefined => {
    const found = setlists.view();
    return found && { on: found.singing, set: (on) => void setlists.setSinging(on) };
  });
  // On the page's own bar, which a version playing alone does not follow.
  const tracks = createMemo(() => (alone() ? [] : tracksOf(setlists.view()?.tracks ?? [])));
  const clips = () => work.work()?.clips ?? [];
  /** What the page plays now: a version alone, else the item as it plays. */
  const media = (): Media | undefined => {
    const shown = alone();
    if (shown) return { kind: "file", src: props.source.mediaUrl(props.item, shown.version) };
    const found = playback();
    return found?.on === "outside" ? undefined : found?.media;
  };

  /** Plays the item's songs in song mode, from the one that plays or comes next. */
  function listen() {
    const found = playable();
    const all = tracks();
    const at = position();
    const stream = {
      item: props.item,
      title: found.title,
      channel: found.channel?.name ?? null,
      online: local() === null,
    };
    startListening(
      trackEntries(stream, all, setlists.view()?.rows ?? []),
      Math.max(
        all.findIndex((track) => at < track.end),
        0,
      ),
    );
  }
  const tabs = createMemo(() => [
    ...(chat() ? [{ value: "chat", label: "채팅" } as const] : []),
    ...(setlists.visible() ? [{ value: "setlist", label: "세트리스트" } as const] : []),
    ...(transcript.visible() || opened()
      ? [{ value: "transcript", label: "스크립트" } as const]
      : []),
    ...(summary.visible() ? [{ value: "summary", label: "요약" } as const] : []),
    ...(local() === null ? [] : [{ value: "clips", label: "클립" } as const]),
    { value: "notes", label: "메모" } as const,
  ]);
  /** Honor search and Downloads links until the person picks a tab. */
  const [asked, setAsked] = createSignal(() =>
    props.summary ? "summary" : props.transcript !== undefined ? "transcript" : undefined,
  );
  const tab = createMemo(
    () =>
      tabs().find(({ value }) => value === asked())?.value ??
      tabs().find(({ value }) => value === chosenTab())?.value ??
      (chat() ? "chat" : setlists.visible() ? "setlist" : "notes"),
  );
  function chooseTab(value: PanelTab) {
    // Swapping the transcript's panel while it leaves would leave it stuck on screen, so a
    // citation lasts until the person comes back to `스크립트`.
    if ((value === "transcript") === transcript.visible()) setCitation(undefined);
    setAsked(undefined);
    setChosenTab(value);
  }

  return (
    <Panel fixed>
      <div class={styles.watch}>
        <Errored fallback={(error) => <Alert tone="danger" title={String(error())} />}>
          <Loading
            fallback={
              <div class={styles.layout} role="status" aria-label="불러오는 중">
                <div class={[styles.main, styles.skeleton]}>
                  <div class={styles.frame} />
                  <span />
                  <span />
                </div>
                <div class={styles.side}>
                  <div class={styles.placeholder} />
                </div>
              </div>
            }
          >
            <div class={styles.layout}>
              <div class={styles.main}>
                <Show when={problem()}>{(text) => <Alert tone="danger" title={text()} />}</Show>
                <Show
                  when={seekable()}
                  fallback={
                    <Show when={!problem()}>
                      <div class={styles.frame}>
                        <Empty icon="play" title="기본 플레이어에서 열었어요">
                          이 파일은 시간 정보가 어긋나 앱에서 정확히 이동할 수 없어요.
                        </Empty>
                      </div>
                    </Show>
                  }
                >
                  <Player
                    media={media()}
                    captions={transcript.captions()}
                    start={
                      alone()?.start ?? back() ?? props.start ?? playable().resume ?? undefined
                    }
                    gain={gain()}
                    tracks={tracks()}
                    onError={() =>
                      setProblem(
                        local() === null
                          ? "이 영상을 재생할 수 없어요."
                          : "이 파일을 앱에서 재생할 수 없어요.",
                      )
                    }
                    onScreenshot={
                      playable().video && local() !== null
                        ? (png, seconds) => props.source.saveScreenshot(props.item, seconds, png)
                        : undefined
                    }
                    onPosition={moved}
                    onLength={setDuration}
                    onPlaying={setPlaying}
                    onControls={setControls}
                  />
                </Show>
                <div class={styles.details}>
                  <Show when={alone()}>
                    <div>
                      <Button size="sm" icon="reset" onClick={() => showAlone(undefined)}>
                        원래 영상으로
                      </Button>
                    </div>
                  </Show>
                  <h1 class={styles.title}>{playable().title}</h1>
                  <div class={styles.row}>
                    <Show when={playable().channel} fallback={<span class={styles.channel} />}>
                      {(channel) => (
                        <a class={styles.channel} href={`#channel/${channel().id}`}>
                          <Avatar name={channel().name} size="md" />
                          <span>{channel().name}</span>
                        </a>
                      )}
                    </Show>
                    <div class={styles.tools} role="toolbar" aria-label="영상 도구">
                      <Show when={seekable() && tracks().length > 0}>
                        <IconButton icon="music" label="노래 모드" shape="tool" onClick={listen} />
                      </Show>
                      <Show when={local() !== null}>
                        <ClipButton work={work} version={versionAt(position())} />
                      </Show>
                      <IconButton
                        icon={props.organizer.isFavorite(props.item) ? "favorited" : "favorite"}
                        label={
                          props.organizer.isFavorite(props.item)
                            ? "즐겨찾기에서 빼기"
                            : "즐겨찾기에 추가"
                        }
                        shape="tool"
                        onClick={() =>
                          props.organizer.setFavorite(
                            props.item,
                            !props.organizer.isFavorite(props.item),
                          )
                        }
                      />
                      <SaveToCollection organizer={props.organizer} item={props.item} />
                      <Menu
                        align="end"
                        trigger={(trigger) => (
                          <IconButton {...trigger} icon="more" label="영상 메뉴" shape="tool" />
                        )}
                      >
                        <Show when={local()}>
                          <MultiviewMenuItem item={props.item} title={playable().title} />
                        </Show>
                        <SingingMenuItem
                          item={props.item}
                          title={playable().title}
                          version={alone()?.version ?? versionAt(position()) ?? null}
                        />
                        <Show when={local()}>
                          <TranscriptMenuItem item={props.item} />
                        </Show>
                        <Show when={local()}>
                          <MenuSeparator />
                          <MenuItem
                            icon="play"
                            onSelect={() =>
                              void props.source
                                .open(props.item)
                                .catch((error) => setProblem(String(error)))
                            }
                          >
                            기본 플레이어로 열기
                          </MenuItem>
                        </Show>
                      </Menu>
                    </div>
                  </div>
                  <section class={styles.description} aria-label="설명">
                    <div class={styles.facts}>
                      <Show when={playable().published}>
                        {(published) => <span>{formatPublished(published()).label}</span>}
                      </Show>
                      <Show when={work.work()}>
                        {(found) => (
                          <TagsButton
                            tags={found().tags}
                            singing={singing()}
                            known={() => props.organizer.source().tags()}
                            onChange={work.setTags}
                          />
                        )}
                      </Show>
                    </div>
                    <Show when={playable().description}>
                      {(text) => <p class={styles.text}>{text()}</p>}
                    </Show>
                  </section>
                </div>
              </div>
              <div class={styles.side}>
                <SidePanel
                  label="보조 패널"
                  tabs={tabs()}
                  value={tab()}
                  onChange={(value) => {
                    const found = tabs().find((option) => option.value === value);
                    if (found) chooseTab(found.value);
                  }}
                >
                  <Show when={chat()}>
                    {(found) => (
                      <ChatTab
                        value="chat"
                        item={props.item}
                        map={chatClock() ?? found().map}
                        position={position()}
                        source={props.source.chat}
                        onEmpty={closeChat}
                      />
                    )}
                  </Show>
                  <Show when={setlists.visible()}>
                    <SidePanelTab value="setlist">
                      <SetlistTab
                        setlists={setlists}
                        playback={{ position, duration, seek: seekItem }}
                        songs={{
                          tracks: tracks(),
                          playing: playing(),
                          onExtract: local()
                            ? (row, track) => setExtracting({ row, track })
                            : undefined,
                        }}
                        onSearch={(text) =>
                          (location.hash = `library/songs/${encodeURIComponent(text)}`)
                        }
                      />
                    </SidePanelTab>
                  </Show>
                  <Show
                    when={opened()}
                    fallback={
                      <Show when={transcript.visible()}>
                        <TranscriptTab
                          value="transcript"
                          item={props.item}
                          transcript={transcript}
                          playback={{ position, duration, seek: seekItem }}
                          playing={playing()}
                          saved={local() !== null}
                        />
                      </Show>
                    }
                  >
                    {(shown) => (
                      <Citation
                        claim={shown().claim}
                        stale={shown().stale}
                        onPlay={() => playCitation(shown().claim)}
                        onClose={() => chooseTab(transcript.visible() ? "transcript" : "summary")}
                        hasTranscript={transcript.visible()}
                      />
                    )}
                  </Show>
                  <Show when={summary.visible() && summary.view()}>
                    {(view) => (
                      <SummaryTab
                        item={props.item}
                        view={view()}
                        reload={summary.reload}
                        onOpen={(claim) => {
                          chooseTab("transcript");
                          setCitation({ claim, stale: view().stale });
                          playCitation(claim);
                        }}
                      />
                    )}
                  </Show>
                  <Show when={local() !== null}>
                    <SidePanelTab value="clips">
                      <Show
                        when={clips().length > 0}
                        fallback={
                          <Empty icon="clip" title="클립이 없어요">
                            가위 버튼으로 시작과 끝을 표시해요.
                          </Empty>
                        }
                      >
                        <ClipList
                          clips={clips()}
                          video={playable().video}
                          onOpen={(clip) => void openClip(clip)}
                          onRename={work.setRenaming}
                          onExport={(clip, mode) =>
                            void exportTo({
                              source: props.source,
                              item: props.item,
                              target: { kind: "clip", id: clip.id },
                              name: clip.name,
                              mode,
                            })
                          }
                          onDelete={(clip) => void work.remove(clip)}
                        />
                      </Show>
                    </SidePanelTab>
                  </Show>
                  <SidePanelTab value="notes" keepMounted>
                    <Show when={work.work()}>
                      <Notes
                        text={work.notes()}
                        position={position()}
                        onChange={work.writeNotes}
                        onDone={work.saveNotes}
                        onSeek={seekItem}
                        onReveal={() => chooseTab("notes")}
                      />
                    </Show>
                  </SidePanelTab>
                </SidePanel>
              </div>
            </div>
            <SongExportDialog
              song={extracting()}
              duration={duration() > 0 ? duration() : Infinity}
              position={position}
              video={playable().video}
              onClose={() => setExtracting(undefined)}
              onExport={(range, mode) =>
                void exportTo({
                  source: props.source,
                  item: props.item,
                  target: { kind: "song", id: crypto.randomUUID(), ...range },
                  name: range.title,
                  mode,
                })
              }
            />
          </Loading>
        </Errored>
      </div>
      <RenameDialog
        label="클립 이름"
        name={work.renaming()?.name}
        onClose={() => work.setRenaming(undefined)}
        onSave={(name) => {
          const clip = work.renaming();
          if (clip) work.rename(clip, name);
        }}
      />
    </Panel>
  );
}

/** Marks a clip's start, then its end, on the version that plays now. */
function ClipButton(props: { work: ItemWork; version: VersionId | undefined }) {
  return (
    <IconButton
      icon="clip"
      label={
        props.work.marking()
          ? `클립 끝 표시 · ${formatClock(props.work.marking()?.start ?? 0)}부터`
          : "클립 시작 표시"
      }
      shape="tool"
      active={props.work.marking() !== undefined}
      disabled={props.version === undefined || !props.work.work()}
      onClick={() => {
        if (props.version) props.work.mark(props.version);
      }}
    />
  );
}

/** Seconds between saves of where playback is. */
const SAVE_EVERY_MS = 5_000;
