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
import type { ItemId, RecordingStateDto, SummarySentence, VersionId } from "../desktop/bindings";
import { listen as startListening, trackEntries } from "../listen/entries";
import { recordingStatus } from "../live/describe";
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
import { StatusChip } from "../ui/components/status";
import { formatClock } from "../ui/format";
import { Panel } from "../ui/layout/panel";
import { SidePanel, SidePanelTab } from "../ui/layout/side-panel";
import { AHEAD, BEFORE, ChatTab, createChat, type ChatStart } from "./chat/chat-panel";
import { secondsAt } from "./chat/clock";
import { LiveChatTab, type LiveSpot } from "./chat/live-chat";
import { exportTo } from "./clips/export";
import { SongExportDialog, type Performance } from "./clips/song-export";
import { MultiviewMenuItem } from "./multiview/menu-item";
import { heardLength } from "./online/heard";
import { playbackOf } from "./playback";
import { Player, type Media, type PlayerControls } from "./player";
import {
  continueAt,
  afterRange,
  eligible,
  finish,
  playlist,
  skip,
  stuck,
  type Filter,
} from "./playlist/playlist";
import { PlaylistTab } from "./playlist/playlist-tab";
import { chatMap } from "./program";
import { createSetlists } from "./setlists/setlists";
import { ITEM_CLOCK, remoteClock, sameClock, type Clock } from "./setlists/source";
import type { PlayerSource } from "./source";
import { boundedRanges, type Range } from "./timeline/timeline";
import { createTalk } from "./timeline/talk";
import { TimelineTab } from "./timeline/timeline-tab";
import { tracksOf } from "./tracks";
import { createTranscript } from "./transcripts/transcripts";
import styles from "./player-screen.module.css";

type PanelTab = "chat" | "timeline" | "playlist" | "notes";

/** The panel tab last chosen, kept from one item to the next while the item has it. */
const [chosenTab, setChosenTab] = createSignal<PanelTab>();

/**
 * The watch page of one item, which plays its representative version, or a live item's bar of
 * broadcast time across its versions. While the item's broadcast is recorded it plays on YouTube
 * beside the chat collected so far, and turns into the saved item once the recording ends.
 */
export function PlayerScreen(props: {
  item: ItemId;
  /** The item's recording, while one is open or its outcome is still told. */
  capture?: RecordingStateDto;
  /**
   * Where playback starts in the item's clock, in place of where it was left, or in `version`'s
   * own seconds.
   */
  start?: number;
  /** Plays this version alone, as a moment `내 기록` opens where the item's bar lacks it. */
  version?: VersionId;
  /** Plays the online video even where the item has media, from `start` in its seconds. */
  online?: boolean;
  /**
   * Opens `타임라인` on the rows of this transcript source at `start`, which shows in place of the
   * person's choice for this visit without being saved, as a script search hit asks. `joined`
   * also reveals the next row, which holds the rest of the hit.
   */
  transcript?: { source: string; joined: boolean };
  /** Opens `타임라인` on `한눈에`, as Downloads asks for a finished summary. */
  overview?: boolean;
  /** Opens `메모`, as `내 기록` does for a note. */
  notes?: boolean;
  /** The turn of the Watch playlist this page plays, which only that turn's events move on. */
  queued?: number;
  source: PlayerSource;
  organizer: Organizer;
}) {
  /** Read once, and again when a recording ended. */
  const [playable, setPlayable] = createSignal(() =>
    props.source.playable(props.item).catch((error: unknown) => {
      // A queued occurrence the Archive no longer plays moves on, as a failed start does.
      if (props.queued !== undefined) skipFailed();
      throw error;
    }),
  );
  // Told to playback events and to the memo below, which both read it outside tracking.
  let playingLocal = false;
  /**
   * The page follows a broadcast while it is recorded, until the saved item takes over. A
   * recording that starts behind a saved version leaves it playing.
   */
  const [airing, setAiring] = createSignal(
    (before?: boolean): boolean =>
      before === true ||
      (props.capture?.state === "recording" &&
        props.start === undefined &&
        props.version === undefined &&
        !playingLocal),
  );
  /** The saved item took over, also from a route that asked for the online video. */
  const [handed, setHanded] = createSignal(false);
  /** Online where the item has no media or the route asks for it. */
  const playback = createMemo(() =>
    playbackOf({
      item: props.item,
      playable: playable(),
      source: props.source,
      online: (props.online ?? false) && !handed(),
      live: airing(),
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
  /** Another version that plays alone, in its own seconds, as the route or a citation asks. */
  const [alone, setAlone] = createSignal((): { version: VersionId; start: number } | undefined =>
    props.version === undefined ? undefined : { version: props.version, start: props.start ?? 0 },
  );
  /** The same, for playback events, which arrive outside any tracking scope. */
  let playingAlone = false;
  createEffect(
    () => alone() !== undefined,
    (now) => {
      playingAlone = now;
    },
  );
  /** Where the route starts the item itself. */
  const itemStart = () => (props.version === undefined ? props.start : undefined);
  /** Where the page's own playback starts again after a version played alone. */
  const [back, setBack] = createSignal<{ at: number; paused?: boolean }>();
  let controls: PlayerControls | undefined;
  const work = createItemWork({
    organizer: props.organizer,
    item: () => props.item,
    position,
  });
  // Saved at most every few seconds, the last position always, and when the page closes.
  let reported: number | undefined;
  let savedAt = Date.now();
  let pending: ReturnType<typeof setTimeout> | undefined;
  /** Where the last report put playback, for reads outside any tracking scope. */
  let at: number | undefined;
  /** When a seek last moved playback, after which reports may still come from before it. */
  let soughtAt = -Infinity;

  function save() {
    clearTimeout(pending);
    pending = undefined;
    if (reported === undefined) return;
    savedAt = Date.now();
    props.source.savePosition(props.item, reported).catch(() => undefined);
  }

  function moved(seconds: number, sought: boolean) {
    // A version played alone counts its own seconds, not the item's. A broadcast's say nothing
    // about where the recording has it.
    if (playingAlone || airing()) return;
    const before = at;
    at = seconds;
    setPosition(seconds);
    if (sought) soughtAt = performance.now();
    else if (before !== undefined) keepInRanges(before, seconds);
    // Where the item was left is a place on its own clock.
    if (!playingLocal) return;
    reported = seconds;
    const wait = savedAt + SAVE_EVERY_MS - Date.now();
    if (wait <= 0) save();
    else pending ??= setTimeout(save, wait);
  }

  onSettled(() => () => save());

  function seek(seconds: number, play?: boolean) {
    controls?.seek(seconds, play);
  }

  /** Seeks in the item's clock, returning from a version that plays alone. */
  function seekItem(seconds: number) {
    if (!playingAlone) return seek(seconds);
    setBack({ at: seconds });
    setAlone(undefined);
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
      setBack({ at: start });
      setAlone(undefined);
    } else if (shown?.version === version) {
      seek(start, true);
    } else {
      if (!shown) setBack({ at: position() });
      setAlone({ version, start });
    }
  }

  /** Reads the item and the version now, with the frame. Both may change before the PNG is ready. */
  function saveScreenshot(png: Promise<Blob>, seconds: number) {
    const moment = { item: props.item, version: alone()?.version ?? null, seconds };
    // Through the queue, so `내 기록` opened right after lists it.
    return props.organizer.enqueue(async () => {
      if (!(await props.source.saveScreenshot(moment, await png)))
        toast.error("스크린샷을 내 기록에 남기지 못했어요.");
    });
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

  /** The app plays the item, or a version of it alone. */
  const inApp = createMemo(() => seekable() || alone() !== undefined);
  /** What plays in the app is a saved file. A version alone always is, whatever the item plays as. */
  const playsFile = () => alone() !== undefined || local() !== null;
  // The webview would seek it to the wrong place. A playlist that reached it on its own moves on
  // instead of leaving the app.
  createEffect(
    () => inApp(),
    (plays) => {
      if (plays) return;
      if (props.queued !== undefined && !queue()?.picked) skipFailed();
      else props.source.open(props.item).catch((error) => setProblem(String(error)));
    },
  );

  const savedChat = createChat(() => ({
    item: props.item,
    version: local(),
    source: props.source.chat,
  }));
  const { chat } = savedChat;
  /** What the saved chat shows first, where the live chat was. */
  const [chatStart, setChatStart] = createSignal<ChatStart>();
  /** Neither the embed nor the signed-in window plays the broadcast. */
  const [unseen, setUnseen] = createSignal(false);
  let spot: (() => LiveSpot) | undefined;
  let disposed = false;
  onSettled(() => () => {
    disposed = true;
  });

  /** The recording ended, or waits for a broadcast that broke off, which keeps the page live. */
  const captured = createMemo(
    () => !["waiting", "recording", "finalizing"].includes(props.capture?.state ?? ""),
  );
  createEffect(
    () => airing() && captured(),
    (over) => {
      if (over) void handOver().catch(() => undefined);
    },
  );

  /**
   * Turns the page into the saved item, paused where the live chat had come to, since the picture
   * was there too. Without media that plays here the page stays as it is.
   */
  async function handOver() {
    const { item, source } = props;
    const found = await source.playable(item);
    const saved = playbackOf({ item, playable: found, source, online: false });
    if (saved?.on !== "item") return;
    const { version, media } = saved;
    const collected = await source.chat.open(item, version).catch(() => null);
    const left = spot?.();
    const around = left?.reading?.at ?? left?.at;
    const window =
      collected && around !== undefined
        ? await source.chat.window(item, around, BEFORE, AHEAD).catch(() => undefined)
        : undefined;
    // The person may have scrolled, or a new recording may have begun meanwhile.
    if (disposed || !captured()) return;
    const program = media.kind === "program" ? media.program : undefined;
    const end = program ? Math.max(program.length - 1, 0) : Infinity;
    const map = program ? chatMap(program) : (collected?.map ?? []);
    const seconds = Math.min(left?.at === undefined ? end : secondsAt(map, left.at), end);
    if (window?.total) setChatStart({ window, reading: spot?.().reading });
    if (collected && window?.total !== 0) savedChat.take(collected, version);
    // The tab last chosen elsewhere does not take over from the chat.
    if (tab() === "chat") setAsked("chat");
    if (Number.isFinite(seconds)) {
      at = seconds;
      setPosition(seconds);
      setBack({ at: seconds, paused: true });
      if (props.queued !== undefined) {
        opened = true;
        openedAt = seconds;
        setOpening({ at: seconds });
      }
    }
    setPlayable(found);
    setUnseen(false);
    setHanded(true);
    setAiring(false);
  }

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
    pick: () => props.transcript?.source,
  });
  const talk = createTalk({
    item: () => props.item,
    saved: () => local() !== null || playback()?.on === "outside",
    transcript,
    songs: () => setlists.view(),
    read: async (item) => {
      const found = await props.source.summary(item);
      if (seekable()) return found;
      const segments = found.segments.map((segment) => ({
        ...segment,
        sentences: segment.sentences.map((sentence) => ({ ...sentence, seek: null })),
      }));
      return { ...found, segments };
    },
  });

  function playCitation(sentence: SummarySentence) {
    const target = sentence.seek;
    if (target?.start != null) playAt(target.version, target.start);
  }
  /** The `singing` tag, which the setlist holds and Tags shows and sets. */
  const singing = createMemo((): Singing | undefined => {
    const found = setlists.view();
    return found && { on: found.singing, set: (on) => void setlists.setSinging(on) };
  });
  // On the page's own bar, which a version playing alone or a broadcast does not follow.
  const tracks = createMemo(() =>
    alone() || airing() ? [] : tracksOf(setlists.view()?.tracks ?? []),
  );
  /** The Watch playlist, while this page plays one of its occurrences. */
  const queue = createMemo(() => (props.queued === undefined ? undefined : playlist()));
  const filter = createMemo((): Filter => queue()?.filter ?? "all");
  /** This occurrence failed or has nothing the filter plays, and nothing else could play. */
  const blocked = createMemo(() => {
    const state = queue();
    return state?.turn === props.queued && state ? stuck(state) : undefined;
  });
  /** What the filter plays of the item. `undefined` for all of it, or while still unknown. */
  const ranges = createMemo((): Range[] | undefined => {
    const shown = filter();
    if (shown === "all") return undefined;
    if (setlists.unreadable()) return [];
    const found = setlists.view();
    return (
      found &&
      eligible(
        shown,
        tracksOf(found.tracks),
        boundedRanges(found.analyzed),
        boundedRanges(found.sung),
      )
    );
  });
  /** Where a queued play starts, once its filter's ranges are known. */
  const [opening, setOpening] = createSignal<{ at: number | undefined }>();
  /** The same, for the effect that sets it. */
  let opened = false;
  /** Where `open` started playback, until a report says where it is. */
  let openedAt: number | undefined;
  function open(at: number | undefined) {
    opened = true;
    openedAt = at;
    // Where playback left the page for a version alone, which this start replaces.
    setBack(undefined);
    setOpening({ at });
  }
  /** The ranges playback follows, set once it follows a filter, for playback events. */
  let followed: Range[] | "all" | undefined;
  /** The filter `followed` is for. */
  let following: Filter | undefined;

  function skipFailed() {
    const turn = props.queued;
    if (turn === undefined) return;
    setProblem("이 영상을 재생할 수 없어요.");
    if (skip(turn, "failed")) toast.error("재생하지 못해 건너뛰었어요.");
  }

  /** Leaving the filter's last range moves to the next occurrence, or stops after the last. */
  function moveOn(turn: number) {
    controls?.pause();
    finish(turn);
  }

  // Starts a queued play inside the filter's ranges, and follows a filter changed while it plays.
  createEffect(
    () => ({
      shown: filter(),
      found: ranges(),
      stopped: blocked() !== undefined,
      apart: alone() !== undefined || airing(),
      restart: queue()?.restart ?? false,
      resume: itemStart() ?? playable().resume ?? undefined,
    }),
    ({ shown, found, stopped, apart, restart, resume }) => {
      const turn = props.queued;
      if (turn === undefined || apart) return;
      if (stopped) {
        // Opens again where it was once a filter finds something to play.
        followed = following = undefined;
        opened = false;
        openedAt = undefined;
        setOpening(undefined);
        return;
      }
      if (shown === "all") {
        followed = following = shown;
        if (!opened) open(at ?? (restart ? 0 : resume));
        return;
      }
      if (!found) return;
      if (found.length === 0) {
        skip(turn, "empty");
        return;
      }
      const changed = following !== shown;
      followed = found;
      following = shown;
      const from = at ?? openedAt ?? (restart ? 0 : (resume ?? 0));
      if (!opened) {
        open(continueAt(found, from) ?? found[0].start);
        return;
      }
      // An edit that moves a range leaves playback where it is until it runs out.
      if (!changed) return;
      const next = continueAt(found, from);
      if (next === undefined) moveOn(turn);
      else if (next !== from) controls?.seek(next, true);
    },
  );

  /** Moves on where playback runs out of one of the filter's ranges. */
  function keepInRanges(before: number, now: number) {
    const turn = props.queued;
    if (turn === undefined || followed === undefined || followed === "all") return;
    const next = afterRange(followed, before, now, performance.now() - soughtAt < SETTLE_MS);
    if (next === "end") moveOn(turn);
    else if (next !== undefined) controls?.seek(next, true);
  }
  /** What the page plays now: a version alone, else the item as it plays. */
  const media = (): Media | undefined => {
    const shown = alone();
    if (shown) return { kind: "file", src: props.source.mediaUrl(props.item, shown.version) };
    if (airing()) {
      const found = playback();
      return found?.on === "remote" ? found.media : undefined;
    }
    // A queued play waits for where its filter starts it.
    if (props.queued !== undefined && (!opening() || blocked())) return undefined;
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
  /** The page counts the item's seconds, as summary times do, also where another player plays it. */
  const itemClock = () => clock().on === "item";
  const timelineShown = createMemo(
    () =>
      setlists.visible() ||
      tracks().length > 0 ||
      (setlists.view()?.analyzed.length ?? 0) > 0 ||
      transcript.visible() ||
      (talk.view()?.segments.length ?? 0) > 0 ||
      local() !== null,
  );
  const tabs = createMemo(() => [
    ...(airing() || chat() ? [{ value: "chat", label: "채팅" } as const] : []),
    ...(timelineShown() && !airing() ? [{ value: "timeline", label: "타임라인" } as const] : []),
    ...(queue() ? [{ value: "playlist", label: "재생목록" } as const] : []),
    { value: "notes", label: "메모" } as const,
  ]);
  /** Honor search, Downloads and `내 기록` links until the person picks a tab. */
  const [asked, setAsked] = createSignal((): PanelTab | undefined => {
    if (props.notes) return "notes";
    return props.overview || props.transcript !== undefined ? "timeline" : undefined;
  });
  const tab = createMemo(
    () =>
      tabs().find(({ value }) => value === asked())?.value ??
      tabs().find(({ value }) => value === chosenTab())?.value ??
      tabs()[0]?.value ??
      "notes",
  );
  function chooseTab(value: PanelTab) {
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
                <Show when={airing() && unseen()}>
                  <div class={styles.frame}>
                    <Empty
                      icon="youtube"
                      title="여기서는 영상을 볼 수 없어요"
                      action={
                        <Button
                          icon="youtube"
                          onClick={() => {
                            const video = playable().youtube;
                            if (video !== null)
                              void props.source.online
                                .browse(video)
                                .catch((error) => setProblem(String(error)));
                          }}
                        >
                          YouTube에서 열기
                        </Button>
                      }
                    >
                      녹화와 채팅 수집은 계속돼요.
                    </Empty>
                  </div>
                </Show>
                <Show
                  when={blocked() !== "empty" || airing()}
                  fallback={
                    <div class={styles.frame}>
                      <Empty icon="playlist" title="재생할 구간이 없어요">
                        재생목록에서 다른 구간이나 영상을 골라 보세요.
                      </Empty>
                    </div>
                  }
                >
                  <Show
                    when={inApp() && !(airing() && unseen())}
                    fallback={
                      <Show when={!problem() && !airing()}>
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
                      captions={airing() ? [] : transcript.captions()}
                      paused={!alone() && back()?.paused}
                      start={
                        alone()?.start ??
                        back()?.at ??
                        opening()?.at ??
                        itemStart() ??
                        playable().resume ??
                        undefined
                      }
                      gain={gain()}
                      tracks={tracks()}
                      onEnded={() => {
                        if (airing()) return;
                        if (props.queued !== undefined && !playingAlone) finish(props.queued);
                      }}
                      onError={() => {
                        if (airing()) return void setUnseen(true);
                        if (props.queued !== undefined && !playingAlone) return skipFailed();
                        setProblem(
                          playsFile()
                            ? "이 파일을 앱에서 재생할 수 없어요."
                            : "이 영상을 재생할 수 없어요.",
                        );
                      }}
                      onScreenshot={playable().video && playsFile() ? saveScreenshot : undefined}
                      onPosition={moved}
                      onLength={setDuration}
                      onPlaying={setPlaying}
                      onControls={(found) => {
                        controls = found;
                      }}
                    />
                  </Show>
                </Show>
                <div class={styles.details}>
                  <Show when={alone()}>
                    <div>
                      <Button size="sm" icon="reset" onClick={() => setAlone(undefined)}>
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
                      <Show when={seekable() && !airing() && tracks().length > 0}>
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
                      <Show when={!airing()}>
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
                      </Show>
                    </div>
                  </div>
                  <section class={styles.description} aria-label="설명">
                    <div class={styles.facts}>
                      <Show when={airing() && props.capture && recordingStatus(props.capture)}>
                        {(status) => <StatusChip status={status()} />}
                      </Show>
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
                  <Show when={airing()}>
                    <LiveChatTab
                      value="chat"
                      item={props.item}
                      source={props.source.chat.live}
                      onSpot={(found) => {
                        spot = found;
                      }}
                    />
                  </Show>
                  <Show when={!airing() && chat()}>
                    {(found) => (
                      <ChatTab
                        value="chat"
                        item={props.item}
                        map={chatClock() ?? found().map}
                        position={position()}
                        source={props.source.chat}
                        start={chatStart()}
                        onEmpty={savedChat.close}
                      />
                    )}
                  </Show>
                  <Show when={timelineShown() && !airing()}>
                    <TimelineTab
                      item={props.item}
                      setlists={setlists}
                      transcript={transcript}
                      talk={talk}
                      playback={{ position, duration, seek: seekItem }}
                      songs={{
                        tracks: tracks(),
                        playing: playing(),
                        onExtract: local()
                          ? (row, track) => setExtracting({ row, track })
                          : undefined,
                      }}
                      analyzed={alone() ? [] : (setlists.view()?.analyzed ?? [])}
                      itemClock={itemClock()}
                      saved={local() !== null}
                      reveal={
                        props.transcript && {
                          at: props.start,
                          joined: props.transcript.joined,
                        }
                      }
                      overview={props.overview ?? false}
                      onSearch={(text) =>
                        (location.hash = `library/songs/${encodeURIComponent(text)}`)
                      }
                      onCitation={playCitation}
                    />
                  </Show>
                  <Show when={queue()}>{(state) => <PlaylistTab state={state()} />}</Show>
                  <SidePanelTab value="notes" keepMounted>
                    <Show when={work.work()}>
                      <Notes
                        text={work.notes()}
                        position={airing() ? undefined : position()}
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
const SETTLE_MS = 1_000;
