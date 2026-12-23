import { toast } from "@ui-sdk/solid/toast";
import { createContext, createSignal, onSettled } from "solid-js";
import type {
  CaptionMode,
  ChatMode,
  TranslationEvent,
  TranslationState,
  WantedChat,
} from "../../desktop/bindings";
import type { TranslationSource } from "./source";

/** Korean as it arrives. */
export type Korean = Exclude<TranslationEvent, { kind: "state" }>;

/** How long one of several chats is translated before the next one's turn. */
const TURN_MS = 3_000;

export type Translation = ReturnType<typeof createTranslation>;

/** The two choices of Watch, which hold for every video, and how the translation goes. */
export const TranslationContext = createContext<Translation>();

export const isKorean = (mode: CaptionMode | ChatMode) => mode === "korean" || mode === "both";

export function createTranslation(options: { source: () => TranslationSource }) {
  const [captionMode, setCaptionMode] = createSignal<CaptionMode>("off");
  /** What the captions show once they are on, which turning them on brings back. */
  const [captionLanguage, setCaptionLanguage] =
    createSignal<Exclude<CaptionMode, "off">>("original");
  const [chatMode, setChatMode] = createSignal<ChatMode>("original");
  const [state, setState] = createSignal<TranslationState>({ state: "ready" });
  const listeners = new Set<(korean: Korean) => void>();

  function showCaptions(mode: CaptionMode) {
    if (mode !== "off") setCaptionLanguage(mode);
    setCaptionMode(mode);
  }

  /** What each chat tab on the page shows, the one that changed last at the end. */
  const chats = new Map<object, WantedChat>();
  let turns: ReturnType<typeof setInterval> | undefined;

  function translateChat(wanted: WantedChat | null) {
    // Without it the originals stay.
    options
      .source()
      .wantChat(wanted)
      .catch(() => undefined);
  }

  /** The translator takes one chat at a time, so several take turns, also while they are paused. */
  function wantChat(tab: object, wanted: WantedChat | null) {
    const wanting = chats.delete(tab);
    if (wanted) chats.set(tab, wanted);
    else if (!wanting) return;
    translateChat([...chats.values()].at(-1) ?? null);
    if (chats.size < 2) {
      clearInterval(turns);
      turns = undefined;
    } else
      turns ??= setInterval(() => {
        const [[next, waiting]] = chats;
        chats.delete(next);
        chats.set(next, waiting);
        translateChat(waiting);
      }, TURN_MS);
  }

  async function launch() {
    const source = options.source();
    await source.subscribe((event) => {
      if (event.kind === "state") setState(event.state);
      else for (const listener of listeners) listener(event);
    });
    const modes = await source.modes();
    showCaptions(modes.captions);
    setChatMode(modes.chat);
    // An unfinished download goes on only while a Korean mode is on.
    if (isKorean(modes.captions) || isKorean(modes.chat)) await source.prepare();
  }
  onSettled(() => {
    launch().catch(() => toast.error("번역 설정을 읽지 못했어요."));
  });

  async function retry() {
    try {
      await options.source().retry();
    } catch {
      toast.error("다시 시도하지 못했어요.");
    }
  }

  /** Resolves whether nothing is left to tell, so that the popover can close. */
  async function chosen(mode: CaptionMode | ChatMode, saved: Promise<void>) {
    saved.catch(() => toast.error("설정을 저장하지 못했어요."));
    if (!isKorean(mode)) return true;
    // Turning it on again is also how to try again.
    if (state().state === "stopped") {
      await retry();
      return false;
    }
    return options
      .source()
      .prepare()
      .catch(() => true);
  }

  function chooseCaptions(mode: CaptionMode) {
    showCaptions(mode);
    return chosen(mode, options.source().setCaptionMode(mode));
  }

  return {
    source: options.source,
    captionMode,
    captionLanguage,
    chatMode,
    state,
    retry,
    chooseCaptions,
    /** Turns captions off, or back to the last mode. Returns the mode now. */
    toggleCaptions(): CaptionMode {
      const mode = captionMode() === "off" ? captionLanguage() : "off";
      void chooseCaptions(mode);
      return mode;
    },
    chooseChat(mode: ChatMode) {
      setChatMode(mode);
      return chosen(mode, options.source().setChatMode(mode));
    },
    /** Replaces the chat that `tab` wants in Korean. `null` when it shows none. */
    wantChat,
    /** Hears Korean as it arrives, until the returned function runs. */
    listen(listener: (korean: Korean) => void) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
}
