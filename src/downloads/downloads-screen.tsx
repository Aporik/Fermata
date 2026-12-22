import type { JSX } from "@solidjs/web";
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  onCleanup,
  onSettled,
  Repeat,
  Show,
  type ComponentProps,
} from "solid-js";
import type { ItemId, LibraryItem } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { confirm } from "../ui/components/dialog";
import { Empty } from "../ui/components/empty";
import { PageTitle, SectionHead } from "../ui/components/heading";
import { More } from "../ui/components/more";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { createKept } from "../ui/layout/kept-scroll";
import { Page, Panel } from "../ui/layout/panel";
import { formatWhole } from "../ui/format";
import type { Target, Work } from "./create-work";
import { keepFocus, moveRows } from "./row-focus";
import {
  describeChanges,
  inSection,
  isQueued,
  sections,
  stepKey,
  waitsForSignIn,
  type Entry,
  type Phase,
} from "./work";
import { ModelRow, SignInRow, WorkRow, WorkRowPlace } from "./work-row";
import styles from "./downloads-screen.module.css";

/** The first few of a long section stand for the rest, so the sections after it stay in reach. */
const FEW = 5;
const MORE = 50;
/** Changes that come close together, as when the queue empties, are told as one. */
const SPEAK_AFTER_MS = 600;

const targetsOf = (entries: readonly Entry[]): Target[] =>
  entries.flatMap(({ video, steps }) => steps.map((step) => ({ item: video.id, step })));

/** Every video that Fermata works on, by how much it needs the person. */
export function DownloadsScreen(props: {
  work: Work;
  thumbnailUrl: (video: LibraryItem) => string | undefined;
}) {
  return (
    <Panel>
      <Page>
        <div class={styles.top}>
          <PageTitle>다운로드</PageTitle>
          <Show when={props.work.ready()} fallback={<SumsPlace />}>
            <Sums work={props.work} />
          </Show>
        </div>
        <Show when={props.work.ready()} fallback={<WorkSkeleton />}>
          <WorkList work={props.work} thumbnailUrl={props.thumbnailUrl} />
        </Show>
      </Page>
    </Panel>
  );
}

const sectionId = (phase: Phase) => "downloads-" + phase;

/** How much there is of what lies further down. Each number leads to its section. */
function Sums(props: { work: Work }) {
  const sums = createMemo(() => {
    const counted = sections.flatMap(({ phase, title }) => {
      const count = countOf(props.work, phase);
      return count ? [{ phase, title, count }] : [];
    });
    // A single section says its number itself, and problems always come first.
    return counted.length > 1 ? counted.filter(({ phase }) => phase !== "problem") : [];
  });
  function jump(phase: Phase) {
    const section = document.getElementById(sectionId(phase));
    section?.focus({ preventScroll: true });
    section?.scrollIntoView({ block: "start" });
  }
  return (
    <Show when={sums().length}>
      <p class={styles.sums}>
        <For each={sums()} keyed={(sum) => sum.phase}>
          {(sum) => (
            <button type="button" class={styles.sum} onClick={() => jump(sum().phase)}>
              {sum().title} <b>{formatWhole(sum().count)}</b>
            </button>
          )}
        </For>
      </p>
    </Show>
  );
}

function SumsPlace() {
  return (
    <p class={[styles.sums, skeleton.place]} aria-hidden="true">
      <Repeat count={3}>{() => <Bar width="52px" />}</Repeat>
    </p>
  );
}

/** The rows of a section. The model that comes for analyses to follow is one of those that run. */
const countOf = (work: Work, phase: Phase) =>
  inSection(work.entries(), phase).length +
  (phase === "running" && work.prefetch() !== null ? 1 : 0);

function WorkList(props: { work: Work; thumbnailUrl: (video: LibraryItem) => string | undefined }) {
  let list: HTMLElement | undefined;
  onSettled(() => list && keepFocus(list));
  const spoken = createSpoken(() => props.work.entries());
  const [open, setOpen] = createSignal<ReadonlySet<ItemId>>(new Set<ItemId>());
  function toggle(item: ItemId) {
    setOpen((items) => {
      const next = new Set(items);
      if (!next.delete(item)) next.add(item);
      return next;
    });
  }
  const problems = createMemo(() => inSection(props.work.entries(), "problem"));
  /** Saves that one sign-in lets go on, which then take one row. */
  const blocked = createMemo(() => {
    const own = problems().filter(waitsForSignIn);
    return own.length > 1 ? own : [];
  });
  const others = createMemo(() =>
    blocked().length ? problems().filter((entry) => !waitsForSignIn(entry)) : problems(),
  );
  const retries = createMemo(() =>
    targetsOf(problems()).filter(
      ({ step }) => step.phase === "problem" && step.state === "failed" && step.again,
    ),
  );
  const running = createMemo(() => inSection(props.work.entries(), "running"));
  const waiting = createMemo(() => inSection(props.work.entries(), "waiting"));
  /** Every step that waits for its turn, also of a video that already runs or failed. */
  const queued = createMemo(() =>
    targetsOf(props.work.entries()).filter(({ step }) => isQueued(step)),
  );
  const done = createMemo(() => inSection(props.work.entries(), "done"));
  const Rows = (own: { entries: readonly Entry[]; compact?: boolean }) => (
    <For each={own.entries} keyed={(entry) => entry.video.id}>
      {(entry) => (
        <WorkRow
          entry={entry()}
          work={props.work}
          image={props.thumbnailUrl(entry().video)}
          compact={own.compact}
          open={open().has(entry().video.id)}
          onToggle={() => toggle(entry().video.id)}
        />
      )}
    </For>
  );
  const [problemsShown, setProblemsShown] = createKept("problems", FEW);
  /** The row of the blocked saves is one of the first few. */
  const signIn = () => (blocked().length ? 1 : 0);
  const [waitingShown, setWaitingShown] = createKept("waiting", FEW);
  async function empty() {
    const asked = queued();
    const elsewhere = targetsOf(waiting()).some(({ step }) => !isQueued(step));
    const agreed = await confirm({
      title: `대기 중인 작업 ${formatWhole(asked.length)}개를 취소할까요?`,
      description: elsewhere
        ? "진행 중인 작업, 녹화 예약과 다시보기 대기는 그대로 둬요."
        : "진행 중인 작업은 그대로 둬요.",
      confirmLabel: "대기열 비우기",
      danger: true,
    });
    if (!agreed) return;
    // Some may have started meanwhile, and others joined the queue.
    await props.work.read();
    const agreedTo = new Set(asked.map(({ item, step }) => stepKey(item, step)));
    props.work.stop(queued().filter(({ item, step }) => agreedTo.has(stepKey(item, step))));
  }
  return (
    <div class={styles.list} tabindex={-1} ref={(element) => (list = element)} onKeyDown={moveRows}>
      <p class={styles.spoken} role="status">
        {spoken()}
      </p>
      <Show when={props.work.lost().length}>
        <Alert
          tone="danger"
          title={`${props.work.lost().join(", ")} 작업을 읽지 못했어요`}
          action={
            <Button size="sm" onClick={() => void props.work.read()}>
              다시 읽기
            </Button>
          }
        >
          다른 작업은 계속 보여요.
        </Alert>
      </Show>
      <Show
        when={
          !props.work.entries().length &&
          props.work.prefetch() === null &&
          !props.work.lost().length
        }
      >
        <Empty icon="download" title="진행 중인 작업이 없어요">
          영상을 저장하거나 분석하면 여기에서 진행 상황을 볼 수 있어요.
        </Empty>
      </Show>
      <Section
        phase="problem"
        work={props.work}
        action={
          <Show when={retries().length > 1}>
            <Button size="sm" variant="ghost" onClick={() => props.work.again(retries())}>
              모두 다시 시도
            </Button>
          </Show>
        }
      >
        <Show when={blocked().length}>
          <SignInRow
            entries={blocked()}
            work={props.work}
            open={open().has(SIGN_IN)}
            onToggle={() => toggle(SIGN_IN)}
          />
        </Show>
        <Rows entries={others().slice(0, problemsShown() - signIn())} />
        <MoreRows
          shown={problemsShown()}
          total={others().length + signIn()}
          onMore={() => setProblemsShown(problemsShown() + MORE)}
        />
      </Section>
      <Section phase="running" work={props.work}>
        <Rows entries={running()} />
        <Show when={props.work.prefetch() !== null}>
          <ModelRow percent={props.work.prefetch()} />
        </Show>
      </Section>
      <Section
        phase="waiting"
        work={props.work}
        action={
          <Show when={queued().length}>
            <Button size="sm" variant="ghost" onClick={() => void empty()}>
              대기열 비우기
            </Button>
          </Show>
        }
      >
        <Rows entries={waiting().slice(0, waitingShown())} compact />
        <MoreRows
          shown={waitingShown()}
          total={waiting().length}
          onMore={() => setWaitingShown(waitingShown() + MORE)}
        />
      </Section>
      <Section
        phase="done"
        work={props.work}
        action={
          <Button size="sm" variant="ghost" onClick={() => props.work.dismiss(targetsOf(done()))}>
            목록 지우기
          </Button>
        }
      >
        <Rows entries={done()} compact />
      </Section>
    </div>
  );
}

function MoreRows(props: ComponentProps<typeof More>) {
  return (
    <Show when={props.total > props.shown}>
      <li class={styles.more}>
        <More {...props} />
      </li>
    </Show>
  );
}

/** Stands for the row of blocked saves among the open videos. */
const SIGN_IN = "sign-in";

function Section(props: { phase: Phase; work: Work; action?: JSX.Element; children: JSX.Element }) {
  const title = () => sections.find(({ phase }) => phase === props.phase)?.title;
  const count = () => countOf(props.work, props.phase);
  return (
    <Show when={count()}>
      <section
        id={sectionId(props.phase)}
        class={styles.section}
        aria-label={title()}
        tabindex={-1}
      >
        <SectionHead count={count()} action={props.action}>
          {title()}
        </SectionHead>
        <ul class={styles.rows}>{props.children}</ul>
      </section>
    </Show>
  );
}

/** Says what changed, for a screen reader. */
function createSpoken(entries: () => readonly Entry[]) {
  const [spoken, setSpoken] = createSignal("");
  let told: readonly Entry[] | undefined;
  let latest: readonly Entry[] = [];
  let timer: number | undefined;
  createEffect(
    () => entries(),
    (now) => {
      latest = now;
      told ??= now;
      timer ??= window.setTimeout(() => {
        timer = undefined;
        const text = describeChanges(told ?? latest, latest);
        told = latest;
        if (text) setSpoken(text);
      }, SPEAK_AFTER_MS);
    },
  );
  onCleanup(() => window.clearTimeout(timer));
  return spoken;
}

/** Which sections there will be is not known yet, so the one that stands in has no title. */
function WorkSkeleton() {
  return (
    <div class={[styles.list, skeleton.place]} role="status" aria-label="작업 불러오는 중">
      <div class={styles.section}>
        <SectionHead>
          <Bar width="72px" />
        </SectionHead>
        <div class={styles.rows}>
          <Repeat count={4}>{() => <WorkRowPlace />}</Repeat>
        </div>
      </div>
    </div>
  );
}
