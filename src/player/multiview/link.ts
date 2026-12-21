const VIDEO = /^[\w-]{11}$/;
const HOSTS = ["youtube.com", "www.youtube.com", "m.youtube.com", "music.youtube.com"];
const PATH = /^\/(?:live|shorts|embed)\/([^/]+)\/?$/;

/** The ID of the YouTube video that `text` links to, with or without `https://`. */
export function linkedVideo(text: string): string | undefined {
  const url = URL.parse(/^https?:\/\//i.test(text) ? text : `https://${text}`);
  if (!url) return undefined;
  let id: string | null | undefined;
  if (url.hostname === "youtu.be") id = url.pathname.slice(1);
  else if (HOSTS.includes(url.hostname))
    id = url.pathname === "/watch" ? url.searchParams.get("v") : PATH.exec(url.pathname)?.[1];
  return id && VIDEO.test(id) ? id : undefined;
}
