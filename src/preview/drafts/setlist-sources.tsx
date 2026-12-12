import { createSignal, For, Show } from "solid-js";
import { Button, IconButton } from "../../ui/components/button";
import { confirm } from "../../ui/components/dialog";
import { Icon } from "../../ui/components/icon";
import { Popover, PopoverItem, PopoverSeparator } from "../../ui/components/popover";
import { focusNext } from "./focus-next";
import type { Playback } from "./playback";
import styles from "./setlist-sources.module.css";
import { setlistText, type Setlist, type Setlists } from "./setlists";
import { TimedText } from "./timed-text";

const icons = { comment: "comment", chapters: "film", own: "write" } as const;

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
      description:
        setlist.kind === "own"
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
      title={opened()?.source ?? "원문 후보"}
      onBack={opened() && (() => setOpenId(undefined))}
      onOpenChange={(open) => open && setOpenId(undefined)}
      side="top"
      align="end"
      anchor={props.anchor}
      action={
        <Show when={opened()}>
          {(setlist) => (
            <>
              <Show
                when={isUsed(setlist())}
                fallback={
                  <Button
                    variant="primary"
                    size="sm"
                    onClick={() => props.setlists.use(setlist().id)}
                  >
                    사용
                  </Button>
                }
              >
                <span class={styles.used}>
                  <Icon name="check" size={14} />
                  사용 중
                </span>
              </Show>
              <IconButton
                icon="trash"
                label="세트리스트 삭제"
                size="sm"
                onClick={() => remove(setlist())}
              />
            </>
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
          <>
            <For each={props.setlists.all}>
              {(setlist) => (
                <PopoverItem
                  icon={icons[setlist.kind]}
                  label={setlist.source}
                  value={isUsed(setlist) ? "사용 중" : undefined}
                  checked={isUsed(setlist)}
                  onSelect={() => setOpenId(setlist.id)}
                />
              )}
            </For>
            <PopoverSeparator />
            <PopoverItem
              icon="write"
              label="직접 작성"
              last
              onSelect={() => {
                props.setlists.write();
                focusNext("#setlist-add input");
              }}
            />
          </>
        }
      >
        {(setlist) => (
          <p class={styles.text}>
            <TimedText text={setlistText(setlist())} onSeek={props.playback.seek} />
          </p>
        )}
      </Show>
    </Popover>
  );
}
