const PREFIX = "data:image/png;base64,";

/** The PNG in the data URL that YouTube's player gave for its frame. Throws where it gave none. */
export function pngOf(url: unknown): Blob {
  if (typeof url !== "string" || !url.startsWith(PREFIX)) throw new Error("no frame");
  const bytes = Uint8Array.from(atob(url.slice(PREFIX.length)), (byte) => byte.charCodeAt(0));
  return new Blob([bytes], { type: "image/png" });
}
