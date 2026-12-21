const VIDEO = /^[\w-]{11}$/;
const HOSTS = [
  "youtube.com",
  "www.youtube.com",
  "m.youtube.com",
  "music.youtube.com",
  "www.youtube-nocookie.com",
];
const PATH = /^\/(?:live|shorts|embed)\/([^/]+)\/?$/;

/** The ID of the YouTube video that `text` links to, with or without `https://`. */
export function linkedVideo(text: string): string | undefined {
  const url = URL.parse(/^https?:\/\//i.test(text) ? text : `https://${text}`);
  if (!url) return undefined;
  let id: string | null | undefined;
  if (/^(www\.)?youtu\.be$/.test(url.hostname)) id = url.pathname.split("/")[1];
  else if (HOSTS.includes(url.hostname))
    id = /^\/watch\/?$/.test(url.pathname)
      ? url.searchParams.get("v")
      : PATH.exec(url.pathname)?.[1];
  return id && VIDEO.test(id) ? id : undefined;
}
