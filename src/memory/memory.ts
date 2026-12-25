import { toast } from "@ui-sdk/solid/toast";
import { createEffect, createMemo, createSignal, onCleanup, untrack } from "solid-js";
import type {
  ChannelId,
  ChannelMemoryOverview,
  MemoryTermAppearance,
  MomentKind,
  PeriodFilter,
  SearchFilter,
  SongAnchor,
} from "../desktop/bindings";
import { toastError } from "../ui/components/error-text";
import { createKept } from "../ui/layout/kept-scroll";
import { createLatest, same } from "./latest";
import { createPreviewPlayer } from "./player";
import {
  type Broadcast,
  type Found,
  noteLine,
  type Row,
  rowBeside,
  rowsOf,
  type Said,
  sceneOf,
} from "./rows";
import type { MemorySource } from "./source";

/** What the list shows while nothing is searched. */
export type Browse = "streams" | "announcements" | "terms";
export type Scope = "all" | "announcement";

/** Milliseconds between looks at a download or a run. */
const FOLLOW = 1200;
/** Milliseconds a person stops typing before the search runs. */
const TYPING = 180;

type Asked =
  | { kind: "streams"; period: PeriodFilter }
  | { kind: "moments"; filter: SearchFilter }
  | { kind: "search"; query: string; filter: SearchFilter };

function moves(overview: ChannelMemoryOverview) {
  const { state } = overview.embeddingModel;
  return overview.indexing.running || state === "downloading" || state === "preparing";
}

export type Memory = ReturnType<typeof createMemory>;

/** What `기억` of one channel shows. Going back finds what was searched, filtered and chosen. */
export function createMemory(options: { channel: () => ChannelId; source: () => MemorySource }) {
  const { channel, source } = options;
  const [browse, setBrowse] = createKept<Browse>("memory browse", "streams");
  const [query, setQuery] = createKept("memory query", "");
  const [scope, setScope] = createKept<Scope>("memory scope", "all");
  const [spread, setSpread] = createKept("memory spread", false);
  const [song, setSong] = createKept<SongAnchor | null>("memory song", null);
  const [period, setPeriod] = createKept<PeriodFilter>("memory period", "all");
  const [chosen, setChosen] = createKept<string | undefined>("memory row", undefined);
  /** Where the chosen cell of a strip starts. Its best one when absent. */
  const [cell, setCell] = createKept<number | undefined>("memory cell", undefined);
  const [original, setOriginal] = createKept("memory original", true);
  const [typed, setTyped] = createSignal(untrack(query));

  /** Runs asked for from here. A run that ends before the overview is read still counts. */
  let runs = 0;
  const overview = createLatest(channel, async (id) => {
    const run = runs;
    return { ...(await source().overview(id)), run };
  });
  createEffect(
    // A look that failed counts too, so the next one still comes.
    () => ({ value: overview.value(), error: overview.error() }),
    ({ value }) => {
      if (!value || !moves(value)) return;
      const timer = setTimeout(overview.reload, FOLLOW);
      return () => clearTimeout(timer);
    },
  );

  /** Changes when what is read from the channel may say more. */
  const revision = createMemo(() => {
    const now = overview.value();
    return now && `${now.indexed} ${now.indexing.running ? "" : `${now.embedded} ${now.run}`}`;
  });
  const searching = () => query() !== "";
  const filter = (moment: MomentKind | null = null): SearchFilter => ({
    period: period(),
    anchor: song(),
    moment,
  });
  const asks = (): Asked | undefined => {
    if (searching())
      return {
        kind: "search",
        query: query(),
        filter: filter(scope() === "announcement" ? "announcement" : null),
      };
    if (browse() === "streams") return { kind: "streams", period: period() };
    if (browse() === "announcements") return { kind: "moments", filter: filter("announcement") };
    return undefined;
  };
  const found = createLatest(
    () => {
      const [ask, read] = [asks(), revision()];
      return ask && read !== undefined ? { ask, channel: channel(), revision: read } : undefined;
    },
    async ({ ask, channel }): Promise<Found> => {
      switch (ask.kind) {
        case "streams":
          return { kind: "streams", streams: await source().streams(channel, ask.period) };
        case "moments":
          return { kind: "moments", moments: await source().moments(channel, ask.filter) };
        case "search":
          return {
            kind: "search",
            results: await source().search(channel, ask.query, ask.filter),
          };
      }
    },
    // A list narrows in place. Another list starts empty.
    (answered, asked) => answered.channel === asked.channel && answered.ask.kind === asked.ask.kind,
  );

  /** `undefined` until the first read lands. */
  const rows = createMemo((): Row[] | undefined => {
    if (!searching() && browse() === "terms")
      return overview.value()?.terms.map((term) => ({ key: term.term, kind: "term", term }));
    const value = found.value();
    return value && rowsOf(value, { song: song()?.songKey, spread: spread() });
  });
  const current = createMemo(() => rows()?.find(({ key }) => key === chosen()) ?? rows()?.[0], {
    equals: same,
  });
  const scene = createMemo(() => {
    const row = current();
    return row && sceneOf(row, cell());
  });

  /** Where the channel said the chosen word. */
  const appearances = createLatest(
    () => {
      const row = current();
      if (row?.kind !== "term") return undefined;
      return {
        channel: channel(),
        term: row.term.term,
        filter: filter(),
        revision: revision(),
      };
    },
    ({ channel, term, filter }): Promise<MemoryTermAppearance[]> =>
      source().termAppearances(channel, term, filter),
    (answered, asked) => answered.channel === asked.channel && answered.term === asked.term,
  );

  /** A list that is read again leaves the preview where it is. */
  const start = createMemo(
    () => {
      const row = current();
      if (row?.kind === "stream") return { broadcast: row.stream, at: 0 };
      if (row?.kind === "term") {
        const first = appearances.value()?.[0];
        return first && { broadcast: first, at: first.line.startS ?? 0 };
      }
      const place = scene();
      return place && { broadcast: place.broadcast, at: place.at };
    },
    {
      equals: (a, b) =>
        a?.at === b?.at &&
        a?.broadcast.item === b?.broadcast.item &&
        a?.broadcast.hasMedia === b?.broadcast.hasMedia,
    },
  );
  const player = createPreviewPlayer({ source, start });

  const fail = (error: unknown) => toastError("요청을 처리하지 못했어요.", error);
  /** The person asked for the model from here, so what they want it for starts once it is ready. */
  let wanted = false;
  const index = (from: MemorySource, id: ChannelId) =>
    run(async () => {
      await from.index(id);
      runs++;
    });
  async function run(task: () => Promise<unknown>) {
    try {
      await task();
      overview.reload();
    } catch (error) {
      fail(error);
    }
  }
  createEffect(
    () => ({
      ready: overview.value()?.embeddingModel.state === "ready",
      id: channel(),
      from: source(),
    }),
    ({ ready, id, from }) => {
      if (!ready || !wanted) return;
      wanted = false;
      void index(from, id);
    },
  );

  let typing: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => clearTimeout(typing));
  function search(text: string) {
    clearTimeout(typing);
    setTyped(text);
    if (text.trim() === query()) return;
    setQuery(text.trim());
    choose(undefined);
  }
  function choose(key: string | undefined, at?: number) {
    setChosen(key);
    setCell(at);
  }

  return {
    source,
    channel,
    player,
    overview,
    revision,
    browse,
    setBrowse(next: Browse) {
      setBrowse(next);
      choose(undefined);
    },
    typed,
    query,
    searching,
    /** Searches once the person stops typing. */
    type(text: string) {
      setTyped(text);
      clearTimeout(typing);
      // An emptied field shows the list again at once.
      if (!text.trim()) search(text);
      else typing = setTimeout(() => search(text), TYPING);
    },
    search,
    scope,
    setScope,
    spread,
    setSpread,
    song,
    setSong,
    period,
    setPeriod,
    original,
    setOriginal,
    found,
    appearances,
    rows,
    current,
    scene,
    choose,
    step(delta: number) {
      const next = rowBeside(rows() ?? [], current()?.key, delta);
      if (next) choose(next.key);
    },
    index: () => void index(source(), channel()),
    cancelIndexing: () => void run(() => source().cancelIndexing(channel())),
    prepareModel() {
      wanted = true;
      void run(() => source().prepareModel());
    },
    retryModel: () => void run(() => source().retryModel()),
    async note(broadcast: Broadcast, seconds: number, said: Said) {
      try {
        await source().appendNote(broadcast.item, noteLine(seconds, said));
        toast.success("메모에 남겼어요.");
      } catch (error) {
        toastError("메모를 저장하지 못했어요.", error);
      }
    },
  };
}
