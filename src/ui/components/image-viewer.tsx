import type { JSX } from "@solidjs/web";
import { Dialog, DialogBackdrop, DialogClose, DialogContent } from "@ui-sdk/solid/dialog";
import { createEffect, createMemo, createSignal, flush, onSettled, Show } from "solid-js";
import { isNotch } from "../smooth-wheel";
import { IconButton } from "./button";
import { pressesDelete } from "./delete-key";
import { Icon } from "./icon";
import styles from "./image-viewer.module.css";
import { closeUp, FIT, fit, hold, layOver, zoomAt } from "./image-zoom";
import type { Point, Size, View } from "./image-zoom";

interface ViewerImage {
  src: string;
  alt: string;
  /** The picture's own size, which holds its place until it is there. */
  width?: number;
  height?: number;
  /** A small copy that the page shows already, which stands there until the picture has loaded. */
  preview?: string;
}

interface ViewerProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  images: ViewerImage[];
  index: number;
  onIndexChange: (index: number) => void;
  /** What Delete does while the viewer is open. */
  onDelete?: () => void;
  /**
   * What shows the picture at `index` on the page. The viewer grows from it, shrinks back into it
   * and gives it the focus.
   */
  origin?: (index: number) => HTMLElement | undefined;
  /** Stands under the picture and hides while it is zoomed. */
  details?: JSX.Element;
  /** Buttons that go before those of the viewer. */
  actions?: JSX.Element;
}

/** Shows one of `images` as large as the window lets it. */
export function ImageViewer(props: ViewerProps) {
  let backdrop: HTMLElement | undefined;
  let opened = 0;
  createEffect(
    () => props.open,
    (open) => {
      if (open) opened = performance.now();
    },
  );
  return (
    <Dialog
      open={props.open}
      onOpenChange={(open, change) => {
        // A double click opens the viewer with its first press, and the second one may miss the picture.
        const second = performance.now() - opened < DOUBLE_CLICK_MS;
        if (change.reason === "outside-press" && second) change.cancel();
        else props.onOpenChange(open);
      }}
    >
      <DialogBackdrop
        ref={(element: HTMLElement) => (backdrop = element)}
        class={styles.backdrop}
      />
      <DialogContent
        class={styles.viewer}
        aria-label="이미지 보기"
        initialFocus="content"
        finalFocus={() => props.origin?.(props.index)}
      >
        <Viewer {...props} backdrop={() => backdrop} />
      </DialogContent>
    </Dialog>
  );
}

/** How far apart Windows lets the presses of a double click be. */
const DOUBLE_CLICK_MS = 500;

/** A picture that takes longer than this fades in. One that the page holds already is just there. */
const LATE_MS = 100;

/** How the picture gets to its next place. The CSS holds the times. */
type Motion = "open" | "close" | "zoom" | "wheel" | "none";

function Viewer(props: ViewerProps & { backdrop: () => HTMLElement | undefined }) {
  let frame!: HTMLDivElement;
  let box!: HTMLDivElement;
  let details: HTMLDivElement | undefined;

  const last = () => props.images.length - 1;
  const at = () => Math.min(props.index, last());
  const image = createMemo(() => props.images[at()]);
  /** Two pictures in a row may share one file, and each starts over. */
  const turn = createMemo(() => ({ index: at(), src: image()?.src }), {
    equals: (one, other) => one.index === other.index && one.src === other.src,
  });
  const [zoomed, setZoomed] = createSignal<boolean>(() => {
    turn();
    return false;
  });
  /** What came of the picture's file, forgotten when another picture comes. */
  const [loaded, setLoaded] = createSignal<Size | "failed" | undefined>(() => {
    turn();
    return undefined;
  });
  const failed = () => loaded() === "failed";
  /** The picture came after its place stood empty for a while. */
  const [late, setLate] = createSignal<boolean>(() => {
    turn();
    return false;
  });
  let asked = 0;
  function arrive(image: HTMLImageElement) {
    if (loaded()) return;
    if (performance.now() - asked > LATE_MS) setLate(true);
    setLoaded({ width: image.naturalWidth, height: image.naturalHeight });
  }
  const preview = () => {
    const address = image()?.preview;
    return address && !loaded() ? `url(${JSON.stringify(address)})` : undefined;
  };
  const picture = createMemo(
    (): Size | undefined => {
      const size = loaded();
      if (size === "failed") return undefined;
      const { width, height } = image() ?? {};
      return width && height ? { width, height } : size;
    },
    { equals: (one, other) => one?.width === other?.width && one?.height === other?.height },
  );

  // Where the picture is, kept outside the signals since a drag changes it on every frame.
  let ready = false;
  let entered = false;
  let origin: HTMLElement | undefined;
  let shown: Size | undefined;
  let fitted: Size = { width: 0, height: 0 };
  let view = FIT;

  const room = (): Size => ({ width: frame.clientWidth, height: frame.clientHeight });
  /** A place in the window, counted from the middle of the frame. */
  function within(x: number, y: number): Point {
    const { left, top, width, height } = frame.getBoundingClientRect();
    return { x: x - left - width / 2, y: y - top - height / 2 };
  }

  function place(next: View, motion: Motion, clip = "inset(0px round 0px)") {
    view = next;
    box.dataset.motion = motion;
    box.style.translate = `${next.x}px ${next.y}px`;
    box.style.scale = String(next.scale);
    box.style.clipPath = clip;
    box.style.opacity = "";
    setZoomed(next.scale > 1);
  }

  /** Lays the picture over its origin, or fades it where it stands when there is none in view. */
  function leave(motion: Motion) {
    const element = origin?.querySelector("img") ?? origin;
    const rect = element?.getBoundingClientRect();
    if (
      !element ||
      !rect ||
      !inWindow(rect) ||
      !element.checkVisibility({ visibilityProperty: true })
    ) {
      box.dataset.motion = motion;
      box.style.scale = `calc(${view.scale} * var(--pop-${motion === "close" ? "exit" : "enter-large"}))`;
      box.style.opacity = "0";
      return;
    }
    const style = getComputedStyle(element);
    const { width, height } = rect;
    const center = within(rect.left + width / 2, rect.top + height / 2);
    const over = layOver({ ...center, width, height }, fitted, style.objectFit === "cover");
    const corner = Number.parseFloat(style.borderTopLeftRadius) / over.view.scale;
    place(over.view, motion, `inset(${over.cut.y}px ${over.cut.x}px round ${corner}px)`);
  }

  /** Where the picture is right now, which a running zoom has not told yet. */
  function settle() {
    const { left, top, width, height } = box.getBoundingClientRect();
    const scale = width / fitted.width;
    view = { ...within(left + width / 2, top + height / 2), scale };
  }

  /** Gives the picture the size that the frame lets it have. */
  function layOut() {
    if (!ready || !shown) return;
    fitted = fit(shown, room());
    box.style.width = `${fitted.width}px`;
    box.style.height = `${fitted.height}px`;
    const grows = !entered && !reducedMotion();
    entered = true;
    if (!grows) return place(hold(view, fitted, room()), "none");
    leave("none");
    // The picture moves only from a place that it had.
    box.getBoundingClientRect();
    place(FIT, "open");
  }

  const zoom = (scale: number, point: Point, motion: Motion) => {
    if (!shown || !props.open) return;
    place(zoomAt(view, scale, point, { picture: shown, fitted, frame: room() }), motion);
  };
  const toggle = (point: Point, motion: Motion) =>
    zoom(zoomed() || !shown ? 1 : closeUp(shown, fitted), point, motion);
  const MIDDLE: Point = { x: 0, y: 0 };

  function go(step: number) {
    const to = at() + step;
    if (to < 0 || to > last()) return;
    props.onIndexChange(to);
    flush();
    // The last picture has no next button, so the pressed one may be gone.
    const viewer = frame.closest<HTMLElement>("[popover]");
    if (!viewer?.contains(document.activeElement)) viewer?.focus({ preventScroll: true });
  }

  createEffect(
    () => ({
      open: props.open,
      turn: turn(),
      size: picture(),
      late: late(),
      origin: props.origin?.(at()),
    }),
    (next, previous) => {
      const turned = previous !== undefined && next.turn !== previous.turn;
      if (turned) view = FIT;
      // Only the picture that opened the viewer grows, and only if it is there in time.
      if (next.late || turned) entered = true;
      shown = next.size;
      origin = next.origin;
      // Without its picture the box has no size, so one that comes during the exit stays unseen.
      if (!shown) box.style.width = box.style.height = "";
      const placed = box.style.width !== "";
      if (previous && next.open !== previous.open && placed && !reducedMotion()) {
        if (next.open) place(FIT, "open");
        else leave("close");
      } else if (next.open) layOut();
    },
  );

  // The neighbours are there by the time they are asked for.
  const near = createMemo(() => (loaded() ? [at() + 1, at() - 1] : []));
  createEffect(
    () => near().flatMap((index) => props.images[index]?.src ?? []),
    (addresses) => {
      for (const address of addresses) {
        const ahead = new Image();
        ahead.src = address;
        // A picture that fails says so once it is the one shown.
        ahead.decode().catch(() => {});
      }
    },
  );

  onSettled(() => {
    const viewer = frame.closest<HTMLElement>("[popover]")!;
    // It answers once before the first paint, and then whenever the window or the details change.
    const observer = new ResizeObserver(() => {
      ready = true;
      if (props.open) layOut();
    });
    observer.observe(frame);

    /** A menu or a question over the viewer keeps what happens in it. */
    const isOurs = (target: EventTarget | null) =>
      target instanceof Element && target.closest("[popover]") === viewer;

    const keys: Record<string, () => void> = {
      ArrowLeft: () => go(-1),
      ArrowRight: () => go(1),
      "+": () => zoom(view.scale * 1.5, MIDDLE, "none"),
      "=": () => zoom(view.scale * 1.5, MIDDLE, "none"),
      "-": () => zoom(view.scale / 1.5, MIDDLE, "none"),
      "0": () => zoom(1, MIDDLE, "none"),
      ArrowUp: () => pan(0, 80),
      ArrowDown: () => pan(0, -80),
      "Shift+ArrowLeft": () => pan(80, 0),
      "Shift+ArrowRight": () => pan(-80, 0),
    };
    const pan = (x: number, y: number) =>
      place(hold({ ...view, x: view.x + x, y: view.y + y }, fitted, room()), "none");
    function press(event: KeyboardEvent) {
      if (props.onDelete && props.open && pressesDelete(event, viewer)) {
        event.preventDefault();
        return props.onDelete();
      }
      if (event.defaultPrevented || event.ctrlKey || event.altKey || event.metaKey) return;
      if (!props.open || !isOurs(event.target)) return;
      if (event.target instanceof Element && event.target.closest("input, textarea")) return;
      const arrow = event.shiftKey && event.key.startsWith("Arrow");
      const run = keys[(arrow ? "Shift+" : "") + event.key];
      if (!run) return;
      event.preventDefault();
      run();
    }

    function wheel(event: WheelEvent) {
      const { target } = event;
      if (target !== props.backdrop() && !isOurs(target)) return;
      if (target instanceof Node && details?.contains(target)) return;
      event.preventDefault();
      if (!shown) return;
      // A pinch on a touchpad comes as small steps with Ctrl held.
      const notch = isNotch(event);
      if (!notch) settle();
      const speed = event.ctrlKey && !notch ? 0.01 : 0.002;
      zoom(
        view.scale * Math.exp(-event.deltaY * speed),
        within(event.clientX, event.clientY),
        notch ? "wheel" : "none",
      );
    }
    viewer.addEventListener("keydown", press);
    window.addEventListener("wheel", wheel, { passive: false });
    return () => {
      observer.disconnect();
      window.removeEventListener("wheel", wheel);
    };
  });

  /** The pointer's last place while it holds the picture, and whether it has moved it. */
  let held: Point | undefined;
  let moved = false;
  function grab(event: PointerEvent) {
    moved = false;
    if (event.button !== 0) return;
    held = { x: event.clientX, y: event.clientY };
    box.setPointerCapture(event.pointerId);
  }
  function drag(event: PointerEvent) {
    if (!held || !props.open) return;
    const by = { x: event.clientX - held.x, y: event.clientY - held.y };
    if (!moved) {
      if (Math.hypot(by.x, by.y) < 4) return;
      moved = true;
      if (zoomed()) {
        settle();
        box.dataset.held = "";
      }
    }
    held = { x: event.clientX, y: event.clientY };
    if (!zoomed()) return;
    place(hold({ ...view, x: view.x + by.x, y: view.y + by.y }, fitted, room()), "none");
  }
  function release() {
    held = undefined;
    delete box.dataset.held;
  }

  return (
    <div class={styles.layout}>
      <div ref={(element) => (frame = element)} class={styles.frame}>
        <div
          ref={(element) => (box = element)}
          class={styles.box}
          data-empty={picture() ? undefined : ""}
          style={{ "background-image": preview() }}
          data-zoomed={zoomed() ? "" : undefined}
          onPointerDown={grab}
          onPointerMove={drag}
          onPointerUp={release}
          onPointerCancel={release}
          onClick={(event) => {
            // The second press of a double click would undo the first.
            if (moved || event.detail > 1) return;
            toggle(within(event.clientX, event.clientY), "zoom");
          }}
        >
          <Show when={turn()} keyed>
            {(own) => (
              <img
                ref={(element) => {
                  asked = performance.now();
                  // It has its address only after this, and one that the page holds already is
                  // complete then.
                  queueMicrotask(() => {
                    if (own === turn() && element.complete && element.naturalWidth) arrive(element);
                  });
                }}
                class={styles.image}
                src={own.src}
                alt={image()?.alt}
                data-loading={loaded() ? undefined : ""}
                data-late={late() ? "" : undefined}
                // The next picture takes the place of the last one without a blank between them.
                decoding="sync"
                draggable="false"
                // A picture that is gone by now still tells when it ends.
                onLoad={(event) => own === turn() && arrive(event.currentTarget)}
                onError={() => own === turn() && setLoaded("failed")}
              />
            )}
          </Show>
        </div>
        <Show when={turn().src && !loaded()}>
          <span class={styles.wait} role="status" aria-label="이미지 불러오는 중">
            <Icon name="loading" size={28} />
          </span>
        </Show>
        <Show when={failed()}>
          <p class={styles.failed} role="status">
            <Icon name="fileMissing" size={36} />
            이미지를 불러오지 못했어요.
          </p>
        </Show>
      </div>
      <Show when={at() > 0}>
        <span class={styles.previous}>
          <IconButton
            icon="chevronLeft"
            label="이전 이미지"
            keys="←"
            variant="glass"
            size="lg"
            onClick={() => go(-1)}
          />
        </span>
      </Show>
      <Show when={at() < last()}>
        <span class={styles.next}>
          <IconButton
            icon="chevronRight"
            label="다음 이미지"
            keys="→"
            variant="glass"
            size="lg"
            onClick={() => go(1)}
          />
        </span>
      </Show>
      <div class={styles.bar}>
        <Show when={last() > 0}>
          <p class={styles.counter} aria-live="polite">
            {at() + 1} / {last() + 1}
          </p>
        </Show>
        <div class={styles.actions}>
          {props.actions}
          <IconButton
            icon={zoomed() ? "zoomOut" : "zoomIn"}
            label={zoomed() ? "창에 맞추기" : "확대"}
            variant="glass"
            size="lg"
            disabled={failed()}
            onClick={() => toggle(MIDDLE, "zoom")}
          />
          <DialogClose
            render={(close) => (
              <IconButton
                {...close}
                icon="close"
                label="닫기"
                keys="Esc"
                variant="glass"
                size="lg"
              />
            )}
          />
        </div>
      </div>
      <Show when={props.details}>
        {(content) => (
          <div
            ref={(element) => (details = element)}
            class={styles.details}
            data-hidden={zoomed() ? "" : undefined}
          >
            {content()}
          </div>
        )}
      </Show>
    </div>
  );
}

const inWindow = ({ left, top, right, bottom, width }: DOMRect) =>
  width > 0 && right > 0 && bottom > 0 && left < innerWidth && top < innerHeight;

const reducedMotion = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
