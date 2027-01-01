import { createEffect, createMemo, createSignal, onSettled, untrack } from "solid-js";
import type {
  ItemId,
  ModelState,
  Recognition,
  RecognitionEvent,
  RecognitionFailure,
  RecognitionOffer,
  RecognitionState,
  SpeechModel,
  VersionId,
} from "../../desktop/bindings";
import { inTray } from "../hidden";
import type { Clock } from "../setlists/source";
import type { RecognitionSource } from "./source";

/** What the page tells of captions made on this PC, and so which button it offers. */
export type RecognitionView =
  | { show: "offer" }
  | { show: "absent" }
  | { show: "downloading"; size: number; file: Extract<ModelState, { kind: "downloading" }> }
  | { show: "preparing" }
  | { show: "working"; percent: number }
  /** Part is made, and nothing goes on by itself. */
  | { show: "rest" }
  | { show: "failed"; reason: RecognitionFailure }
  | { show: "silent" };

const IDLE: RecognitionState = { state: "idle" };
const NOTHING: Recognition = { rows: false, offer: null };

export function recognitionView(now: {
  found: Recognition;
  /** `undefined` until it is read. */
  model: SpeechModel | undefined;
  /** Captions are on. */
  on: boolean;
  /** The item was asked for or wanted just now, and the work has not answered yet. */
  starting: boolean;
  state: RecognitionState;
}): RecognitionView | undefined {
  const { rows, offer } = now.found;
  if (!offer) return undefined;
  if (offer.percent === 100) return rows ? undefined : { show: "silent" };
  if (!now.model) return undefined;
  const { size, state: file } = now.model;
  if (file.kind === "absent") return { show: "absent" };
  if (file.kind === "downloading") return { show: "downloading", size, file };
  if (!offer.asked) return { show: offer.percent === 0 ? "offer" : "rest" };
  if (!now.on) return { show: "rest" };
  switch (now.state.state) {
    case "idle":
      return { show: now.starting ? "preparing" : "rest" };
    case "preparing":
      return { show: "preparing" };
    case "working":
      return { show: "working", percent: now.state.percent };
    case "failed":
      return { show: "failed", reason: now.state.reason };
    default: {
      const _exhaustive: never = now.state;
      return _exhaustive;
    }
  }
}

/** How often the model is read while its state shows. */
const MODEL_MS = 1000;
/** The longest wait for a planned ask before the clock is read again, as a PC that slept is late. */
const ASK_MS = 60_000;

interface Bar {
  item: ItemId;
  clock: Clock;
  alone: VersionId | null;
  /** The version that represents the item. Another one can bring other sound. */
  version: VersionId | null;
}

export type PageRecognition = ReturnType<typeof createRecognition>;

/** The captions that this PC makes for the one item of a Watch page. */
export function createRecognition(options: {
  bar: () => Bar;
  source: () => RecognitionSource;
  model: () => Promise<SpeechModel>;
  /** Captions are on. */
  on: () => boolean;
  /** Turns them on, in the language they last had. */
  turnOn: () => void;
  /** Tells the person why a press did nothing. */
  fail: (error: unknown) => void;
}) {
  const [found, setFound] = createSignal(NOTHING);
  const [model, setModel] = createSignal<SpeechModel>();
  const [state, setState] = createSignal(IDLE);
  const [made, setMade] = createSignal(0);
  const offer = () => found().offer;
  const ready = () => model()?.state.kind === "installed";

  let bar: Bar | undefined;
  /** Counts the reads. The one applied last drops those that began before it. */
  let begun = 0;
  let applied = 0;
  /** A press is being written, after which the page reads again. */
  let pressed = 0;
  /** The last state that the work told of the item, which `state` can show a moment later. */
  let told = IDLE;

  async function readModel() {
    // Without an answer the page offers nothing, or keeps what it shows.
    const answer = await options.model().catch(() => undefined);
    if (answer) setModel(answer);
  }

  async function read() {
    if (!bar) return;
    const mine = ++begun;
    const { item, clock, alone } = bar;
    const answer = await options
      .source()
      .read(item, clock, alone)
      .catch(() => undefined);
    // The offer comes with the state of the model, so that one does not replace the other.
    if (answer?.offer && !untrack(model)) await readModel();
    if (!answer || mine <= applied || pressed > 0) return;
    applied = mine;
    setFound(answer);
  }

  createEffect(options.bar, (next) => {
    const same =
      bar?.item === next.item && bar.clock.on === next.clock.on && bar.alone === next.alone;
    bar = next;
    if (!same) show(NOTHING);
    void read();
  });

  /** Shows `next` at once, in place of what earlier reads still bring. */
  function show(next: Recognition) {
    applied = begun;
    setFound(next);
  }

  function hear(event: RecognitionEvent) {
    if (!bar) return;
    if (event.kind === "rows") {
      if (event.item !== bar.item) return;
      setMade((count) => count + 1);
      void read();
      return;
    }
    const next = event.item === bar.item ? event.state : IDLE;
    const rested = told.state === "idle";
    told = next;
    if (next.state !== "idle") {
      setStarting(false);
      setState(next);
    } else if (!rested) {
      // What the round made is read first, or the button to go on would flash at its end.
      void read().then(() => {
        if (told === next) setState(IDLE);
      });
    }
  }
  onSettled(() => {
    // Without it the page shows what is made, and the button to go on.
    options
      .source()
      .subscribe(hear)
      .catch(() => undefined);
    return () => {
      bar = undefined;
    };
  });

  const offered = createMemo(() => offer() !== null);
  const planned = createMemo(() => offer()?.askAt ?? null);
  /** The planned ask whose time came last. */
  const [passed, setPassed] = createSignal<string | null>(null);
  /** When YouTube is asked for its captions, while that is still to come. */
  const askAt = createMemo(() => {
    const at = planned();
    return at !== null && at !== passed() && Date.parse(at) > Date.now() ? at : null;
  });
  createEffect(planned, (at) => {
    if (at === null) return;
    let timer: ReturnType<typeof setTimeout> | undefined;
    function wait(at: string) {
      const left = Date.parse(at) - Date.now();
      if (left > 0) {
        timer = setTimeout(() => wait(at), Math.min(left, ASK_MS));
        return;
      }
      setPassed(at);
      void read();
    }
    wait(at);
    return () => clearTimeout(timer);
  });

  /** What to make captions for, while the page shows them. */
  const wanted = createMemo(
    () => {
      const { item, alone } = options.bar();
      return options.on() && !inTray() && offered() ? { item, alone } : undefined;
    },
    { equals: (a, b) => a?.item === b?.item && a?.alone === b?.alone },
  );
  const goesOn = createMemo(() => wanted() !== undefined && offer()?.asked === true);
  /** Until the work first answers. Where the model comes only now, the button stays instead. */
  const [starting, setStarting] = createSignal(
    () => goesOn() && told.state === "idle" && untrack(ready),
  );

  async function press(change: Partial<RecognitionOffer>, act: () => Promise<void>) {
    const { rows, offer } = untrack(found);
    if (offer) show({ rows, offer: { ...offer, ...change } });
    pressed += 1;
    try {
      await act();
    } catch (error) {
      setStarting(false);
      options.fail(error);
    } finally {
      pressed -= 1;
    }
    await read();
  }

  return {
    view: createMemo(() =>
      recognitionView({
        found: found(),
        model: model(),
        on: options.on(),
        starting: starting(),
        state: state(),
      }),
    ),
    /** The item can get captions here. */
    offered,
    askAt,
    /** Captions of this PC show or are still to come, so their language can be chosen. */
    expected: () => {
      const { rows, offer } = found();
      return rows || (offer !== null && offer.asked && offer.percent < 100);
    },
    /** The captions that show come from this PC. */
    rows: () => found().rows,
    /** Grows whenever there may be more captions to read. */
    made,
    wanted,
    want: (at: ReturnType<typeof wanted>, second: number | null) => {
      const sent = at ? { ...at, at: second } : null;
      // The next second tries again.
      options
        .source()
        .want(sent)
        .catch(() => undefined);
    },
    readModel,
    /** Makes captions from here on, and shows them. */
    make() {
      const { item } = untrack(options.bar);
      told = IDLE;
      setState(IDLE);
      setStarting(true);
      if (!untrack(options.on)) options.turnOn();
      return press({ asked: true }, () => options.source().ask(item));
    },
    stop() {
      const { item } = untrack(options.bar);
      const now = untrack(state);
      const percent = now.state === "working" ? { percent: now.percent } : {};
      return press({ asked: false, ...percent }, () => options.source().stop(item));
    },
  };
}

/** Keeps the state of the model up to date for an item with an offer, until the owner goes. */
export function followModel(recognition: () => PageRecognition) {
  createEffect(
    () => (recognition().offered() ? recognition() : undefined),
    (page) => {
      if (!page) return;
      void page.readModel();
      const timer = setInterval(() => void page.readModel(), MODEL_MS);
      return () => clearInterval(timer);
    },
  );
}

/** The player that reported last. One that goes after the next has come takes nothing back. */
let reporter: object | undefined;

/** Reports each second that plays while the page wants captions, and `null` once it does not. */
export function reportWanted(recognition: () => PageRecognition | undefined, second: () => number) {
  const self = {};
  createEffect(
    () => {
      const page = recognition();
      const wanted = page?.wanted();
      return page && wanted ? { page, wanted, at: second() } : undefined;
    },
    (now) => {
      if (!now) return;
      reporter = self;
      now.page.want(now.wanted, now.at);
    },
  );
  // A memo, so that a new second does not take back what was just wanted.
  const wanting = createMemo(() => {
    const page = recognition();
    return page?.wanted() ? page : undefined;
  });
  createEffect(wanting, (page) => {
    if (!page) return;
    return () => {
      if (reporter === self) page.want(undefined, null);
    };
  });
}
