import { createMemo, createSignal, Match, Repeat, Show, Switch } from "solid-js";
import type { JSX } from "@solidjs/web";
import { toast } from "@ui-sdk/solid/toast";
import { screenshotHref } from "../organize/moments";
import { fail, type Organizer } from "../organize/organizer";
import { Button, IconButton } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { ImageViewer } from "../ui/components/image-viewer";
import { ContextMenu, MenuItem, MenuSeparator } from "../ui/components/menu";
import { SelectMark } from "../ui/components/select-mark";
import skeleton from "../ui/components/skeleton.module.css";
import { Thumbnail } from "../ui/components/thumbnail";
import { formatClock } from "../ui/format";
import { createKept } from "../ui/layout/kept-scroll";
import { BAR_COVERS } from "../ui/layout/list-bar";
import type { ListControls } from "../ui/layout/grid-keys";
import { justified } from "../ui/layout/placed";
import { PlacedList } from "../ui/layout/placed-list";
import { formatMoment } from "../channels/date";
import type { RowSelection } from "../ui/layout/row-selection";
import { askToDelete } from "./ask-to-delete";
import { copyPicture } from "./copy-picture";
import { RecordArea, RecordAreaSkeleton, type Narrow } from "./record-area";
import styles from "./shots.module.css";
import { groupShots, type Shot, type ShotSort } from "./view";

const sorts: { value: ShotSort; label: string }[] = [
  { value: "newest", label: "최신순" },
  { value: "oldest", label: "오래된순" },
  { value: "video", label: "영상별" },
];

/** What stands for a picture whose shape nothing tells any more. */
const WIDE = 16 / 9;

const ratioOf = ({ shot: { picture } }: Shot) => (picture ? picture.width / picture.height : WIDE);

/** How tall rows are before they are stretched, taller in a wide window. */
const rowHeight = (width: number) => Math.min(Math.max(width / 5.4, 180), 260);

/** How many files a toast names. */
const NAMED = 5;

const keyOf = (shot: Shot) => shot.shot.id;
const momentOf = ({ shot }: Shot) => formatClock(shot.seconds ?? 0);
const nameOf = (shot: Shot) => `${shot.title} ${momentOf(shot)}`;

/** The person's screenshots as a wall of pictures, by when they were taken. */
export function Shots(props: {
  /** What the search and the channel leave. */
  shots: Shot[];
  /** How many there are without them. */
  total: number;
  narrow: Narrow;
  organizer: Organizer;
  onDeleted: (ids: string[]) => void;
}) {
  const [sort, setSort] = createKept<ShotSort>("records shots sort", "newest");
  const [open, setOpen] = createSignal(false);
  const [viewed, setViewed] = createSignal<string>();
  let list: ListControls | undefined;

  const groups = createMemo(() => groupShots(props.shots, sort(), new Date()));
  const byKey = createMemo(() => new Map(groups().map((group) => [group.key, group])));
  const shown = createMemo(() => groups().flatMap(({ shots }) => shots));
  /** What the viewer steps through, which has nothing to show of a missing PNG. */
  const pictures = createMemo(() => shown().filter(({ shot }) => shot.picture));
  const index = () =>
    Math.max(
      pictures().findIndex((shot) => keyOf(shot) === viewed()),
      0,
    );
  const current = () => pictures()[index()];
  const urlOf = (shot: Shot, size?: "small") =>
    props.organizer.source().screenshotUrl(shot.shot.id, size);
  const reveal = (shot: Shot) =>
    props.organizer
      .source()
      .revealScreenshot(keyOf(shot))
      .catch((error: unknown) => fail(error, "폴더를 열지 못했어요."));
  /** Carries the PNGs out of the app, the selected ones where `shot` is one of them. */
  const drag = (shot: Shot, chosen: ReadonlySet<string> | undefined) =>
    props.organizer
      .source()
      .dragScreenshots(
        chosen?.has(keyOf(shot))
          ? shown()
              .filter((one) => one.shot.picture && chosen.has(keyOf(one)))
              .map(keyOf)
          : [keyOf(shot)],
      )
      .catch((error: unknown) => fail(error, "스크린샷을 옮기지 못했어요."));

  function view(shot: Shot) {
    setViewed(keyOf(shot));
    setOpen(true);
  }

  /** Goes to a picture, and the list follows, so the viewer closes into the one that it shows. */
  function turn(to: Shot) {
    list?.reveal(keyOf(to));
    setViewed(keyOf(to));
  }

  /**
   * Asks first. `onGone` runs once one is gone and before the list drops it. Resolves whether all of
   * them are gone.
   */
  async function remove(shots: Shot[], onGone?: () => void) {
    const agreed = await askToDelete(
      "스크린샷",
      shots.map(nameOf),
      shots.some(({ shot }) => shot.picture)
        ? "이미지 파일은 Windows 휴지통으로 옮겨요. 파일을 복원해도 내 기록에는 다시 나오지 않아요."
        : "이미지 파일은 이미 없어요. 삭제한 기록은 되돌릴 수 없어요.",
    );
    if (!agreed) return false;
    try {
      const ids = shots.map(keyOf);
      const kept = new Set(
        await props.organizer.enqueue(() => props.organizer.source().deleteScreenshots(ids)),
      );
      const gone = ids.filter((id) => !kept.has(id));
      if (gone.length) onGone?.();
      props.onDeleted(gone);
      if (!kept.size) return true;
      const files = shots.filter((shot) => kept.has(keyOf(shot))).map(({ shot }) => shot.file);
      const more = files.length - NAMED;
      toast.error("휴지통으로 옮기지 못한 스크린샷이 있어요.", {
        description: files.slice(0, NAMED).join(", ") + (more > 0 ? ` 외 ${more}개` : ""),
      });
    } catch (error) {
      fail(error, "스크린샷을 삭제하지 못했어요.");
    }
    return false;
  }

  /**
   * Goes on with the next picture, or closes after the last one, unless the person left this one
   * before it was gone.
   */
  const removeViewed = (shot: Shot) =>
    remove([shot], () => {
      if (!open() || viewed() !== keyOf(shot)) return;
      const next = pictures()[index() + 1] ?? pictures()[index() - 1];
      if (next) turn(next);
      else setOpen(false);
    });

  return (
    <>
      <Show
        when={props.total > 0}
        fallback={
          <Empty icon="capture" title="스크린샷이 없어요">
            플레이어에서 찍을 수 있어요.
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
          actions={(shots, end) => (
            <IconButton
              icon="trash"
              label="삭제"
              size="sm"
              disabled={!shots().length}
              onClick={() => void remove(shots()).then((over) => over && end())}
            />
          )}
        >
          {(selection) => (
            <PlacedList
              ref={(controls) => (list = controls)}
              label="스크린샷"
              items={shown()}
              key={keyOf}
              place={(width) =>
                justified(
                  groups().map(({ key, shots }) => ({ key, ratios: shots.map(ratioOf) })),
                  { width, target: rowHeight(width), gap: 8 },
                )
              }
              heading={(key) => <GroupHeading group={byKey().get(key())} selection={selection} />}
              covered={BAR_COVERS}
              chosen={selection.chosen()}
              onChoose={selection.setChosen}
            >
              {(shot, style) => (
                <ShotTile
                  shot={shot()}
                  style={style()}
                  image={urlOf(shot(), "small")}
                  selection={selection.of(keyOf(shot()))}
                  onOpen={() => view(shot())}
                  onDrag={() => void drag(shot(), selection.chosen())}
                  onReveal={() => void reveal(shot())}
                  onCopy={() => void copyPicture(urlOf(shot()))}
                  onDelete={() => void remove([shot()])}
                />
              )}
            </PlacedList>
          )}
        </RecordArea>
      </Show>
      <ImageViewer
        open={open()}
        onOpenChange={setOpen}
        images={pictures().map((shot) => ({
          src: urlOf(shot),
          preview: urlOf(shot, "small"),
          alt: nameOf(shot),
          width: shot.shot.picture?.width,
          height: shot.shot.picture?.height,
        }))}
        index={index()}
        onIndexChange={(to) => turn(pictures()[to])}
        onDelete={() => {
          const shot = current();
          if (shot) void removeViewed(shot);
        }}
        origin={(to) => {
          const shot = pictures()[to];
          return shot && list?.cardOf(keyOf(shot));
        }}
        details={
          <Show when={current()}>
            {(shot) => (
              <div class={styles.details}>
                <h2>{shot().title}</h2>
                <p>
                  <Show when={shot().item}>{(item) => <span>{item().channelName}</span>}</Show>
                  <span>{momentOf(shot())}</span>
                  <Show when={shot().shot.taken}>
                    {(taken) => <span>{formatMoment(taken())}</span>}
                  </Show>
                </p>
              </div>
            )}
          </Show>
        }
        actions={
          <Show when={current()}>
            {(shot) => (
              <>
                <Button
                  icon="film"
                  variant="glass"
                  size="lg"
                  disabled={!shot().shot.playable}
                  onClick={() => watch(shot())}
                >
                  원래 영상으로
                </Button>
                <IconButton
                  icon="copy"
                  label="이미지 복사"
                  variant="glass"
                  size="lg"
                  onClick={() => void copyPicture(urlOf(shot()))}
                />
                <IconButton
                  icon="folder"
                  label="폴더에서 보기"
                  variant="glass"
                  size="lg"
                  onClick={() => void reveal(shot())}
                />
                <IconButton
                  icon="trash"
                  label="삭제"
                  variant="glass"
                  size="lg"
                  onClick={() => void removeViewed(shot())}
                />
              </>
            )}
          </Show>
        }
      />
    </>
  );
}

/** Opens Watch at the moment. */
function watch(shot: Shot) {
  const href = screenshotHref(shot.shot);
  if (href) location.hash = href;
}

/** Names a group. In selection mode it selects all of it. */
function GroupHeading(props: {
  group: { label: string; shots: Shot[] } | undefined;
  selection: RowSelection;
}) {
  const keys = () => props.group?.shots.map(keyOf) ?? [];
  const chosen = () => props.selection.chosen();
  const all = () => keys().every((key) => chosen()?.has(key));
  function toggle() {
    const next = new Set(chosen());
    const drop = all();
    for (const key of keys()) {
      if (drop) next.delete(key);
      else next.add(key);
    }
    props.selection.setChosen(next);
  }
  return (
    <h2 class={styles.heading} title={props.group?.label}>
      <Show when={chosen()} fallback={props.group?.label}>
        <button
          type="button"
          role="checkbox"
          aria-checked={all() ? "true" : "false"}
          class={styles.whole}
          onClick={toggle}
        >
          <span class={styles.tick}>
            <SelectMark plain selected={all()} />
          </span>
          <span class={styles.label}>{props.group?.label}</span>
        </button>
      </Show>
    </h2>
  );
}

function ShotTile(props: {
  shot: Shot;
  style: JSX.CSSProperties;
  image: string;
  selection: { selected: boolean; onToggle?: () => void } | undefined;
  onOpen: () => void;
  onDrag: () => void;
  onReveal: () => void;
  onCopy: () => void;
  onDelete: () => void;
}) {
  const there = () => props.shot.shot.picture !== null;
  /**
   * Whether the pointer can carry the picture out of the app. In selection mode only a selected one
   * goes, with the rest of the selection, and a drag from any other covers cards instead.
   */
  const draggable = () => (there() && (props.selection?.selected ?? true) ? "true" : undefined);
  function carry(event: DragEvent) {
    // The app's window carries the files, which the page itself cannot hand over.
    event.preventDefault();
    props.onDrag();
  }
  const label = () => `${nameOf(props.shot)}${there() ? "" : ", 파일 없음"}`;
  const href = () => screenshotHref(props.shot.shot);
  const caption = () => (
    <span class={styles.caption} aria-hidden="true">
      <span class={styles.title}>{props.shot.title}</span>
      <span>{momentOf(props.shot)}</span>
    </span>
  );
  return (
    <ContextMenu
      disabled={props.selection !== undefined}
      menu={
        <>
          <MenuItem icon="film" disabled={!href()} onSelect={() => watch(props.shot)}>
            원래 영상으로
          </MenuItem>
          <MenuSeparator />
          <MenuItem icon="copy" disabled={!there()} onSelect={props.onCopy}>
            이미지 복사
          </MenuItem>
          <MenuItem icon="folder" disabled={!there()} onSelect={props.onReveal}>
            폴더에서 보기
          </MenuItem>
          <MenuSeparator />
          <MenuItem icon="trash" danger onSelect={props.onDelete}>
            삭제
          </MenuItem>
        </>
      }
      render={(trigger, content) => (
        <li
          {...trigger}
          class={styles.tile}
          style={props.style}
          data-selected={props.selection?.selected ? "" : undefined}
        >
          <div class={styles.picture}>
            <Thumbnail
              shape="fill"
              icon="capture"
              image={there() ? props.image : undefined}
              status={there() ? undefined : "fileMissing"}
            />
            <Show when={props.selection}>
              {(selection) => <SelectMark plain={!there()} selected={selection().selected} />}
            </Show>
          </div>
          <Switch
            fallback={
              <span data-card="" class={styles.target} tabindex={-1} aria-label={label()}>
                {caption()}
              </span>
            }
          >
            <Match when={props.selection}>
              {(selection) => (
                <button
                  type="button"
                  role="checkbox"
                  aria-checked={selection().selected ? "true" : "false"}
                  aria-label={label()}
                  data-card=""
                  class={styles.target}
                  draggable={draggable()}
                  onDragStart={carry}
                  onClick={() => selection().onToggle?.()}
                >
                  {caption()}
                </button>
              )}
            </Match>
            <Match when={there()}>
              <button
                type="button"
                aria-label={label()}
                data-card=""
                class={styles.target}
                draggable={draggable()}
                onDragStart={carry}
                onClick={props.onOpen}
              >
                {caption()}
              </button>
            </Match>
            {/* Without its picture, the moment itself is what is left to see. */}
            <Match when={href()}>
              {(to) => (
                <a
                  data-card=""
                  class={styles.target}
                  href={to()}
                  draggable="false"
                  aria-label={label()}
                >
                  {caption()}
                </a>
              )}
            </Match>
          </Switch>
          {content}
        </li>
      )}
    />
  );
}

/** Shapes of the pictures to come, in rows that fill the width. */
const places = [
  [WIDE, WIDE, 9 / 16, WIDE],
  [WIDE, 1, WIDE, WIDE],
  [4 / 3, WIDE, WIDE, 9 / 16, 1],
];

export function ShotsSkeleton(props: { label: string }) {
  return (
    <RecordAreaSkeleton>
      <div class={[styles.places, skeleton.place]} role="status" aria-label={props.label}>
        <Repeat count={places.length}>
          {(row) => (
            <div class={styles.places}>
              <Show when={row !== 1}>
                <span class={styles.headingPlace} />
              </Show>
              <div class={styles.row}>
                <Repeat count={places[row].length}>
                  {(at) => (
                    <span
                      class={styles.place}
                      style={{ flex: String(places[row][at]), "aspect-ratio": places[row][at] }}
                    />
                  )}
                </Repeat>
              </div>
            </div>
          )}
        </Repeat>
      </div>
    </RecordAreaSkeleton>
  );
}
