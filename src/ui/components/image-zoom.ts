/** The geometry of `ImageViewer`, apart from the page. */

export interface Size {
  width: number;
  height: number;
}

/** Counted from the middle of the frame that holds the picture. */
export interface Point {
  x: number;
  y: number;
}

/** Where the picture's middle lies, and how large it is beside its fitted size. */
export interface View extends Point {
  scale: number;
}

/** The whole picture in the middle of its frame. */
export const FIT: View = { x: 0, y: 0, scale: 1 };

/** How far the wheel goes past the picture's own size. */
const CLOSEST = 4;

/** The size at which the whole picture shows, never above its own. */
export function fit(picture: Size, frame: Size): Size {
  const scale = Math.min(1, frame.width / picture.width, frame.height / picture.height);
  return { width: picture.width * scale, height: picture.height * scale };
}

/** What a press zooms to: the picture's own size, or twice that when it already shows so. */
export function closeUp(picture: Size, fitted: Size) {
  const own = picture.width / fitted.width;
  return own > 1 ? own : 2;
}

/** Keeps a picture that is larger than its frame from leaving a gap, and a smaller one centered. */
export function hold(view: View, fitted: Size, frame: Size): View {
  const within = (at: number, length: number, room: number) => {
    const reach = Math.max(0, (length * view.scale - room) / 2);
    return Math.min(Math.max(at, -reach), reach);
  };
  return {
    x: within(view.x, fitted.width, frame.width),
    y: within(view.y, fitted.height, frame.height),
    scale: view.scale,
  };
}

/** Zooms to `scale` with what lies under `point` staying there. */
export function zoomAt(
  view: View,
  scale: number,
  point: Point,
  { picture, fitted, frame }: { picture: Size; fitted: Size; frame: Size },
): View {
  const next = Math.min(scale, (CLOSEST * picture.width) / fitted.width);
  if (next <= 1.001) return FIT;
  const grown = next / view.scale;
  return hold(
    {
      x: point.x - (point.x - view.x) * grown,
      y: point.y - (point.y - view.y) * grown,
      scale: next,
    },
    fitted,
    frame,
  );
}

/**
 * Lays the picture over a box on the page. A box that crops its picture takes the picture's middle,
 * and `cut` is what each side loses, in pixels of the fitted size.
 */
export function layOver(
  box: Point & Size,
  fitted: Size,
  crops: boolean,
): { view: View; cut: Point } {
  const scales = [box.width / fitted.width, box.height / fitted.height];
  const scale = crops ? Math.max(...scales) : Math.min(...scales);
  return {
    view: { x: box.x, y: box.y, scale },
    cut: {
      x: Math.max(0, (fitted.width - box.width / scale) / 2),
      y: Math.max(0, (fitted.height - box.height / scale) / 2),
    },
  };
}
