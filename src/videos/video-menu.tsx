import type { JSX } from "@solidjs/web";
import { createSignal, onCleanup, Show, useContext } from "solid-js";
import { offersChat, SaveMenuItems } from "../downloads/save-menu";
import { SingingMenuItem, type Request } from "../downloads/singing";
import { itemStep } from "../downloads/step";
import { TranscriptMenuItem } from "../downloads/transcripts";
import { isOpen } from "../live/describe";
import { SaveToCollectionSub } from "../organize/menu-items";
import { fail, useOrganizer } from "../organize/organizer";
import { MultiviewMenuItem } from "../player/multiview/menu-item";
import { IconButton } from "../ui/components/button";
import { MenuItem, MenuSeparator } from "../ui/components/menu";
import { Videos, type Video } from "./video-actions";

/**
 * The menu of a video, the same wherever it is listed: getting it, its data, opening it elsewhere,
 * then the lists it is in, where the `children` take it out of the one that shows it, and deleting
 * its files.
 */
export function VideoMenuItems(props: {
  video: Video;
  /** Leaves out `재생목록에 저장`, where it has a button of its own. */
  withoutPlaylists?: boolean;
  /** The version singing is analyzed on, in place of the representative. */
  version?: Request["version"];
  /** More of the video's own data. */
  data?: JSX.Element;
  children?: JSX.Element;
}) {
  const videos = useContext(Videos);
  const organizer = useOrganizer();
  const saved = () => props.video.media === "saved";
  const hidden = () => videos.hidden.has(props.video.id);
  const analyzable = () =>
    props.video.media !== "metadataOnly" ||
    (props.video.youtube !== null &&
      !props.video.airing &&
      !isOpen(videos.live.recording(props.video.id)));
  const open = () =>
    void videos.open(props.video.id).catch((error) => fail(error, "열지 못했어요."));
  const reveal = () =>
    void videos.reveal(props.video.id).catch((error) => fail(error, "폴더를 열지 못했어요."));
  const browse = (video: string) =>
    void videos.browse(video).catch((error) => fail(error, "YouTube를 열지 못했어요."));
  return (
    <>
      <Show when={saved()}>
        <MultiviewMenuItem item={props.video.id} title={props.video.title} />
      </Show>
      <Show when={!props.withoutPlaylists}>
        <SaveToCollectionSub organizer={organizer} items={[props.video.id]} />
      </Show>
      <Show when={props.video.youtube !== null}>
        <SaveItems video={props.video} />
      </Show>
      <Show when={saved() || !props.withoutPlaylists || props.video.youtube !== null}>
        <MenuSeparator />
      </Show>
      <Show when={analyzable()}>
        <SingingMenuItem item={props.video.id} title={props.video.title} version={props.version} />
        <Show when={saved()}>
          <TranscriptMenuItem item={props.video.id} />
        </Show>
      </Show>
      {props.data}
      <Show when={analyzable() || "data" in props}>
        <MenuSeparator />
      </Show>
      <Show when={saved()}>
        <MenuItem icon="play" onSelect={open}>
          기본 플레이어로 열기
        </MenuItem>
      </Show>
      <MenuItem icon="folder" onSelect={reveal}>
        폴더 열기
      </MenuItem>
      <Show when={props.video.youtube}>
        {(video) => (
          <MenuItem icon="youtube" onSelect={() => browse(video())}>
            YouTube에서 열기
          </MenuItem>
        )}
      </Show>
      <MenuSeparator />
      <MenuItem
        icon={hidden() ? "show" : "hide"}
        onSelect={() => videos.hidden.set([props.video.id], !hidden())}
      >
        {hidden() ? "다시 보이기" : "숨기기"}
      </MenuItem>
      {props.children}
      <Show when={saved()}>
        <MenuItem icon="trash" danger onSelect={() => void videos.deletion.ask([props.video])}>
          삭제
        </MenuItem>
      </Show>
    </>
  );
}

/** Saves a YouTube video, or stops the step that saves it now, as its badge shows it. */
function SaveItems(props: { video: Video }) {
  const { downloads, live } = useContext(Videos);
  const item = () => props.video.id;
  const step = () => itemStep(downloads, live, item());
  const promoting = () => step()?.from === "promotion";
  const download = () => (promoting() ? undefined : downloads.status(item()));
  // The chat replay runs after the save ended.
  const job = () => download() ?? downloads.chat(item());
  return (
    <Show
      when={step()?.from === "recording" && step()?.cancel}
      fallback={
        <SaveMenuItems
          status={job()}
          chat={offersChat(props.video.broadcast, job())}
          promoting={promoting() && step()?.status !== "queued"}
          onSave={(quality) => downloads.save(item(), quality)}
          onSaveChat={() => downloads.saveChat(item())}
          onCancel={() => (download() ? downloads.cancel(item()) : downloads.cancelChat(item()))}
        />
      }
    >
      {(cancel) => (
        <MenuItem
          icon="close"
          disabled={cancel().disabled}
          onSelect={() => downloads.cancel(item())}
        >
          {cancel().label}
        </MenuItem>
      )}
    </Show>
  );
}

/** How long the button says the link was copied. */
const COPIED_MS = 1400;

/** Copies the video's YouTube address, without the time. */
export function CopyLinkButton(props: { video: string }) {
  const [copied, setCopied] = createSignal(false);
  let timer: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => clearTimeout(timer));
  async function copy() {
    try {
      await navigator.clipboard.writeText(`https://www.youtube.com/watch?v=${props.video}`);
    } catch (error) {
      fail(error, "복사하지 못했어요.");
      return;
    }
    setCopied(true);
    clearTimeout(timer);
    timer = setTimeout(() => setCopied(false), COPIED_MS);
  }
  return (
    <IconButton
      icon={copied() ? "check" : "link"}
      label="링크 복사"
      hint={copied() ? "복사됨" : undefined}
      shape="tool"
      onClick={() => void copy()}
    />
  );
}
