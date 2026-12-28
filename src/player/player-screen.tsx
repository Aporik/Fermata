import { ChannelAvatar } from "../channels/channel-avatar";
import {
  createEffect,
  createMemo,
  createSignal,
  Errored,
  For,
  Match,
  onSettled,
  Show,
  Switch,
  untrack,
  useContext,
} from "solid-js";
import { toast } from "@ui-sdk/solid/toast";
import type {
  EarlierDetails,
  ChatWindow,
  ItemId,
  KoreanMessage,
  Playable,
  RecordingStateDto,
  SummarySentence,
  VersionId,
} from "../desktop/bindings";
import { listen as startListening, trackEntries } from "../listen/entries";
import type { Step } from "../downloads/step";
import { isOpen } from "../live/describe";
import { searchHref } from "../library/search";
import { createItemWork, type ItemWork } from "../organize/item-work";
import { SaveToCollection } from "../organize/new-collection";
import { Notes } from "../organize/notes";
import type { Organizer } from "../organize/organizer";
import { RenameDialog } from "../organize/rename-dialog";
import { TagsButton, type Singing } from "../organize/tags-button";
import { Alert } from "../ui/components/alert";
import { Button, IconButton } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import { Failed } from "../ui/components/failed";
import { Menu } from "../ui/components/menu";
import { StatusChip } from "../ui/components/status";
import { formatClock } from "../ui/format";
import { Panel } from "../ui/layout/panel";
import { SidePanel, SidePanelTab } from "../ui/layout/side-panel";
import { HiddenMark, PublishedDate } from "../videos/published-date";
import { playableVideo, Videos } from "../videos/video-actions";
import { CopyLinkButton, VideoMenuItems } from "../videos/video-menu";
import { shares } from "./activity";
import { ChatSkeleton } from "./chat/chat-view";
import { createItemChat, ItemChatTab } from "./chat/item-chat";
import { soon } from "./chat/korean";
import { createChatPictures, PictureUrlsContext } from "./chat/pictures";
import { exportTo } from "./clips/export";
import { SongExportDialog, type Performance } from "./clips/song-export";
import { Collaborators } from "./collaborators";
import { EarlierDetailsDialog, EarlierDetailsItem } from "./earlier-details";
import { createGain } from "./gain";
import type { PictureSize } from "./engine";
import { glows, setGlows } from "./glow";
import { LinkedText } from "./linked-text";
import { handOver } from "./hand-over";
import { heardLength } from "./online/heard";
import { createPlayable } from "./playable";
import { playbackOf } from "./playback";
import { isKorean, TranslationContext } from "./translation/translation";
import { Player, type Media, type PlayerControls } from "./player";
import { autoplay, setAutoplay } from "./playlist/autoplay";
import {
  arrange,
  finish,
  listed,
  neighbor,
  playlist,
  recheck,
  skip,
  skipIfOther,
  stuck,
  switchTo,
} from "./playlist/playlist";
import { PlaylistTab } from "./playlist/playlist-tab";
import { barSeconds, chatMap } from "./program";
import { createSetlists } from "./setlists/setlists";
import { ITEM_CLOCK, remoteClock, sameClock, type Clock } from "./setlists/source";
import type { BarSongs } from "./setlists/song-line";
import type { PlayerSource } from "./source";
import { PlaysOutside, Refused } from "./stage-notices";
import { createTalk } from "./timeline/talk";
import { TimelineTab } from "./timeline/timeline-tab";
import { tracksOf } from "./tracks";
import { createTranscript } from "./transcripts/transcripts";
import {
  createWatchFrame,
  WatchDetails,
  WatchLayout,
  WatchMore,
  WatchStage,
  WatchVisit,
} from "./watch-layout";
import styles from "./player-screen.module.css";

type PanelTab = "chat" | "timeline" | "playlist" | "notes";
type PanelTabs = { value: PanelTab; label: string }[];
/** The panel's value while its tabs are not known yet. */
const UNSETTLED = "unsettled";

/** Parts of the seek bar that chat is counted in. */
const ACTIVITY_PARTS = 160;

/**
 * The person's panel tab on the latest page, with the item and list `run` it was picked in. The same
 * item again in that run keeps it, as repeat does, and another item keeps only `재생목록`.
 * `tabs` are what the panel had, once settled.
 */
let lastPick:
  | { run: number; item: ItemId; tab: PanelTab | undefined; tabs?: PanelTabs }
  | undefined;

interface Props {
  item: ItemId;
  /** The item's recording, while one is open or its outcome is still told. */
  capture?: RecordingStateDto;
  /** What saving the item does now, as its card shows it. */
  step?: Step;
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
  /** Opens `타임라인` on `요약`, as Downloads asks for a finished summary. */
  overview?: boolean;
  /** Opens `메모`, as `내 기록` does for a note. */
  notes?: boolean;
  /** The turn of the Watch playlist this page plays, which only that turn's events move on. */
  turn: number;
  /** Changes whenever the item's details may have. */
  changes: number;
  source: PlayerSource;
  organizer: Organizer;
}

/**
 * The watch page of one item, which plays its representative version, or a live item's bar of
 * broadcast time across its versions. While the item's broadcast is recorded it plays on YouTube
 * beside the chat collected so far, and turns into the saved item once the recording ends.
 */
export function PlayerScreen(props: Props) {
  const { deletion } = useContext(Videos);
  /** The page could not read its item, and shows only why. */
  let unread = false;
  /** A restore from the trash starts such a page again, as opening it again would. */
  const [reads, setReads] = createSignal(1);
  createEffect(deletion.changed, (changed) => {
    if (!unread || !changed?.has(props.item)) return;
    unread = false;
    setReads((count) => count + 1);
  });
  return <For each={[reads()]}>{() => <Watch {...props} onUnread={() => (unread = true)} />}</For>;
}

function Watch(props: Props & { onUnread: () => void }) {
  const { playable, reread, latest, readAgain, keep, play } = createPlayable({
    read: () => props.source.playable(props.item),
    changes: () => props.changes,
    onUnread: () => {
      props.onUnread();
      // An occurrence the Archive no longer plays moves on, as a failed start does.
      skipFailed();
    },
  });
  /** The save or promotion that runs for the item. */
  const saving = createMemo(() => {
    const from = props.step?.from;
    return from === "save" || from === "promotion" ? from : undefined;
  });
  createEffect(saving, (now, before) => {
    if (before === undefined || now !== undefined) return;
    readAgain();
  });
  const { deletion } = useContext(Videos);
  // A deletion of what plays goes on online, and its undo comes back to the file.
  /** The file is gone and nothing plays online in its place. */
  let gone = false;
  createEffect(deletion.changed, (changed) => {
    if (!changed?.has(props.item)) return;
    let current = true;
    props.source.playable(props.item).then(
      (found) => {
        if (!current) return;
        keep(found);
        const saved = found.version !== null;
        if (saved === (untrack(playable).version !== null) && !gone) return;
        gone = false;
        const at = saved ? barSeconds(found, untrack(position)) : untrack(position);
        recheck(props.turn);
        setBack({ at, paused: untrack(paused) });
        setProblem(undefined);
        setAlone(undefined);
        play(found);
      },
      (error: unknown) => {
        if (!current) return;
        gone = true;
        setProblem({ title: "이 영상을 재생할 수 없어요", error });
      },
    );
    return () => {
      current = false;
    };
  });
  /** The same as `local() !== null`, for reads outside any tracking scope. */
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
   * The saved version that plays, which positions, saved chat, clips, loudness, extraction and multiview
   * need. `null` online, which has none of them.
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
  /** What the page says in place of a player, or a request that failed. */
  const [problem, setProblem] = createSignal<{ title: string; error?: unknown }>();
  const fail = (error: unknown) => setProblem({ title: "요청을 처리하지 못했어요", error });
  /** The YouTube video the embed refused. */
  const [refused, setRefused] = createSignal<string>();
  // The broadcast is something new to play, so what stopped the online video no longer counts.
  createEffect(airing, (now) => {
    if (!now) return;
    recheck(props.turn);
    setProblem(undefined);
    setRefused(undefined);
  });
  const [picture, setPicture] = createSignal<PictureSize>();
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
  const [earlier, setEarlier] = createSignal<EarlierDetails[]>();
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
  /** The Watch playlist, while it plays this page's turn. */
  const queue = createMemo(() => {
    const found = playlist();
    return found?.turn === props.turn ? found : undefined;
  });
  /** This occurrence failed, and nothing else in the list could play. */
  const blocked = createMemo(() => {
    const found = queue();
    return found !== undefined && stuck(found);
  });
  /** Other media goes on paused, unless what played stopped because it failed. */
  const paused = () => !playing() && !blocked() && !isRefused();
  /** Where the item starts when the page opens, which nothing changes later. */
  const opening = createMemo((before?: { at: number | undefined }) => {
    if (before) return before;
    if (queue()?.restart) return { at: 0 };
    const start = props.version === undefined ? props.start : undefined;
    return { at: start ?? playable().resume ?? undefined };
  });
  /** Where the page's own playback starts again, after a version alone or a broadcast. */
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

  function save() {
    clearTimeout(pending);
    pending = undefined;
    if (reported === undefined) return;
    savedAt = Date.now();
    props.source.savePosition(props.item, reported).catch(() => undefined);
  }

  function moved(seconds: number) {
    // A version played alone counts its own seconds, not the item's. A broadcast's say nothing
    // about where the recording has it.
    if (playingAlone || airing()) return;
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
    controls?.seek(seconds, play);
  }

  /** Seeks in the item's clock, returning from a version that plays alone. */
  function seekItem(seconds: number) {
    if (!playingAlone) return seek(seconds);
    leaveAlone(seconds);
  }

  /** Goes back from a version that plays alone to the item at `seconds`. */
  function leaveAlone(seconds: number) {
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
      leaveAlone(start);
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
  const gain = createGain(
    () => props.source,
    () => {
      const version = local();
      return version === null ? undefined : { item: props.item, version };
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
      if (!queue()?.picked) skipFailed();
      else props.source.open(props.item).catch(fail);
    },
  );

  const { stills, glow } = useContext(WatchVisit);
  const translation = useContext(TranslationContext);
  const chat = createItemChat({
    item: () => props.item,
    source: () => props.source.chat,
    version: local,
    airing,
    remote: () => playback()?.on === "remote" && playable().broadcast && !airing() && !alone(),
    visible: () => frame.open(),
  });
  const pictures = createChatPictures(() => ({
    item: props.item,
    source: props.source.chat.pictures,
  }));
  let disposed = false;
  onSettled(() => () => {
    disposed = true;
  });

  /** The recording ended, or waits for a broadcast that broke off, which keeps the page live. */
  const captured = createMemo(() => !isOpen(props.capture));
  createEffect(
    () => airing() && captured(),
    (over) => {
      if (over) void takeOver().catch(() => undefined);
    },
  );

  /** What a Korean mode shows of the saved chat from the start. */
  function koreanOf({ index, from, to }: ChatWindow): Promise<KoreanMessage[]> | undefined {
    if (!isKorean(translation.chatMode())) return undefined;
    return soon(translation.source().chat(props.item, index, from, to));
  }

  /** The saved item that could take over from the online video, once a save brought it. */
  const arrived = createMemo(() => {
    const found = reread();
    return found?.version && found.seekable && playable().version === null && !airing()
      ? found
      : undefined;
  });

  /** Goes on in the saved item from where the online video is. */
  function playSaved(saved: Playable) {
    const seconds = barSeconds(saved, position());
    recheck(props.turn);
    setBack({ at: seconds, paused: paused() });
    setProblem(undefined);
    play(saved);
    setHanded(true);
  }

  /** Turns the page into the saved item. Without media that plays here it stays as it is. */
  async function takeOver() {
    const saved = await handOver(props.item, props.source, chat.spot);
    const start = saved?.start;
    const korean = start && (await koreanOf(start.window));
    // A new recording may have begun meanwhile.
    if (!saved || disposed || !captured()) return;
    const { seconds } = saved;
    chat.take(saved.chat, saved.version, start && { ...start, korean });
    setPosition(seconds);
    setBack({ at: seconds, paused: true });
    setProblem(undefined);
    recheck(props.turn);
    play(saved.playable);
    setHanded(true);
    setAiring(false);
  }

  /** How much chat each part of the bar has. */
  const [activity, setActivity] = createSignal<number[]>();
  createEffect(
    () => {
      const found = chat.saved.chat();
      const length = Math.round(duration() * 1000);
      if (!found || airing() || alone() || length <= 0) return undefined;
      return { item: props.item, map: chatClock() ?? found.map, length };
    },
    (bar) => {
      setActivity(undefined);
      if (!bar) return;
      let current = true;
      // Without it the bar stays plain.
      props.source.chat.activity(bar.item, bar.map, bar.length, ACTIVITY_PARTS).then(
        (counts) => {
          if (current) setActivity(shares(counts));
        },
        () => undefined,
      );
      return () => {
        current = false;
      };
    },
  );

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
  /** The list the video plays in, which the page shows and goes through. */
  const shownList = createMemo(() => {
    const state = queue();
    return state && listed(state) ? state : undefined;
  });
  const videos = createMemo(() => {
    const state = shownList();
    if (!state) return undefined;
    const to = (step: -1 | 1) => {
      const at = neighbor(state, step);
      return at === undefined ? undefined : () => switchTo(at);
    };
    return { previous: to(-1), next: to(1) };
  });
  createEffect(
    () => {
      const own = queue()?.own;
      const items = own && props.organizer.find(own.id)?.items;
      return items && [...items];
    },
    (items) => {
      if (items) arrange(items);
    },
  );
  /**
   * Moves on in a list. Reads no memo, since one read while Solid holds this page off screen throws
   * `NotReadyError`, and the item would then count as loading for good.
   */
  function skipFailed(message = "이 영상을 재생할 수 없어요.") {
    setProblem({ title: message });
    skipOn();
  }

  /** Returns whether the list plays another video now. */
  function skipOn(move = skip) {
    const moved = move(props.turn);
    if (moved) toast.error("재생하지 못해 건너뛰었어요.");
    return moved;
  }

  /** The YouTube video the page plays, also once a list is stuck on it. */
  const onlineVideo = () => {
    const found = playback();
    return !alone() && found?.on === "remote" ? found.media.online.video : undefined;
  };
  /** The embed refused what the page would play. */
  const isRefused = createMemo(() => refused() !== undefined && onlineVideo() === refused());

  /** What the page plays now: a version alone, else the item as it plays. */
  const media = (): Media | undefined => {
    const shown = alone();
    if (shown) return { kind: "file", src: props.source.mediaUrl(props.item, shown.version) };
    if (airing()) {
      const found = playback();
      return found?.on === "remote" ? found.media : undefined;
    }
    if (blocked()) return undefined;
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
  const tabs = createMemo((): PanelTabs => [
    ...(chat.exists() ? [{ value: "chat", label: "채팅" } as const] : []),
    ...(timelineShown() && !airing() ? [{ value: "timeline", label: "타임라인" } as const] : []),
    ...(shownList() ? [{ value: "playlist", label: "재생목록" } as const] : []),
    { value: "notes", label: "메모" } as const,
  ]);
  /**
   * Every tab the item starts with is known, so none comes later and moves the others. A list read
   * again keeps them.
   */
  const settled = createMemo(
    (before?: boolean): boolean =>
      before === true ||
      airing() ||
      (chat.saved.looked() &&
        (timelineShown() ||
          ((setlists.view() !== undefined || setlists.unreadable()) &&
            transcript.view() !== undefined))),
  );
  /** Honor search, Downloads and `내 기록` links until the person picks a tab. */
  const [asked, setAsked] = createSignal((): PanelTab | undefined => {
    if (props.notes) return "notes";
    return props.overview || props.transcript !== undefined ? "timeline" : undefined;
  });
  /** Keeps the person's pick where the next page reads it. */
  function keepPick(tab: PanelTab | undefined) {
    const list = untrack(queue);
    const tabs = lastPick?.run === list?.run ? lastPick?.tabs : undefined;
    lastPick = list && { run: list.run, item: props.item, tab, tabs };
  }
  /** The tab the person picked, here or as `lastPick` hands on. */
  const [chosenTab, setChosenTab] = createSignal(
    untrack((): PanelTab | undefined => {
      const list = queue();
      if (!lastPick || lastPick.run !== list?.run) return undefined;
      if (lastPick.item === props.item) return lastPick.tab;
      return lastPick.tab === "playlist" ? "playlist" : undefined;
    }),
  );
  /** Without a link or a pick, a followed or own playlist opens on `재생목록`, else the first tab. */
  const listFirst = () => queue()?.kind === "playlist";
  /** The tabs of the page before, which show with `재생목록` open until this page's are settled. */
  const handedTabs = untrack(() =>
    (chosenTab() ?? (listFirst() ? "playlist" : undefined)) === "playlist" &&
    lastPick?.run === queue()?.run
      ? lastPick?.tabs
      : undefined,
  );
  keepPick(untrack(chosenTab));
  createEffect(
    () => (queue() && settled() ? tabs() : undefined),
    (found) => {
      if (found && lastPick) lastPick.tabs = found;
    },
  );
  const tab = createMemo(
    () =>
      tabs().find(({ value }) => value === asked())?.value ??
      tabs().find(({ value }) => value === chosenTab())?.value ??
      (listFirst() ? "playlist" : tabs()[0]?.value) ??
      "notes",
  );
  function chooseTab(value: PanelTab) {
    setAsked(undefined);
    setChosenTab(value);
    keepPick(value);
  }

  function openLink(url: string) {
    props.source.openLink(url).catch(fail);
  }

  /** Opens the video on YouTube in the browser. */
  function browse() {
    const video = playable().youtube;
    if (video !== null) props.source.online.browse(video).catch(fail);
  }

  /** The app has a player for the item, which could still have nothing to play. */
  const hasPlayer = createMemo(() => !isRefused() && (airing() || inApp()));
  const hasChat = createMemo(() => tabs()[0].value === "chat");
  const frame = createWatchFrame({ player: hasPlayer, chat: hasChat });
  /** Fullscreen has room beside the player for the chat alone. */
  const chatAlone = () => frame.fullscreen() && hasChat();
  const shownTabs = () => (chatAlone() ? tabs().slice(0, 1) : tabs());
  const openTab = createMemo(() => (chatAlone() ? "chat" : tab()));
  const panelTabs = createMemo(() => {
    if (settled()) return shownTabs();
    // Fullscreen shows only the chat, which this item may lack.
    return frame.fullscreen() ? undefined : handedTabs;
  });
  onSettled(() => {
    if (asked() !== undefined) frame.reveal();
  });

  return (
    <Panel fixed>
      <Errored fallback={(error) => <Failed title="영상을 불러오지 못했어요" error={error()} />}>
        <WatchLayout
          frame={frame}
          glow={glow()}
          side={
            <PictureUrlsContext value={pictures}>
              <SidePanel
                label="보조 패널"
                tabs={panelTabs()}
                value={panelTabs() ? openTab() : UNSETTLED}
                onChange={(value) => {
                  const found = tabs().find((option) => option.value === value);
                  if (found) chooseTab(found.value);
                }}
              >
                <Show when={!panelTabs()}>
                  <SidePanelTab value={UNSETTLED}>
                    <ChatSkeleton />
                  </SidePanelTab>
                </Show>
                <ItemChatTab
                  value="chat"
                  chat={chat}
                  map={chatClock()}
                  position={position()}
                  open={openTab() === "chat" && frame.open()}
                />
                <Show when={timelineShown() && !airing()}>
                  <TimelineTab
                    item={props.item}
                    setlists={setlists}
                    transcript={transcript}
                    talk={talk}
                    playback={{ position, duration, seek: seekItem }}
                    // Getters keep what reads one field from running for the others.
                    songs={{
                      get tracks() {
                        return tracks();
                      },
                      get playing() {
                        return playing();
                      },
                      get onExtract(): BarSongs["onExtract"] {
                        return local() ? (row, track) => setExtracting({ row, track }) : undefined;
                      },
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
                    onScreen={frame.showsTabs()}
                    keepMounted={frame.fullscreen() && tab() === "timeline"}
                    onSearch={(text) =>
                      (location.hash = searchHref({ query: text.trim(), tab: "songs" }))
                    }
                    onCitation={playCitation}
                  />
                </Show>
                <Show when={shownList()}>
                  {(state) => (
                    <PlaylistTab
                      state={state()}
                      organizer={props.organizer}
                      onScreen={frame.showsTabs()}
                      onOpen={() => chooseTab("playlist")}
                    />
                  )}
                </Show>
                <SidePanelTab value="notes" keepMounted>
                  <Show when={work.work()}>
                    <Notes
                      text={work.notes()}
                      position={airing() ? undefined : position()}
                      onChange={work.writeNotes}
                      onDone={work.saveNotes}
                      onSeek={seekItem}
                      onReveal={() => {
                        // Fullscreen shows only the chat, so the time goes in out of sight.
                        if (frame.fullscreen()) return;
                        chooseTab("notes");
                        frame.reveal();
                      }}
                    />
                  </Show>
                </SidePanelTab>
              </SidePanel>
            </PictureUrlsContext>
          }
        >
          <Show when={problem()}>
            {(found) => (
              <Alert tone="danger" title={found().title}>
                <Show when={found().error}>{(error) => <ErrorText error={error()} />}</Show>
              </Alert>
            )}
          </Show>
          <WatchStage picture={picture()}>
            <Switch>
              <Match when={isRefused()}>
                <Refused onBrowse={browse} />
              </Match>
              <Match when={inApp()}>
                <Player
                  media={media()}
                  captions={airing() ? { cues: [] } : transcript.captions()}
                  paused={!alone() && back()?.paused}
                  start={alone()?.start ?? back()?.at ?? opening().at}
                  gain={gain()}
                  tracks={tracks()}
                  activity={activity()}
                  glow={glow()}
                  stills={stills}
                  notes
                  videos={videos()}
                  autoplay={{ on: autoplay(), toggle: () => setAutoplay(!autoplay()) }}
                  light={{ on: glows(), toggle: () => setGlows(!glows()) }}
                  onEnded={() => {
                    if (airing()) return;
                    if (!playingAlone) finish(props.turn);
                  }}
                  onWaitingRoom={() => {
                    if (!airing() && !queue()?.picked) skipOn(skipIfOther);
                  }}
                  onError={() => {
                    const video = onlineVideo();
                    if (video !== undefined) {
                      // A list moves on only from a video it reached on its own.
                      if (airing() || queue()?.picked || !skipOn()) setRefused(video);
                      return;
                    }
                    const message = "이 파일을 앱에서 재생할 수 없어요.";
                    if (playingAlone) setProblem({ title: message });
                    else skipFailed(message);
                  }}
                  onScreenshot={!playsFile() || playable().video ? saveScreenshot : undefined}
                  onPosition={moved}
                  onPicture={setPicture}
                  onFullscreen={frame.toggleFullscreen}
                  panel={
                    frame.canToggle()
                      ? {
                          open: frame.open(),
                          label: frame.fullscreen() ? "채팅" : "오른쪽 패널",
                          toggle: frame.toggle,
                        }
                      : undefined
                  }
                  onLength={setDuration}
                  onPlaying={setPlaying}
                  onControls={(found) => {
                    controls = found;
                  }}
                />
              </Match>
              <Match when={!problem() && !airing()}>
                <PlaysOutside />
              </Match>
            </Switch>
          </WatchStage>
          <WatchDetails>
            <Show when={alone()}>
              <div>
                <Button size="sm" icon="reset" onClick={() => setAlone(undefined)}>
                  원래 영상으로
                </Button>
              </div>
            </Show>
            <Show when={!alone() && arrived()}>
              {(saved) => (
                <div>
                  <Button size="sm" icon="play" onClick={() => playSaved(saved())}>
                    저장한 영상으로 보기
                  </Button>
                </div>
              )}
            </Show>
            <h1 class={styles.title}>{playable().title}</h1>
            <div class={styles.row}>
              <div class={styles.people}>
                <Show when={playable().channel}>
                  {(channel) => (
                    <a class={styles.channel} href={`#channel/${channel().id}`}>
                      <ChannelAvatar channel={channel().id} name={channel().name} size="md" />
                      <span>{channel().name}</span>
                    </a>
                  )}
                </Show>
                <Collaborators
                  source={props.source}
                  item={props.item}
                  version={playable().version}
                />
              </div>
              <Show when={seekable() && !airing() && tracks().length > 0}>
                <Button icon="music" onClick={listen}>
                  노래 모드
                </Button>
              </Show>
              <div class={styles.tools} role="toolbar" aria-label="영상 도구">
                <Show when={local() !== null}>
                  <ClipButton work={work} version={versionAt(position())} />
                </Show>
                <Show when={playable().youtube}>
                  {(video) => <CopyLinkButton video={video()} />}
                </Show>
                <SaveToCollection
                  organizer={props.organizer}
                  items={[props.item]}
                  trigger={(trigger) => (
                    <IconButton
                      {...trigger}
                      icon="playlistAdd"
                      label="재생목록에 저장"
                      shape="tool"
                    />
                  )}
                />
                <Show when={!airing()}>
                  <Menu
                    align="end"
                    trigger={(trigger) => (
                      <IconButton {...trigger} icon="more" label="영상 메뉴" shape="tool" />
                    )}
                  >
                    <VideoMenuItems
                      video={playableVideo(props.item, latest())}
                      withoutPlaylists
                      version={alone()?.version ?? versionAt(position()) ?? null}
                      own={
                        <EarlierDetailsItem
                          source={props.source}
                          item={props.item}
                          onOpen={setEarlier}
                        />
                      }
                    />
                  </Menu>
                </Show>
              </div>
            </div>
            <WatchMore>
              <section class={styles.description} aria-label="설명">
                <div class={styles.facts}>
                  <Show when={props.step}>{(step) => <StatusChip status={step().status} />}</Show>
                  <Show when={latest().published}>
                    {(published) => <PublishedDate published={published()} />}
                  </Show>
                  <HiddenMark item={props.item} />
                  <Show when={picture()}>
                    {(size) => (
                      <span class={styles.quality}>{Math.min(size().width, size().height)}p</span>
                    )}
                  </Show>
                  <Show when={work.work()}>
                    {(found) => (
                      <TagsButton
                        tags={found().tags}
                        offered={found().offered}
                        singing={singing()}
                        known={() => props.organizer.source().tags()}
                        onChange={work.setTag}
                      />
                    )}
                  </Show>
                </div>
                <Show when={playable().description}>
                  {(text) => (
                    <p class={styles.text}>
                      <LinkedText
                        text={text()}
                        length={alone() ? undefined : duration() || undefined}
                        onOpen={openLink}
                        onSeek={seekItem}
                        still={airing() || !inApp()}
                      />
                    </p>
                  )}
                </Show>
              </section>
            </WatchMore>
          </WatchDetails>
        </WatchLayout>
        <EarlierDetailsDialog
          found={earlier()}
          onClose={() => setEarlier(undefined)}
          onOpenLink={openLink}
        />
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
      </Errored>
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
