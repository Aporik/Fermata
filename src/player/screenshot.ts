import type { Engine } from "./engine";

/**
 * Hands the engine's frame to `save` with the seconds it was at, and copies it. `save` runs before
 * any wait, so what it reads of the page is still what the frame shows. `undefined` without a
 * frame.
 */
export async function takeScreenshot(
  engine: Pick<Engine, "frame" | "position">,
  save: (png: Promise<Blob>, seconds: number) => Promise<void>,
): Promise<"done" | "notSaved" | "notCopied" | undefined> {
  const png = engine.frame?.();
  if (!png) return undefined;
  const saved = save(png, engine.position);
  // Also before any wait, while the click still counts for the clipboard.
  const copied = navigator.clipboard.write([new ClipboardItem({ "image/png": png })]);
  const [file, copy] = await Promise.allSettled([saved, copied]);
  if (file.status === "rejected") return "notSaved";
  return copy.status === "rejected" ? "notCopied" : "done";
}
