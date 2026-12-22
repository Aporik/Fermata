import { For, Show, useContext } from "solid-js";
import { joinFacts } from "../live/describe";
import { libraryHref } from "../player/playlist/entries";
import { playHref } from "../player/playlist/playlist";
import { SettingsContext, toControl } from "../settings/target";
import { Button, IconButton } from "../ui/components/button";
import { CopyError } from "../ui/components/error-text";
import { Icon } from "../ui/components/icon";
import { MiddleCut } from "../ui/components/middle-cut";
import { Progress } from "../ui/components/progress";
import { Bar } from "../ui/components/skeleton";
import { StatusChip } from "../ui/components/status";
import { Thumbnail } from "../ui/components/thumbnail";
import { formatClock, formatWhole } from "../ui/format";
import type { Target, Work } from "./create-work";
import { Singing } from "./singing";
import {
  canOpen,
  describeGaps,
  describeStep,
  describeSteps,
  endOf,
  gapsOf,
  type Entry,
} from "./work";
import { type Fix, kinds, type Kind, type WorkStep } from "./work-step";
import styles from "./work-row.module.css";

const retries: Record<Kind, string> = {
  save: "다시 저장",
  chat: "다시 저장",
  singing: "다시 분석",
  transcript: "다시 시도",
  summary: "다시 시도",
};

const places: Record<Fix, string> = {
  "setting-sign-in": "로그인",
  "setting-summary-model": "API 설정",
  "setting-tool": "yt-dlp 확인",
};

const go = (href: string) => {
  location.hash = href;
};

/** One video, for the step that needs the person most, over all of its steps while open. */
export function WorkRow(props: {
  entry: Entry;
  work: Work;
  image: string | undefined;
  /** Shows more videos at once, for the ones that ask nothing of the person. */
  compact?: boolean;
  open: boolean;
  onToggle: () => void;
}) {
  const video = () => props.entry.video;
  const target = (): Target => ({ item: video().id, step: props.entry.lead });
  const open = () => props.open && canOpen(props.entry);
  const href = () =>
    props.entry.steps.some((step) => step.phase === "running" && step.state === "recording")
      ? playHref({ item: video().id, online: false })
      : libraryHref(video());
  return (
    <li class={styles.row} data-open={open() ? "" : undefined}>
      <div class={styles.line} data-compact={props.compact ? "" : undefined}>
        <div class={styles.picture}>
          <Thumbnail
            shape={props.compact ? "compact" : "row"}
            image={props.image}
            badge={
              props.compact || !video().durationSeconds
                ? undefined
                : formatClock(video().durationSeconds ?? 0)
            }
          />
        </div>
        <div class={styles.text}>
          <h3>
            <a class={styles.title} data-row="" href={href()} title={video().title}>
              <MiddleCut text={video().title} lines={props.compact ? 1 : 2} />
            </a>
          </h3>
          <div class={styles.meta}>
            <span class={styles.channel}>{video().channelName}</span>
            <Show
              when={canOpen(props.entry)}
              fallback={
                <Show when={describeStep(props.entry)}>
                  {(fact) => <span class={styles.fact}>{fact()}</span>}
                </Show>
              }
            >
              <StepsButton entry={props.entry} open={open()} onToggle={() => props.onToggle()} />
            </Show>
          </div>
        </div>
        {/* The steps under an open row say it all. */}
        <Show when={!open()}>
          <StepState work={props.work} target={target()} row={props.entry} />
          <StepActions
            work={props.work}
            target={target()}
            title={video().title}
            entry={props.entry}
          />
        </Show>
      </div>
      <Show when={open()}>
        <ul class={styles.steps} aria-label={`${video().title} 단계`}>
          <For each={props.entry.steps} keyed={(step) => step.kind}>
            {(step) => (
              <li class={styles.step}>
                <span class={styles.name}>
                  <Icon name={kinds[step().kind].icon} size={15} />
                  {kinds[step().kind].label}
                  <Show when={meterOf(step())?.amount}>
                    {(amount) => <span class={styles.amount}>{amount()}</span>}
                  </Show>
                </span>
                <StepState work={props.work} target={{ item: video().id, step: step() }} />
                <StepActions
                  work={props.work}
                  target={{ item: video().id, step: step() }}
                  title={video().title}
                />
                <Show when={gapsOf(step()).length}>
                  <ul class={styles.gaps} aria-label="빠진 구간">
                    <For each={gapsOf(step())}>{(gap) => <li>{gap}</li>}</For>
                  </ul>
                </Show>
              </li>
            )}
          </For>
        </ul>
      </Show>
    </li>
  );
}

/** Saves that wait for one sign-in. Opens the videos, each of which can leave the queue. */
export function SignInRow(props: {
  entries: readonly Entry[];
  work: Work;
  open: boolean;
  onToggle: () => void;
}) {
  const settings = useContext(SettingsContext);
  /** Why they wait, where that is the same for all. */
  const label = () => {
    const labels = new Set(props.entries.map(({ lead }) => lead.label));
    return labels.size === 1 ? [...labels][0] : undefined;
  };
  return (
    <li class={styles.row} data-open={props.open ? "" : undefined}>
      <div class={styles.line}>
        <div class={styles.picture}>
          <span class={styles.tile} data-tone="warning">
            <Icon name="key" size={20} />
          </span>
        </div>
        <div class={styles.text}>
          <h3 class={styles.title}>
            로그인하면 영상 {formatWhole(props.entries.length)}개를 이어서 저장해요
          </h3>
          <div class={styles.meta}>
            <span class={styles.channel}>
              {props.entries.map(({ video }) => video.title).join(", ")}
            </span>
            <button
              type="button"
              class={styles.toggle}
              data-row=""
              aria-expanded={props.open ? "true" : "false"}
              onClick={() => props.onToggle()}
            >
              영상 {formatWhole(props.entries.length)}개
              <Icon name="chevronDown" size={15} />
            </button>
          </div>
        </div>
        <div class={styles.state}>
          <StatusChip status="signInNeeded" label={label()} />
        </div>
        <div class={styles.actions}>
          <Button
            size="sm"
            variant="primary"
            onClick={() => settings.open(toControl("setting-sign-in"))}
          >
            로그인
          </Button>
        </div>
      </div>
      <Show when={props.open}>
        <ul class={styles.steps} aria-label="로그인이 필요한 영상">
          <For each={props.entries} keyed={(entry) => entry.video.id}>
            {(entry) => (
              <li class={styles.step}>
                <a
                  class={styles.title}
                  data-row=""
                  href={libraryHref(entry().video)}
                  title={entry().video.title}
                >
                  <MiddleCut text={entry().video.title} lines={1} />
                </a>
                <span class={styles.of}>{entry().video.channelName}</span>
                <StepActions
                  work={props.work}
                  target={{ item: entry().video.id, step: entry().lead }}
                  title={entry().video.title}
                  grouped
                />
              </li>
            )}
          </For>
        </ul>
      </Show>
    </li>
  );
}

/** The song detection model on its way before any analysis waits for it. */
export function ModelRow(props: { percent: number | null }) {
  return (
    <li class={styles.row}>
      <div class={styles.line}>
        <div class={styles.picture}>
          <span class={styles.tile}>
            <Icon name="music" size={20} />
          </span>
        </div>
        <div class={styles.text}>
          <h3 class={styles.title}>노래 구간 분석 모델</h3>
          <div class={styles.meta}>다 받으면 분석을 시작할 수 있어요</div>
        </div>
        <div class={styles.state}>
          <Progress
            label="모델 다운로드 중"
            value={props.percent}
            labelled={props.percent === null}
          />
        </div>
      </div>
    </li>
  );
}

/** Holds the place of a large row while the first read runs. */
export function WorkRowPlace() {
  return (
    <div class={styles.row} aria-hidden="true">
      <div class={styles.line}>
        <div class={styles.picture}>
          <Thumbnail shape="row" place />
        </div>
        <div class={styles.text}>
          <Bar width="60%" />
          <div class={styles.meta}>
            <Bar width="160px" />
          </div>
        </div>
        <div class={styles.state}>
          <Bar width="100%" />
          <Bar width="50%" />
        </div>
      </div>
    </div>
  );
}

/** Says how far the steps of a video are, and opens them. */
function StepsButton(props: { entry: Entry; open: boolean; onToggle: () => void }) {
  const says = () => describeSteps(props.entry);
  return (
    <button
      type="button"
      class={styles.toggle}
      aria-expanded={props.open ? "true" : "false"}
      aria-label={`${props.entry.video.title} ${says()}: ${props.entry.steps
        .map((step) => `${kinds[step.kind].label} ${step.label}`)
        .join(", ")}`}
      onClick={() => props.onToggle()}
    >
      {says()}
      <Icon name="chevronDown" size={15} />
    </button>
  );
}

const meterOf = (step: WorkStep) =>
  step.phase === "running" && step.state === "working" ? step.meter : undefined;

/** What a step does now, over its cause or over how far it is. */
function StepState(props: {
  work: Work;
  target: Target;
  /** The closed row that shows this step for all of its video. */
  row?: Entry;
}) {
  const step = () => props.target.step;
  /** Nothing is left to open that says more. */
  const last = () => !props.row || !canOpen(props.row);
  const plain = () => props.row !== undefined && step().plain === true;
  const beside = () => {
    const now = step();
    if (now.phase === "running" && now.state === "recording")
      return formatClock(Math.max(0, props.work.now() - Date.parse(now.started)) / 1000);
    if (now.phase !== "done") return undefined;
    const at = props.row ? (endOf(props.row) ?? now.at) : now.at;
    return at === undefined ? undefined : ago(at, props.work.now());
  };
  const reason = () => {
    const now = step();
    switch (now.phase) {
      case "running":
        return now.state === "recording" ? recorded(now) : undefined;
      case "done":
        // A closed row stays quiet about what is over.
        return props.row ? undefined : now.reason;
      default:
        return now.reason;
    }
  };
  function recorded({ delay, gaps, reconnects }: Recording) {
    const facts = delay ? [delay] : [];
    // The button of a recording alone says it already.
    if (gaps.length && props.row?.steps.length !== 1) facts.push(describeGaps(gaps));
    if (reconnects && last()) facts.push(`다시 연결 ${formatWhole(reconnects)}번`);
    return joinFacts(facts);
  }
  return (
    <div class={styles.state} data-plain={plain() ? "" : undefined}>
      <Show
        when={meterOf(step())}
        fallback={
          <>
            <Show when={!plain() || beside()}>
              <div class={styles.head}>
                <Show when={!plain()}>
                  <StatusChip status={step().status} label={step().label} />
                </Show>
                <Show when={beside()}>
                  <span class={styles.beside}>{beside()}</span>
                </Show>
              </div>
            </Show>
            <Show when={reason()}>
              {(reason) => <Reason text={reason()} error={errorOf(step())} fix={fixOf(step())} />}
            </Show>
          </>
        }
      >
        {(meter) => (
          <Progress
            label={step().label}
            note={props.work.left(props.target)}
            value={meter().value}
            labelled={meter().value === null}
          />
        )}
      </Show>
    </div>
  );
}

type Recording = Extract<WorkStep, { state: "recording" }>;

const errorOf = (step: WorkStep) => ("error" in step ? step.error : undefined);

/** Where trying again is not enough, the cause leads to the settings that fix it. */
const fixOf = (step: WorkStep) =>
  step.phase === "problem" && step.state === "failed" && step.again ? step.fix : undefined;

/** Why a step is where it is, with the raw error to copy where there is one. */
function Reason(props: { text: string; error?: string; fix?: Fix }) {
  const settings = useContext(SettingsContext);
  /** The last word keeps the arrow on its line. */
  const cut = () => props.text.lastIndexOf(" ") + 1;
  return (
    <div class={styles.reason} data-fix={props.fix ? "" : undefined}>
      <Show when={props.fix} fallback={props.text}>
        {(fix) => (
          <button type="button" class={styles.fix} onClick={() => settings.open(toControl(fix()))}>
            {props.text.slice(0, cut())}
            <span class={styles.last}>
              {props.text.slice(cut())}
              <Icon name="chevronRight" size={14} />
            </span>
          </button>
        )}
      </Show>
      <Show when={props.error}>{(error) => <CopyError error={error()} />}</Show>
    </div>
  );
}

/** Going on, then stopping or clearing, at the same place in every row. */
function StepActions(props: {
  work: Work;
  target: Target;
  /** Names the video in every button. */
  title: string;
  /** Clears all of a finished video at once. */
  entry?: Entry;
  /** The group of the video leads to the sign-in. */
  grouped?: boolean;
}) {
  const sings = useContext(Singing);
  const settings = useContext(SettingsContext);
  const step = () => props.target.step;
  const named = (label: string) => `${props.title} ${kinds[step().kind].label} ${label}`;
  const main = (): { label: string; run: () => void; primary?: boolean } | undefined => {
    const now = step();
    if (now.phase === "problem" && now.state === "blocked")
      return props.grouped
        ? undefined
        : {
            label: places[now.fix],
            run: () => settings.open(toControl(now.fix)),
            primary: true,
          };
    if ((now.phase === "problem" || now.phase === "done") && "again" in now && now.again)
      return { label: retries[now.kind], run: () => props.work.again([props.target]) };
    const result = now.phase === "done" ? now.result : undefined;
    if (!result) return undefined;
    const show =
      "href" in result
        ? () => go(result.href)
        : () => sings?.({ item: props.target.item, title: props.title, version: result.singing });
    return { label: "결과 보기", run: show };
  };
  const stop = () => {
    const now = step();
    return "stop" in now ? now.stop : undefined;
  };
  const clears = () => {
    const now = step();
    return now.phase === "done" || (now.phase === "problem" && now.state === "failed");
  };
  function clear() {
    const { item } = props.target;
    // A finished row clears whole. A failure clears alone, and the row shows what is left.
    const steps = props.entry && step().phase === "done" ? props.entry.steps : [props.target.step];
    props.work.dismiss(steps.map((own) => ({ item, step: own })));
  }
  return (
    <div class={styles.actions}>
      <Show when={main()}>
        {(main) => (
          <Button
            size="sm"
            variant={main().primary ? "primary" : "secondary"}
            aria-label={named(main().label)}
            onClick={() => main().run()}
          >
            {main().label}
          </Button>
        )}
      </Show>
      <Show when={stop()}>
        {(stop) => (
          <Show
            when={stop().does === "finish"}
            fallback={
              <span data-end="">
                {/* The cross takes a row off the list, and work that runs is more than a row. */}
                <IconButton
                  icon={step().phase === "running" ? "stop" : "close"}
                  iconSize={step().phase === "running" ? 14 : undefined}
                  size="sm"
                  label={named(stop().label)}
                  hint={`${kinds[step().kind].label} 취소`}
                  disabled={stop().disabled}
                  onClick={() => props.work.stop([props.target])}
                />
              </span>
            }
          >
            <Button
              size="sm"
              aria-label={named(stop().label)}
              disabled={stop().disabled}
              onClick={() => props.work.stop([props.target])}
            >
              {stop().label}
            </Button>
          </Show>
        )}
      </Show>
      <Show when={clears()}>
        <span data-end="" class={step().phase === "done" ? styles.rare : undefined}>
          <IconButton
            icon="close"
            size="sm"
            label={named("목록에서 지우기")}
            hint="목록에서 지우기"
            onClick={clear}
          />
        </span>
      </Show>
    </div>
  );
}

/** Such as `4분 전`. */
function ago(at: number, now: number) {
  const minutes = Math.floor((now - at) / 60_000);
  if (minutes < 1) return "방금";
  if (minutes < 60) return `${minutes}분 전`;
  const hours = Math.floor(minutes / 60);
  return hours < 24 ? `${hours}시간 전` : `${Math.floor(hours / 24)}일 전`;
}
