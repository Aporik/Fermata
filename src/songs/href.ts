/** The song page of the song `key`. */
export function songHref(key: string) {
  return `#songs/${encodeURIComponent(key)}`;
}
