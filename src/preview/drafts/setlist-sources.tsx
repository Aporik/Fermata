import { createSignal, For, Show } from "solid-js";
import { Button, IconButton } from "../../ui/components/button";
import { confirm } from "../../ui/components/dialog";
import { Popover, PopoverItem } from "../../ui/components/popover";
import { formatClock, parseClock } from "../../ui/format";
import { focusNext } from "./focus-next";
import type { Playback } from "./playback";
import styles from "./setlist-sources.module.css";
import { setlistText, type Setlist, type Setlists } from "./setlists";

/** Lists where setlists come from, and opens one to read, use, or delete it. */
export function SetlistSources(props: {
  setlists: Setlists;
  playback: Playback;
  anchor?: Element;
}) {
  const [openId, setOpenId] = createSignal<number>();
  const opened = () => props.setlists.all.find((setlist) => setlist.id === openId());
  const isUsed = (setlist: Setlist) => setlist.id === props.setlists.used()?.id;

  async function remove(setlist: Setlist) {
    const agreed = await confirm({
      title: "이 세트리스트를 삭제할까요?",
      description: setlist.own
        ? `직접 적은 ${setlist.lines.length}줄이 모두 사라지고 되돌릴 수 없어요.`
        : "목록에 다시 나타나지 않고 되돌릴 수 없어요.",
      confirmLabel: "삭제",
      danger: true,
    });
    if (!agreed) return;
    setOpenId(undefined);
    props.setlists.drop(setlist.id);
  }

  return (
    <Popover
      title={opened()?.source ?? "세트리스트 원문"}
      onBack={opened() && (() => setOpenId(undefined))}
      onOpenChange={(open) => open && setOpenId(undefined)}
      side="top"
      align="end"
      anchor={props.anchor}
      action={
        <Show when={opened()}>
          {(setlist) => (
            <IconButton
              icon="trash"
              label="세트리스트 삭제"
              size="sm"
              onClick={() => remove(setlist())}
            />
          )}
        </Show>
      }
      trigger={(trigger) => (
        <Button
          {...trigger}
          variant="glass"
          size="lg"
          icon="fileText"
          count={props.setlists.all.length}
        >
          원문
        </Button>
      )}
    >
      <Show
        when={opened()}
        fallback={
          <div>
            <For each={props.setlists.all}>
              {(setlist) => (
                <PopoverItem
                  label={setlist.source}
                  value={isUsed(setlist) ? "사용 중" : undefined}
                  onSelect={() => setOpenId(setlist.id)}
                />
              )}
            </For>
            <div class={styles.write}>
              <Button
                variant="secondary"
                icon="add"
                onClick={() => {
                  props.setlists.write();
                  focusNext("#setlist-add input");
                }}
              >
                직접 작성
              </Button>
            </div>
          </div>
        }
      >
        {(setlist) => (
          <>
            <SourceText text={setlistText(setlist())} onSeek={props.playback.seek} />
            <Button
              variant="primary"
              disabled={isUsed(setlist())}
              onClick={() => props.setlists.use(setlist().id)}
            >
              {isUsed(setlist()) ? "사용 중" : "이 세트리스트 사용"}
            </Button>
          </>
        )}
      </Show>
    </Popover>
  );
}

/** The text as written, with its times turned into buttons. */
function SourceText(props: { text: string; onSeek: (seconds: number) => void }) {
  return (
    <p class={styles.text}>
      <For each={props.text.split(/(\d+(?::\d{2}){1,2})/)}>
        {(part) => (
          <Show when={parseClock(part) !== undefined} fallback={part}>
            <button
              type="button"
              aria-label={`${formatClock(parseClock(part) ?? 0)}로 이동`}
              onClick={() => props.onSeek(parseClock(part) ?? 0)}
            >
              {part}
            </button>
          </Show>
        )}
      </For>
    </p>
  );
}
