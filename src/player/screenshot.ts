import type { Engine } from "./engine";

/**
 * Copies the engine's frame as a PNG at the source's size, whatever size the player shows it at,
 * and hands it to `save` with the seconds it was at. `save` runs before any wait, so what it reads
 * of the page is still what the frame shows. `undefined` without a picture.
 */
export async function takeScreenshot(
  engine: Pick<Engine, "picture" | "position">,
  save: (png: Promise<Blob>, seconds: number) => Promise<void>,
): Promise<"done" | "notSaved" | "notCopied" | undefined> {
  const element = engine.picture;
  if (!element?.videoWidth) return undefined;
  const canvas = document.createElement("canvas");
  canvas.width = element.videoWidth;
  canvas.height = element.videoHeight;
  canvas.getContext("2d")?.drawImage(element, 0, 0);
  const png = new Promise<Blob>((resolve, reject) =>
    canvas.toBlob((blob) => (blob ? resolve(blob) : reject(new Error("no frame"))), "image/png"),
  );
  const saved = save(png, engine.position);
  // Also before any wait, while the click still counts for the clipboard.
  const copied = navigator.clipboard.write([new ClipboardItem({ "image/png": png })]);
  const [file, copy] = await Promise.allSettled([saved, copied]);
  if (file.status === "rejected") return "notSaved";
  return copy.status === "rejected" ? "notCopied" : "done";
}
