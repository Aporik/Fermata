import { toast } from "@ui-sdk/solid/toast";
import { createStore } from "solid-js";
import { confirm } from "../../ui/components/dialog";
import * as fixtures from "./fixtures";
import type { Channel, Playlist, Video } from "./fixtures";

/** What every draft reads and changes. Nothing outlives the page. */
export const [library, setLibrary] = createStore({
  channels: fixtures.channels,
  videos: fixtures.videos,
  playlists: fixtures.playlists,
  /** Ids of the videos in the multiview, in order. */
  multiview: [] as string[],
});

const byId =
  (id: string) =>
  (item: { id: string }): boolean =>
    item.id === id;

export const findChannel = (id: string) => library.channels.find(byId(id))!;
export const findVideo = (id: string) => library.videos.find(byId(id))!;
export const findPlaylist = (id: string) => library.playlists.find(byId(id))!;
export const registeredChannels = () => library.channels.filter((channel) => channel.registered);
export const ownPlaylists = () => library.playlists.filter((playlist) => !playlist.channelId);
export const playlistVideos = (playlist: Playlist) =>
  playlist.items.map((item) => findVideo(item.videoId));

/** Tags of a kind of video. Each kind has its own. */
export const tagsOf = (kind: Video["kind"]) => [
  ...new Set(library.videos.filter((video) => video.kind === kind).flatMap((video) => video.tags)),
];

export const statusOf = (video: Video) => video.broadcast?.state ?? video.status;

/** Whether the channel uploaded the video or takes part in it. */
export const takesPart = (video: Video, channelId: string) =>
  video.channelId === channelId || video.collaborators.includes(channelId);

function setVideo(id: string, values: Partial<Video>) {
  setLibrary((draft) => void Object.assign(draft.videos.find(byId(id))!, values));
}

/** Leaves what stays in place. */
export function setVideoList(id: string, key: "tags" | "collaborators", values: string[]) {
  setLibrary((draft) => {
    const list = draft.videos.find(byId(id))![key];
    const gone = list.filter((old) => !values.includes(old));
    for (const old of gone) list.splice(list.indexOf(old), 1);
    for (const value of values) if (!list.includes(value)) list.push(value);
  });
}

// Every action says what it did, and offers a way back when nothing is lost.

export function hide(ids: string[]) {
  for (const id of ids) setVideo(id, { hidden: true });
  toast.success(`영상 ${ids.length}개를 목록에서 숨겼어요.`, {
    action: { label: "되돌리기", onAction: () => unhide(ids) },
  });
}

export function unhide(ids: string[]) {
  for (const id of ids) setVideo(id, { hidden: false });
}

export function download(ids: string[]) {
  for (const id of ids) setVideo(id, { status: "queued" });
  toast.info(`영상 ${ids.length}개를 받을 차례에 넣었어요.`);
}

/** About 70 MB a minute. */
function formatSize(videos: Video[]) {
  const megabytes = videos.reduce((total, video) => total + video.durationSeconds * 1.2, 0);
  return megabytes >= 1000 ? `${(megabytes / 1000).toFixed(1)}GB` : `${Math.ceil(megabytes)}MB`;
}

/** Resolves `true` when the user agreed and the files are gone. */
export async function deleteFiles(ids: string[]) {
  const saved = ids.map(findVideo).filter((video) => video.savedOn);
  const agreed = await confirm({
    title: ids.length === 1 ? "이 영상을 삭제할까요?" : `영상 ${ids.length}개를 삭제할까요?`,
    description: "보존한 파일이 사라지고 되돌릴 수 없어요. 원본이 남아 있으면 다시 받을 수 있어요.",
    detail: `파일 크기 ${formatSize(saved)}`,
    confirmLabel: "삭제",
    danger: true,
  });
  if (!agreed) return false;
  for (const id of ids) setVideo(id, { savedOn: undefined, status: undefined });
  toast.success(`영상 ${ids.length}개를 삭제했어요.`);
  return true;
}

export function toggleMultiview(id: string) {
  const inside = library.multiview.includes(id);
  setLibrary((draft) => {
    if (inside) draft.multiview.splice(draft.multiview.indexOf(id), 1);
    else draft.multiview.push(id);
  });
}

const today = "2026-12-13";

export const isIn = (playlist: Playlist, videoId: string) =>
  playlist.items.some((item) => item.videoId === videoId);

/** Puts the videos at the end. The ones that are already there stay where they are. */
export function addToPlaylist(playlistId: string, videoIds: string[]) {
  setLibrary((draft) => {
    const { items } = draft.playlists.find(byId(playlistId))!;
    for (const videoId of videoIds) {
      if (!items.some((item) => item.videoId === videoId)) items.push({ videoId, addedOn: today });
    }
  });
}

export function removeFromPlaylist(playlistId: string, videoId: string) {
  setLibrary((draft) => {
    const { items } = draft.playlists.find(byId(playlistId))!;
    items.splice(
      items.findIndex((item) => item.videoId === videoId),
      1,
    );
  });
}

/** For a menu, which closes. A check box shows the same change by itself. */
export function takeOutOfPlaylist(playlistId: string, videoId: string) {
  const { items, name } = findPlaylist(playlistId);
  const index = items.findIndex((item) => item.videoId === videoId);
  const item = { ...items[index] };
  removeFromPlaylist(playlistId, videoId);
  toast.success("재생목록에서 제거했어요.", {
    description: name,
    action: {
      label: "되돌리기",
      onAction: () =>
        setLibrary((draft) => {
          draft.playlists.find(byId(playlistId))?.items.splice(index, 0, item);
        }),
    },
  });
}

export function movePlaylistItem(playlistId: string, from: number, to: number) {
  setLibrary((draft) => {
    const { items } = draft.playlists.find(byId(playlistId))!;
    items.splice(to, 0, ...items.splice(from, 1));
  });
}

let created = 0;

export function createPlaylist(name: string, videoIds: string[] = []) {
  const id = `new-${++created}`;
  const items = videoIds.map((videoId) => ({ videoId, addedOn: today }));
  setLibrary((draft) => void draft.playlists.push({ id, name, items }));
  return id;
}

export function renamePlaylist(id: string, name: string) {
  setLibrary((draft) => void (draft.playlists.find(byId(id))!.name = name));
}

export async function deletePlaylist(id: string) {
  const agreed = await confirm({
    title: `“${findPlaylist(id).name}” 재생목록을 삭제할까요?`,
    description: "재생목록만 사라지고 영상은 그대로 남아요.",
    confirmLabel: "삭제",
    danger: true,
  });
  if (agreed) {
    setLibrary((draft) => {
      draft.playlists.splice(draft.playlists.findIndex(byId(id)), 1);
    });
  }
  return agreed;
}

/** Takes a known channel into the sidebar. Its videos are still to come. */
export function registerChannel(id: string) {
  setLibrary((draft) => {
    Object.assign(draft.channels.find(byId(id))!, {
      registered: true,
      automatic: true,
      status: "collecting",
    } satisfies Partial<Channel>);
  });
}

export async function removeChannel(id: string) {
  const own = library.videos.filter((video) => video.channelId === id);
  const agreed = await confirm({
    title: `“${findChannel(id).name}” 채널을 삭제할까요?`,
    description: "보존한 영상, 게시글, 메모가 모두 사라지고 되돌릴 수 없어요.",
    detail: `영상 ${own.length}개 · 파일 크기 ${formatSize(own.filter((video) => video.savedOn))}`,
    confirmLabel: "채널 삭제",
    danger: true,
  });
  if (agreed) setLibrary((draft) => void (draft.channels.find(byId(id))!.registered = false));
  return agreed;
}
