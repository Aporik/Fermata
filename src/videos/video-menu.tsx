import type { JSX } from "@solidjs/web";
import { createMemo, createSignal, onCleanup, Show, useContext } from "solid-js";
import { offersChat, SaveMenuItems } from "../downloads/save-menu";
import { singingInput, SingingMenuItem, type Request } from "../downloads/singing";
import { itemStep } from "../downloads/step";
import { TranscriptMenuItem, Transcripts } from "../downloads/transcripts";
import { isOpen } from "../live/describe";
import { SaveToCollectionSub } from "../organize/menu-items";
import { fail, useOrganizer } from "../organize/organizer";
import { MultiviewMenuItem } from "../player/multiview/menu-item";
import { IconButton } from "../ui/components/button";
import { MenuItem, MenuSeparator, MenuSub } from "../ui/components/menu";
import { Videos, type Video } from "./video-actions";

/**
 * The menu of a video, the same wherever it is listed: getting it, then its data and opening it
 * elsewhere, then the lists it is in, where the `children` take it out of the one that shows it,
 * and last deleting its files. What a person rarely needs is one level down.
 */
export function VideoMenuItems(props: {
  video: Video;
  /** Leaves out `재생목록에 저장`, where it has a button of its own. */
  withoutPlaylists?: boolean;
  /** The version singing is analyzed on, in place of the representative. */
  version?: Request["version"];
  /** What only this screen does with the video, after its analyses. */
  own?: JSX.Element;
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
  const source = useContext(Transcripts);
  // The menu mounts its items when it opens, so these read only then.
  const results = createMemo(() => source?.itemResults(props.video.id));
  const inputs = createMemo(() => source?.singingInputs(props.video.id));
  const open = () =>
    void videos.open(props.video.id).catch((error) => fail(error, "열지 못했어요."));
  const reveal = () =>
    void videos.reveal(props.video.id).catch((error) => fail(error, "폴더를 열지 못했어요."));
  const browse = (video: string) =>
    void videos.browse(video).catch((error) => fail(error, "YouTube를 열지 못했어요."));
  const singing = () => (
    <SingingMenuItem
      item={props.video.id}
      title={props.video.title}
      version={props.version}
      analyzed={!!singingInput(inputs() ?? [], props.version)?.result}
    />
  );
  const folder = () => (
    <MenuItem icon="folder" onSelect={reveal}>
      폴더 열기
    </MenuItem>
  );
  return (
    <>
      <Show when={saved()}>
        <MultiviewMenuItem item={props.video.id} title={props.video.title} />
      </Show>
      <Show when={!props.withoutPlaylists}>
        <SaveToCollectionSub organizer={organizer} items={[props.video.id]} />
      </Show>
      <Show when={props.video.youtube !== null}>
        <SaveItems video={props.video} chatSaved={results()?.chat} />
      </Show>
      <Show when={saved() || !props.withoutPlaylists || props.video.youtube !== null}>
        <MenuSeparator />
      </Show>
      <Show when={analyzable()}>
        <Show when={saved()} fallback={singing()}>
          <MenuSub icon="analysis" label="분석">
            {singing()}
            <TranscriptMenuItem item={props.video.id} generated={results()?.transcript} />
          </MenuSub>
        </Show>
      </Show>
      {props.own}
      <Show when={saved() || props.video.youtube !== null} fallback={folder()}>
        <MenuSub icon="external" label="다른 곳에서 열기">
          <Show when={saved()}>
            <MenuItem icon="play" onSelect={open}>
              기본 플레이어로 열기
            </MenuItem>
          </Show>
          {folder()}
          <Show when={props.video.youtube}>
            {(video) => (
              <MenuItem icon="youtube" onSelect={() => browse(video())}>
                YouTube에서 열기
              </MenuItem>
            )}
          </Show>
        </MenuSub>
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
        <MenuSeparator />
        <MenuItem icon="trash" danger onSelect={() => void videos.deletion.ask([props.video])}>
          삭제
        </MenuItem>
      </Show>
    </>
  );
}

/** Saves a YouTube video, or stops the step that saves it now, as its badge shows it. */
function SaveItems(props: { video: Video; chatSaved: boolean | undefined }) {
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
          saved={props.video.media !== "metadataOnly"}
          chat={offersChat(props.video.broadcast, job())}
          chatSaved={props.chatSaved}
          promoting={promoting() && step()?.status === "downloading"}
          onSave={(quality) => downloads.save(item(), quality)}
          onSaveChat={() => downloads.saveChat(item())}
          cancelLabel={download() ? "다운로드 취소" : "채팅 다운로드 취소"}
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
