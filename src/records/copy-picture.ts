import { toast } from "@ui-sdk/solid/toast";
import { toastError } from "../ui/components/error-text";

/** The picture at `src` as a PNG. The page may not fetch it, so a canvas reads it. */
async function pngOf(src: string) {
  const image = new Image();
  image.crossOrigin = "anonymous";
  image.src = src;
  await image.decode();
  const canvas = document.createElement("canvas");
  canvas.width = image.naturalWidth;
  canvas.height = image.naturalHeight;
  canvas.getContext("2d")?.drawImage(image, 0, 0);
  return new Promise<Blob>((resolve, reject) =>
    canvas.toBlob((blob) => (blob ? resolve(blob) : reject(new Error("no picture"))), "image/png"),
  );
}

/** Copies the picture at `src`, and says so. */
export async function copyPicture(src: string) {
  try {
    // Written before any wait, while the click still counts for the clipboard.
    await navigator.clipboard.write([new ClipboardItem({ "image/png": pngOf(src) })]);
    toast.success("이미지를 복사했어요.");
  } catch (error) {
    toastError("이미지를 복사하지 못했어요.", error);
  }
}
