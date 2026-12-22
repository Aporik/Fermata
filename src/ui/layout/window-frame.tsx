import { createContext, createSignal, onSettled, Show, useContext } from "solid-js";
import { Icon } from "../components/icon";
import styles from "./window-frame.module.css";

/** What the title bar asks of the window. */
export interface FrameSource {
  minimize(): Promise<unknown>;
  toggleMaximize(): Promise<unknown>;
  /** Hides the window to the tray. */
  close(): Promise<unknown>;
  /** Moves the window until the pointer's button goes up. */
  drag(): Promise<unknown>;
  maximized(): Promise<boolean>;
  /** Fades the window's monitor to black, and back once the window has its next size. */
  coverScreen(): Promise<unknown>;
}

/** Without a source the page has no window of its own, as in a browser. */
export const WindowFrame = createContext<FrameSource | null>(null);

/**
 * Lets the empty parts of a title bar move the window, and maximize it on a double click. Put it on
 * the bar's `onMouseDown`.
 */
export function useTitleBar() {
  const frame = useContext(WindowFrame);
  return (event: MouseEvent) => {
    if (!frame || event.button !== 0) return;
    if (event.target instanceof Element && event.target.closest("button, a, [role=search]")) return;
    // Otherwise the press selects text once the window moved.
    event.preventDefault();
    void (event.detail === 2 ? frame.toggleMaximize() : frame.drag());
  };
}

export function WindowButtons() {
  const frame = useContext(WindowFrame);
  return <Show when={frame}>{(frame) => <Buttons frame={frame()} />}</Show>;
}

function Buttons(props: { frame: FrameSource }) {
  const [maximized, setMaximized] = createSignal(false);
  onSettled(() => {
    const read = () => void props.frame.maximized().then(setMaximized);
    read();
    window.addEventListener("resize", read);
    return () => window.removeEventListener("resize", read);
  });
  return (
    <div class={styles.buttons}>
      <button type="button" aria-label="최소화" onClick={() => void props.frame.minimize()}>
        <Icon name="minimize" />
      </button>
      <button
        type="button"
        aria-label={maximized() ? "이전 크기로" : "최대화"}
        onClick={() => void props.frame.toggleMaximize()}
      >
        <Icon name={maximized() ? "unmaximize" : "maximize"} size={14} />
      </button>
      <button
        type="button"
        aria-label="트레이로 닫기"
        data-tone="live"
        onClick={() => void props.frame.close()}
      >
        <Icon name="close" size={18} />
      </button>
    </div>
  );
}
