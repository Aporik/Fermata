import type { JSX } from "@solidjs/web";
import {
  createContext,
  createEffect,
  createMemo,
  createSignal,
  flush,
  Loading,
  onCleanup,
  onSettled,
  useContext,
} from "solid-js";
import { AvatarPlace } from "../ui/components/avatar";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { createFullscreenToggle } from "../ui/layout/fullscreen";
import { Panel } from "../ui/layout/panel";
import { SidePanelSkeleton } from "../ui/layout/side-panel";
import { ChatSkeleton } from "./chat/chat-view";
import type { PictureSize } from "./engine";
import { Glow, glows } from "./glow";
import page from "./player-screen.module.css";
import { createStillHandOff, type StillHandOff } from "./still";
import styles from "./watch-layout.module.css";

// Kept from one item to the next until Fermata quits.
const [panelOpen, setPanelOpen] = createSignal(true);
const [chatOpen, setChatOpen] = createSignal(true);

/** What stays on screen while one visit to the watch page goes from item to item. */
export const WatchVisit = createContext<{
  /** Holds the page, and goes to fullscreen for it. */
  screen: () => HTMLElement | undefined;
  stills: StillHandOff;
  /** `undefined` while the person has it off. */
  glow: () => Glow | undefined;
}>();

export type WatchFrame = ReturnType<typeof createWatchFrame>;

/** The panel beside the player, which closes, and in fullscreen holds only the chat. */
export function createWatchFrame(options: {
  /** The player is on the page. Without it nothing could open a closed panel. */
  player: () => boolean;
  chat: () => boolean;
}) {
  const { screen } = useContext(WatchVisit);
  const isFullscreen = () => document.fullscreenElement === screen();
  const [fullscreen, setFullscreen] = createSignal(isFullscreen());
  const toggleFullscreen = createFullscreenToggle();
  let layout: HTMLElement | undefined;
  let main: HTMLElement | undefined;
  /** Where the page was scrolled to, which its fullscreen layout forgets. */
  let scrolled: { element: HTMLElement; top: number }[] = [];

  onSettled(() => {
    // It may have changed while the page before still showed.
    setFullscreen(isFullscreen());
    const change = () => {
      const now = isFullscreen();
      setFullscreen(now);
      // Which element scrolls depends on whether the panel shows.
      flush();
      if (now) return;
      for (const { element, top } of scrolled) element.scrollTop = top;
      scrolled = [];
    };
    document.addEventListener("fullscreenchange", change);
    return () => document.removeEventListener("fullscreenchange", change);
  });

  // Its button left with the player, and only the page around it leads on.
  const leave = () => void document.exitFullscreen();
  createEffect(() => fullscreen() && !options.player(), {
    effect: (stranded) => {
      if (stranded) leave();
    },
    // The item could not be read.
    error: leave,
  });

  return {
    fullscreen,
    /** The panel shows all its tabs. */
    showsTabs: () => !fullscreen() && (panelOpen() || !options.player()),
    open: () => (fullscreen() ? options.chat() && chatOpen() : panelOpen() || !options.player()),
    /** Without a chat, fullscreen has nothing to show beside the player. */
    canToggle: () => !fullscreen() || options.chat(),
    toggle() {
      if (!fullscreen()) setPanelOpen((open) => !open);
      else if (options.chat()) setChatOpen((open) => !open);
    },
    /** Opens the panel for something the person asked to see in it. */
    reveal: () => setPanelOpen(true),
    toggleFullscreen() {
      const element = screen();
      if (!element) return;
      if (!document.fullscreenElement)
        scrolled = [layout, main].flatMap((element) =>
          element ? [{ element, top: element.scrollTop }] : [],
        );
      void toggleFullscreen(element);
    },
    attach: (element: HTMLElement) => {
      layout = element;
    },
    attachMain: (element: HTMLElement) => {
      main = element;
    },
  };
}

/** The same while the item loads, which a closed panel stays closed for. */
const loadingFrame = { open: panelOpen, attach: () => undefined, attachMain: () => undefined };

/** The player and its details, with a panel beside them, or between them in a narrow window. */
export function WatchLayout(props: {
  /** Leaves the panel open and fullscreen to the player where it is absent. */
  frame?: Pick<WatchFrame, "open" | "attach" | "attachMain"> &
    Partial<Pick<WatchFrame, "fullscreen">>;
  side: JSX.Element;
  /** Lies behind everything, over the place of the `WatchStage`. */
  glow?: Glow;
  /** A `WatchStage`, and what goes below it in `WatchDetails`. */
  children: JSX.Element;
}) {
  const open = () => props.frame?.open() ?? true;
  let watch: HTMLElement | undefined;
  createEffect(
    () => props.glow,
    (glow) => {
      if (glow) watch?.append(glow.around);
    },
  );
  return (
    <div ref={(element) => (watch = element)} class={styles.watch}>
      <div
        ref={(element) => props.frame?.attach(element)}
        class={styles.layout}
        data-panel={open() ? "" : undefined}
        data-fullscreen={props.frame?.fullscreen?.() ? "" : undefined}
      >
        <div ref={(element) => props.frame?.attachMain(element)} class={styles.main}>
          {props.children}
        </div>
        {/* Stays in the page while closed, as the notes' shortcut writes from there. */}
        <div class={styles.side} hidden={!open()}>
          {props.side}
        </div>
      </div>
    </div>
  );
}

/** Where the player goes. A picture taller than 16:9 gets a taller box while the title still shows. */
export function WatchStage(props: {
  /** Once known. */
  picture?: PictureSize;
  children: JSX.Element;
}) {
  const aspect = () => props.picture && props.picture.width / props.picture.height;
  return (
    <div class={styles.stage} style={{ "--aspect": aspect() }}>
      {props.children}
    </div>
  );
}

/** What stands where the player goes, while it loads or when it plays elsewhere. */
export function WatchPlaceholder(props: { children?: JSX.Element }) {
  return <div class={styles.placeholder}>{props.children}</div>;
}

/** What goes below the player, and below the panel in a narrow window. */
export function WatchDetails(props: { children: JSX.Element }) {
  return <div class={styles.details}>{props.children}</div>;
}

/** The end of a `WatchDetails`, which a narrow window gives to the panel and scrolls to. */
export function WatchMore(props: { children: JSX.Element }) {
  return <div class={styles.more}>{props.children}</div>;
}

/** Stands in a `WatchLayout` while the item loads. */
export function WatchSkeleton() {
  return (
    <div class={styles.skeleton} role="status" aria-label="불러오는 중">
      <WatchStage>
        <div class={skeleton.place}>
          <WatchPlaceholder />
        </div>
      </WatchStage>
      <WatchDetails>
        <div class={[page.title, skeleton.place]}>
          <Bar width="55%" />
        </div>
        <div class={[page.row, skeleton.place]}>
          <div class={page.people}>
            <div class={page.channel}>
              <AvatarPlace size="md" />
              <Bar width="110px" />
            </div>
          </div>
          <div class={page.tools}>
            <span class={styles.toolsPlace} />
          </div>
        </div>
        <WatchMore>
          <div class={[page.description, skeleton.place]}>
            <div class={page.facts}>
              <Bar width="64px" />
            </div>
            <Bar width="75%" />
            <Bar width="50%" />
          </div>
        </WatchMore>
      </WatchDetails>
    </div>
  );
}

/** The whole watch page while its item loads. */
function WatchLoading() {
  return (
    <WatchLayout
      frame={loadingFrame}
      side={
        <SidePanelSkeleton>
          <ChatSkeleton />
        </SidePanelSkeleton>
      }
    >
      <WatchSkeleton />
    </WatchLayout>
  );
}

/**
 * Holds the page of one item on screen until the next one's is ready, so a move along the list
 * never shows the skeleton. Only the first item of a visit does. Fullscreen, the last picture and
 * its glow outlast the page too.
 */
export function WatchBoundary(props: { children: JSX.Element }) {
  let screen: HTMLElement | undefined;
  const glow = createMemo(() => {
    if (!glows()) return undefined;
    const made = new Glow();
    onCleanup(() => made.close());
    return made;
  });
  const visit = { screen: () => screen, stills: createStillHandOff(), glow };
  return (
    <WatchVisit value={visit}>
      <div ref={(element) => (screen = element)} class={styles.screen}>
        <Loading
          fallback={
            <Panel fixed>
              <WatchLoading />
            </Panel>
          }
        >
          {props.children}
        </Loading>
      </div>
    </WatchVisit>
  );
}
