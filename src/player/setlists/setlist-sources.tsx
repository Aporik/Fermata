import { createMemo, createSignal, For, Show } from "solid-js";
import type { Candidate, Choice, TextTime } from "../../desktop/bindings";
import { Button, IconButton } from "../../ui/components/button";
import { confirm } from "../../ui/components/dialog";
import { Icon } from "../../ui/components/icon";
import { PopoverItem, PopoverSeparator } from "../../ui/components/popover";
import { formatClock } from "../../ui/format";
import { sameChoice, type Playback, type Setlists } from "./setlists";
import styles from "./setlist-sources.module.css";

const icons = { comment: "comment", chapters: "film", authored: "write" } as const;

export function candidateLabel(candidate: Candidate) {
  const found = candidate.label;
  if (found.kind === "comment") return found.author ?? "댓글";
  return found.kind === "chapters" ? "영상 챕터" : "직접 작성";
}

/** Where setlists come from, and the one opened to read, use, or delete. */
export type Candidates = ReturnType<typeof createCandidates>;

export function createCandidates(setlists: Setlists) {
  const [opened, setOpened] = createSignal<Choice>();
  const candidates = () => setlists.view()?.candidates ?? [];
  const isUsed = (candidate: Candidate) => sameChoice(candidate.choice, setlists.view()?.shown);

  // Asks again when the text changed while the question was open, since that is what goes.
  async function remove(candidate: Candidate) {
    // A changed text arrives as a new candidate of the same source.
    const before = candidates().map((found) => found.choice);
    let asked = candidate;
    let changed = false;
    for (;;) {
      const agreed = await confirm({
        title: changed
          ? "원문이 바뀌었어요. 바뀐 원문을 삭제할까요?"
          : "이 세트리스트를 삭제할까요?",
        description:
          asked.label.kind === "authored"
            ? `직접 적은 ${asked.rows}줄이 모두 사라지고 되돌릴 수 없어요.`
            : "목록에 다시 나타나지 않고 되돌릴 수 없어요.",
        confirmLabel: "삭제",
        danger: true,
      });
      if (!agreed) return;
      const fresh = await setlists.reload();
      const listed = fresh?.candidates ?? [];
      const now =
        listed.find((found) => sameChoice(found.choice, asked.choice)) ??
        listed.find(
          (found) =>
            found.source === asked.source &&
            !before.some((known) => sameChoice(known, found.choice)),
        );
      if (!now) return setOpened(undefined);
      if (now.text !== asked.text) {
        asked = now;
        changed = true;
        setOpened(now.choice);
        continue;
      }
      if (await setlists.apply({ kind: "delete", choice: now.choice })) setOpened(undefined);
      return;
    }
  }

  return {
    candidates,
    opened: () => candidates().find((candidate) => sameChoice(candidate.choice, opened())),
    open: setOpened,
    close: () => setOpened(undefined),
    isUsed,
    remove,
  };
}

/** The sources, and `직접 작성`, which starts a new list. */
export function CandidateItems(props: { candidates: Candidates; onWrite: () => void }) {
  return (
    <>
      <For
        each={props.candidates.candidates()}
        keyed={(candidate) => JSON.stringify(candidate.choice)}
      >
        {(candidate) => (
          <PopoverItem
            icon={icons[candidate().label.kind]}
            label={candidateLabel(candidate())}
            value={props.candidates.isUsed(candidate()) ? "사용 중" : undefined}
            checked={props.candidates.isUsed(candidate())}
            onSelect={() => props.candidates.open(candidate().choice)}
          />
        )}
      </For>
      <PopoverSeparator />
      <PopoverItem icon="write" label="직접 작성" last onSelect={() => props.onWrite()} />
    </>
  );
}

/** Uses or deletes the opened source. */
export function CandidateActions(props: {
  setlists: Setlists;
  candidates: Candidates;
  candidate: Candidate;
}) {
  return (
    <>
      <Show
        when={props.candidates.isUsed(props.candidate)}
        fallback={
          <Button
            variant="primary"
            size="sm"
            onClick={() =>
              void props.setlists.apply({ kind: "choose", choice: props.candidate.choice })
            }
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
        onClick={() => void props.candidates.remove(props.candidate)}
      />
    </>
  );
}

/** The opened source as written, whose times seek. */
export function CandidateText(props: { candidate: Candidate; playback: Playback }) {
  return (
    <p class={styles.text}>
      <TimedText
        text={props.candidate.text}
        times={props.candidate.times}
        onSeek={props.playback.seek}
      />
    </p>
  );
}

/** A text as written, with the times the player can reach turned into buttons. */
function TimedText(props: { text: string; times: TextTime[]; onSeek: (seconds: number) => void }) {
  const parts = createMemo(() => {
    const found: { text: string; at?: number | null }[] = [];
    let from = 0;
    for (const time of [...props.times].sort((a, b) => a.start - b.start)) {
      if (time.start < from) continue;
      found.push({ text: props.text.slice(from, time.start) });
      found.push({ text: props.text.slice(time.start, time.end), at: time.at });
      from = time.end;
    }
    found.push({ text: props.text.slice(from) });
    return found;
  });

  return (
    <For each={parts()} keyed={false}>
      {(part) => (
        <Show when={part().at != null} fallback={part().text}>
          <button
            type="button"
            class={styles.time}
            aria-label={`${formatClock(part().at ?? 0)}로 이동`}
            onClick={() => props.onSeek(part().at ?? 0)}
          >
            {part().text}
          </button>
        </Show>
      )}
    </For>
  );
}
