import { createMemo, createSignal, onSettled, Show } from "solid-js";
import type { Clip, ExportMode, ItemId } from "../desktop/bindings";
import { clipHref } from "../organize/moments";
import { fail, type Organizer } from "../organize/organizer";
import { RenameDialog } from "../organize/rename-dialog";
import { exportAll } from "../player/clips/export";
import type { PlayerSource } from "../player/source";
import { IconButton } from "../ui/components/button";
import { confirm } from "../ui/components/dialog";
import { Empty } from "../ui/components/empty";
import { Menu, MenuItem, MenuSeparator, MenuSub } from "../ui/components/menu";
import { formatClock } from "../ui/format";
import { createKept } from "../ui/layout/kept-scroll";
import { BAR_COVERS } from "../ui/layout/list-bar";
import { VideoCard } from "../ui/layout/video-card";
import { VideoGridSkeleton } from "../ui/layout/video-grid";
import type { ListControls } from "../ui/layout/grid-keys";
import { VirtualGrid } from "../ui/layout/virtual-grid";
import { ClipViewer } from "./clip-viewer";
import { RecordArea, RecordAreaSkeleton, type Narrow } from "./record-area";
import { lengthOf, sortClips, titleOf, type ClipSort, type ItemClip } from "./view";

const sorts: { value: ClipSort; label: string }[] = [
  { value: "newest", label: "최신순" },
  { value: "oldest", label: "오래된순" },
  { value: "name", label: "이름순" },
  { value: "longest", label: "긴 순" },
];

const keyOf = ({ clip }: ItemClip) => clip.id;
/** Playing and exporting read the saved media. */
const plays = ({ item }: ItemClip) => item?.media === "saved";
const pictured = (found: ItemClip) => plays(found) && found.video;

/** The length as the player counts it, where a clip under a second still lasts one. */
const badgeOf = ({ clip }: ItemClip) => formatClock(Math.max(lengthOf(clip), 1));

/** The person's clips, each with a frame and the length of its own. */
export function Clips(props: {
  /** What the search and the channel leave. */
  clips: ItemClip[];
  /** How many there are without them. */
  total: number;
  narrow: Narrow;
  organizer: Organizer;
  player: PlayerSource;
  /** The clips of an item after an edit here. */
  onSaved: (item: ItemId, clips: Clip[]) => void;
}) {
  const [sort, setSort] = createKept<ClipSort>("records clips sort", "newest");
  const [renaming, setRenaming] = createSignal<ItemClip>();
  const [viewed, setViewed] = createSignal<string>();
  const [open, setOpen] = createSignal(false);
  let list: ListControls | undefined;
  const shown = createMemo(() => sortClips(props.clips, sort()));
  const current = () => shown().find((found) => keyOf(found) === viewed());
  /** What the viewer steps through. */
  const playable = createMemo(() => shown().filter(plays));
  function neighbor(step: number) {
    const at = playable().findIndex((found) => keyOf(found) === viewed());
    const next = at < 0 ? undefined : playable()[at + step];
    return (
      next &&
      (() => {
        // The grid follows, so the viewer closes into the clip that it shows.
        list?.reveal(keyOf(next));
        setViewed(keyOf(next));
      })
    );
  }

  /** The clip whose video was last asked for, which alone may still move the page. */
  let opening: Clip | undefined;
  onSettled(() => () => (opening = undefined));
  async function watch({ id, clip }: ItemClip) {
    opening = clip;
    try {
      const place = await props.player.placeClip(id, clip.id);
      if (opening === clip) location.hash = clipHref(id, place);
    } catch (error) {
      if (opening === clip) fail(error, "클립을 열지 못했어요.");
    }
  }

  function rename({ id, clip }: ItemClip, name: string) {
    props.organizer
      .enqueue(() => props.organizer.source().saveClip(id, { ...clip, name }))
      .then((saved) => props.onSaved(id, saved.clips), fail);
  }

  /**
   * Asks first, since a deleted clip cannot come back. `onGone` runs once a clip is gone and before
   * the list drops it. Resolves whether all of them are gone.
   */
  async function remove(clips: ItemClip[], onGone?: () => void) {
    const [first] = clips;
    if (!first) return false;
    const agreed = await confirm({
      title:
        clips.length === 1
          ? `'${first.clip.name}' 클립을 삭제할까요?`
          : `클립 ${clips.length}개를 삭제할까요?`,
      description: "삭제한 클립은 되돌릴 수 없어요.",
      items: clips.length === 1 ? undefined : clips.map(({ clip }) => clip.name),
      confirmLabel: "삭제",
      danger: true,
    });
    if (!agreed) return false;
    try {
      for (const { id, clip } of clips) {
        const saved = await props.organizer.enqueue(() =>
          props.organizer.source().deleteClip(id, clip.id),
        );
        onGone?.();
        props.onSaved(id, saved.clips);
      }
      return true;
    } catch (error) {
      fail(error);
      return false;
    }
  }

  function write(clips: ItemClip[], mode: ExportMode) {
    const has = mode === "sound" ? plays : pictured;
    return exportAll({
      source: props.player,
      mode,
      exports: clips.filter(has).map(({ id, clip }) => ({
        item: id,
        target: { kind: "clip", id: clip.id },
        name: clip.name,
      })),
      left: clips.filter((found) => !has(found)).map(({ clip }) => clip.name),
    });
  }

  /** Changing a clip, which its card and its viewer both offer. */
  const edits = (found: ItemClip, onDelete: () => void) => (
    <>
      <MenuItem icon="edit" onSelect={() => setRenaming(found)}>
        이름 변경
      </MenuItem>
      <MenuSub icon="download" label="내보내기" disabled={!plays(found)}>
        <ExportItems clips={[found]} onExport={(mode) => void write([found], mode)} />
      </MenuSub>
      <MenuSeparator />
      <MenuItem icon="trash" danger onSelect={onDelete}>
        삭제
      </MenuItem>
    </>
  );

  /** Goes on with the next clip, or closes after the last one. */
  const removeViewed = (found: ItemClip) =>
    remove([found], neighbor(1) ?? neighbor(-1) ?? (() => setOpen(false)));

  return (
    <>
      <Show
        when={props.total > 0}
        fallback={
          <Empty icon="clip" title="클립이 없어요">
            플레이어 아래 가위 버튼으로 시작과 끝을 표시해요.
          </Empty>
        }
      >
        <RecordArea
          narrow={props.narrow}
          sort={sort()}
          sorts={sorts}
          onSort={setSort}
          items={shown()}
          key={keyOf}
          actions={(clips, end) => {
            const done = (over: boolean) => {
              if (over) end();
            };
            return (
              <>
                <Menu
                  align="end"
                  trigger={(trigger) => (
                    <IconButton
                      {...trigger}
                      icon="download"
                      label="내보내기"
                      size="sm"
                      disabled={!clips().some(plays)}
                    />
                  )}
                >
                  <ExportItems
                    clips={clips()}
                    onExport={(mode) => void write(clips(), mode).then(done)}
                  />
                </Menu>
                <IconButton
                  icon="trash"
                  label="삭제"
                  size="sm"
                  disabled={!clips().length}
                  onClick={() => void remove(clips()).then(done)}
                />
              </>
            );
          }}
        >
          {(selection) => (
            <VirtualGrid
              ref={(controls) => (list = controls)}
              items={shown()}
              key={keyOf}
              covered={BAR_COVERS}
              chosen={selection.chosen()}
              onChoose={selection.setChosen}
            >
              {(found) => (
                <VideoCard
                  title={found().clip.name}
                  onOpen={
                    plays(found())
                      ? () => {
                          setViewed(keyOf(found()));
                          setOpen(true);
                        }
                      : undefined
                  }
                  dim={!plays(found())}
                  image={
                    pictured(found())
                      ? props.organizer.source().clipUrl(found().id, found().clip)
                      : undefined
                  }
                  icon={found().video ? "clip" : "music"}
                  status={found().item?.media === "fileMissing" ? "fileMissing" : undefined}
                  badge={badgeOf(found())}
                  meta={
                    <Show when={found().item}>{(item) => <span>{item().channelName}</span>}</Show>
                  }
                  detail={titleOf(found())}
                  menuLabel="클립 메뉴"
                  menu={() => (
                    <>
                      <MenuItem
                        icon="film"
                        disabled={!plays(found())}
                        onSelect={() => void watch(found())}
                      >
                        원본 영상에서 보기
                      </MenuItem>
                      <MenuSeparator />
                      {edits(found(), () => void remove([found()]))}
                    </>
                  )}
                  selection={selection.of(keyOf(found()))}
                />
              )}
            </VirtualGrid>
          )}
        </RecordArea>
      </Show>
      <ClipViewer
        open={open() && current() !== undefined}
        onOpenChange={setOpen}
        found={current()}
        player={props.player}
        previous={neighbor(-1)}
        next={neighbor(1)}
        origin={() => list?.cardOf(viewed() ?? "")}
        menu={(found) => edits(found, () => void removeViewed(found))}
        onWatch={(found) => void watch(found)}
      />
      <RenameDialog
        label="클립 이름"
        name={renaming()?.clip.name}
        onClose={() => setRenaming(undefined)}
        onSave={(name) => {
          const found = renaming();
          if (found) rename(found, name);
        }}
      />
    </>
  );
}

/** The ways to write `clips`, each open while one of them has what it takes. */
function ExportItems(props: { clips: ItemClip[]; onExport: (mode: ExportMode) => void }) {
  return (
    <>
      <MenuItem
        icon="film"
        disabled={!props.clips.some(pictured)}
        onSelect={() => props.onExport("copy")}
      >
        원본 그대로
      </MenuItem>
      <MenuItem
        icon="clip"
        disabled={!props.clips.some(pictured)}
        onSelect={() => props.onExport("exact")}
      >
        정확하게 자르기
      </MenuItem>
      <MenuItem
        icon="music"
        disabled={!props.clips.some(plays)}
        onSelect={() => props.onExport("sound")}
      >
        소리만
      </MenuItem>
    </>
  );
}

export function ClipsSkeleton(props: { label: string }) {
  return (
    <RecordAreaSkeleton>
      <VideoGridSkeleton label={props.label} />
    </RecordAreaSkeleton>
  );
}
