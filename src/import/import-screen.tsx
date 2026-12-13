import {
  createMemo,
  createSignal,
  Errored,
  For,
  Loading,
  Match,
  refresh,
  Show,
  Switch,
} from "solid-js";
import type {
  EntryId,
  ImportChannel,
  ImportFailure,
  ImportPlan,
  ImportStatus,
  PlanEntry,
  PlanGroup,
  Target,
  Unsupported,
  Verdict,
} from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { PageTitle, SectionHead } from "../ui/components/heading";
import { Icon } from "../ui/components/icon";
import { NameForm } from "../ui/components/name-form";
import { Popover } from "../ui/components/popover";
import { Progress } from "../ui/components/progress";
import { Select } from "../ui/components/select";
import { StatusChip } from "../ui/components/status";
import { Page, Panel } from "../ui/layout/panel";
import styles from "./import-screen.module.css";
import type { ImportSource } from "./import-source";

const failures: Record<ImportFailure, string> = {
  missingTool: "ffmpeg를 찾지 못했어요.",
  unreadable: "파일을 읽을 수 없어요.",
  unsupported: "오디오나 영상이 없는 파일이에요.",
  alreadyImporting: "이 파일을 이미 가져오고 있어요.",
  insideArchive: "아카이브 안에 있는 파일은 가져올 수 없어요.",
  invalidYoutubeId: "YouTube 영상 ID는 영문, 숫자, -, _로 된 11자예요.",
  duplicate: "이 YouTube 영상을 담은 항목이 이미 있어요.",
  alreadyImported: "이 파일은 이미 가져왔어요.",
  copy: "파일을 복사하지 못했어요.",
  archive: "아카이브에 저장하지 못했어요.",
};

const unsupported: Record<Unsupported, string> = {
  noMedia: "오디오나 영상이 없는 파일이에요.",
  incomplete: "아직 다 받지 않은 파일이에요.",
  insideArchive: "아카이브 안에 있는 파일이에요.",
  unreadable: "파일을 읽을 수 없어요.",
};

function verdictNote(verdict: Verdict) {
  switch (verdict.kind) {
    case "ready":
      return null;
    case "attach":
      return "미디어가 없던 항목에 붙여요.";
    case "duplicate":
      return "이 영상은 이미 아카이브에 있어요.";
    case "duplicateInBatch":
      return "같은 영상을 이 목록에서 먼저 가져와요.";
    case "alreadyImported":
      return "이미 가져온 파일이에요.";
    case "unsupported":
      return unsupported[verdict.reason];
  }
}

const imports = (verdict: Verdict) => verdict.kind === "ready" || verdict.kind === "attach";

const running = (status: ImportStatus | undefined) =>
  status?.state === "queued" ||
  status?.state === "probing" ||
  status?.state === "copying" ||
  status?.state === "publishing";

function inState<S extends ImportStatus["state"]>(status: ImportStatus | undefined, state: S) {
  return status?.state === state ? (status as Extract<ImportStatus, { state: S }>) : undefined;
}

export function ImportScreen(props: { source: ImportSource }) {
  return (
    <div class={styles.screen}>
      <Panel>
        <Page>
          <Errored
            fallback={(error, retry) => (
              <div class={styles.notice} role="alert">
                <p>아카이브를 열지 못했어요.</p>
                <p class={styles.detail}>{String(error())}</p>
                <Button icon="refresh" onClick={retry}>
                  다시 시도
                </Button>
              </div>
            )}
          >
            <Loading
              fallback={
                <p class={[styles.notice, styles.loading]} role="status">
                  아카이브를 열고 있어요.
                </p>
              }
            >
              <Importer source={props.source} />
            </Loading>
          </Errored>
        </Page>
      </Panel>
    </div>
  );
}

function Importer(props: { source: ImportSource }) {
  const library = createMemo(() => props.source.library());
  const [planning, setPlanning] = createSignal(false);
  const [found, setFound] = createSignal(0);
  const [plan, setPlan] = createSignal<ImportPlan>();
  const [problem, setProblem] = createSignal<string>();
  const [batch, setBatch] = createSignal<number>();
  const [statuses, setStatuses] = createSignal<Record<EntryId, ImportStatus>>({});

  const importing = () => Object.values(statuses()).some(running);
  const ready = () =>
    (plan()?.groups ?? [])
      .filter((group) => group.target.kind !== "unassigned")
      .flatMap((group) => group.entries)
      .filter((entry) => imports(entry.verdict)).length;

  async function pick(folder: boolean) {
    const paths = await props.source.pick(folder);
    if (paths.length === 0) return;
    setPlan(undefined);
    setBatch(undefined);
    setStatuses({});
    setProblem(undefined);
    setFound(0);
    setPlanning(true);
    try {
      const planned = await props.source.plan(paths, (found) => {
        if (found.kind === "entry") setFound((count) => count + 1);
      });
      setPlan(planned);
    } catch (error) {
      setProblem(String(error));
    } finally {
      setPlanning(false);
    }
  }

  async function move(ids: EntryId[], target: Target) {
    const current = plan();
    if (current) setPlan(await props.source.move(current, ids, target));
  }

  async function start() {
    const current = plan();
    if (!current) return;
    try {
      const started = await props.source.start(current, ({ entry, status }) => {
        setStatuses((all) => ({ ...all, [entry]: status }));
        if (status.state === "done") void refresh(library);
      });
      setBatch(started);
    } catch (error) {
      setProblem(String(error));
    }
  }

  return (
    <>
      <PageTitle
        action={
          <div class={styles.actions}>
            <Button
              size="sm"
              icon="fileText"
              disabled={planning() || importing()}
              onClick={() => pick(false)}
            >
              파일 선택
            </Button>
            <Button
              size="sm"
              icon="folder"
              disabled={planning() || importing()}
              onClick={() => pick(true)}
            >
              폴더 선택
            </Button>
          </div>
        }
      >
        파일 가져오기
      </PageTitle>
      <p class={styles.archive} title={library().archive}>
        <Icon name="folder" size={16} />
        {library().archive}
      </p>
      <Show when={library().missingTool}>
        {(detail) => (
          <Alert tone="danger" title="ffmpeg를 찾지 못했어요">
            {detail()}
          </Alert>
        )}
      </Show>
      <Show when={problem()}>
        {(detail) => (
          <Alert tone="danger" title="가져오지 못했어요">
            {detail()}
          </Alert>
        )}
      </Show>
      <Show when={planning()}>
        <div class={styles.planning}>
          <Progress label={`파일을 읽고 있어요. ${found()}개 찾았어요.`} value={null} />
        </div>
      </Show>
      <Show
        when={plan()}
        fallback={
          <Show when={!planning()}>
            <Empty icon="folder" title="가져올 파일을 골라 주세요">
              무엇을 어느 채널로 가져올지 먼저 보여 드려요.
            </Empty>
          </Show>
        }
      >
        {(current) => (
          <>
            <For each={current().groups} keyed={(group) => targetKey(group.target)}>
              {(group) => (
                <Group
                  group={group()}
                  plan={current()}
                  channels={library().channels}
                  statuses={statuses()}
                  locked={batch() !== undefined}
                  onMove={move}
                  onCancel={(entry) => {
                    const id = batch();
                    if (id !== undefined) void props.source.cancel(id, entry);
                  }}
                  onOpen={(item) => props.source.open(item)}
                />
              )}
            </For>
            <Show when={current().orphans.length > 0}>
              <section class={styles.group}>
                <SectionHead count={current().orphans.length} note="같은 이름의 미디어가 없어요">
                  가져오지 않는 파일
                </SectionHead>
                <ul class={styles.list}>
                  <For each={current().orphans} keyed={(sidecar) => sidecar.path}>
                    {(sidecar) => (
                      <li class={styles.item} title={sidecar().path}>
                        <Icon name="fileText" size={18} />
                        <span class={styles.title}>{fileName(sidecar().path)}</span>
                      </li>
                    )}
                  </For>
                </ul>
              </section>
            </Show>
            <div class={styles.submit}>
              <Show
                when={importing()}
                fallback={
                  <Button
                    variant="primary"
                    icon="download"
                    disabled={
                      ready() === 0 || batch() !== undefined || library().missingTool !== null
                    }
                    onClick={start}
                  >
                    {`${ready()}개 가져오기`}
                  </Button>
                }
              >
                <Button
                  variant="outline"
                  icon="close"
                  onClick={() => {
                    const id = batch();
                    if (id !== undefined) void props.source.cancel(id, null);
                  }}
                >
                  모두 취소
                </Button>
              </Show>
            </div>
          </>
        )}
      </Show>
      <For each={library().channels} keyed={(channel) => channel.id}>
        {(channel) => <Items channel={channel()} source={props.source} />}
      </For>
    </>
  );
}

function targetKey(target: Target) {
  switch (target.kind) {
    case "existing":
      return `existing:${target.channel}`;
    case "new":
      return `new:${target.source?.id ?? ""}:${target.name}`;
    case "unassigned":
      return "unassigned";
  }
}

function targetLabel(target: Target, channels: ImportChannel[]) {
  switch (target.kind) {
    case "existing":
      return channels.find((channel) => channel.id === target.channel)?.name ?? "알 수 없는 채널";
    case "new":
      return `새 채널: ${target.name}`;
    case "unassigned":
      return "채널 미지정";
  }
}

/** Every target a group can move to: existing channels, proposed ones, and none. */
function targets(plan: ImportPlan, channels: ImportChannel[]) {
  const all: Target[] = [
    ...channels.map((channel): Target => ({ kind: "existing", channel: channel.id })),
    ...plan.groups.map((group) => group.target).filter((target) => target.kind === "new"),
    { kind: "unassigned" },
  ];
  return all.map((target) => ({
    value: targetKey(target),
    label: targetLabel(target, channels),
    target,
  }));
}

function Group(props: {
  group: PlanGroup;
  plan: ImportPlan;
  channels: ImportChannel[];
  statuses: Record<EntryId, ImportStatus>;
  locked: boolean;
  onMove: (ids: EntryId[], target: Target) => Promise<void>;
  onCancel: (entry: EntryId) => void;
  onOpen: (item: string) => void;
}) {
  const options = () => targets(props.plan, props.channels);
  const ids = () => props.group.entries.map((entry) => entry.id);
  return (
    <section class={styles.group}>
      <SectionHead
        count={props.group.entries.length}
        note={
          props.group.target.kind === "unassigned"
            ? "채널을 고르기 전에는 가져오지 않아요"
            : undefined
        }
        action={
          <Show when={!props.locked}>
            <NewChannel
              onCreate={(name) => props.onMove(ids(), { kind: "new", name, source: null })}
            />
          </Show>
        }
      >
        <span class={styles.target}>
          <Show when={props.group.target.kind === "new" && props.group.target.source}>
            <Icon name="youtube" size={16} />
          </Show>
          {targetLabel(props.group.target, props.channels)}
        </span>
      </SectionHead>
      <div class={styles.retarget}>
        <Select
          label="받을 채널"
          value={targetKey(props.group.target)}
          options={options()}
          disabled={props.locked}
          onChange={(key) => {
            const option = options().find((option) => option.value === key);
            if (option) void props.onMove(ids(), option.target);
          }}
        />
      </div>
      <ul class={styles.list}>
        <For each={props.group.entries} keyed={(entry) => entry.id}>
          {(entry) => (
            <Entry
              entry={entry()}
              status={props.statuses[entry().id]}
              onCancel={() => props.onCancel(entry().id)}
              onOpen={props.onOpen}
            />
          )}
        </For>
      </ul>
    </section>
  );
}

function Entry(props: {
  entry: PlanEntry;
  status: ImportStatus | undefined;
  onCancel: () => void;
  onOpen: (item: string) => void;
}) {
  const details = () =>
    [
      fileName(props.entry.media),
      props.entry.sidecars.length > 0 ? `함께 가져올 파일 ${props.entry.sidecars.length}개` : null,
      props.entry.size === null ? null : bytes(props.entry.size),
    ]
      .filter(Boolean)
      .join(" · ");
  return (
    <li class={styles.entry} title={props.entry.media}>
      <div class={styles.entryText}>
        <span class={styles.title}>{props.entry.title}</span>
        <span class={styles.meta}>{details()}</span>
        <Show when={verdictNote(props.entry.verdict)}>
          {(note) => <span class={styles.meta}>{note()}</span>}
        </Show>
      </div>
      <Switch>
        <Match when={inState(props.status, "queued")}>
          <StatusChip status="queued" />
          <Button size="sm" variant="ghost" icon="close" onClick={props.onCancel}>
            취소
          </Button>
        </Match>
        <Match when={running(props.status)}>
          <div class={styles.progress}>
            <Progress label={progressLabel(props.status!)} value={progressValue(props.status!)} />
          </div>
          <Button
            size="sm"
            variant="ghost"
            icon="close"
            disabled={props.status?.state === "publishing"}
            onClick={props.onCancel}
          >
            취소
          </Button>
        </Match>
        <Match when={inState(props.status, "done")}>
          {(done) => (
            <>
              <StatusChip status="saved" />
              <Button
                size="sm"
                variant="ghost"
                icon="play"
                onClick={() => props.onOpen(done().item)}
              >
                열기
              </Button>
            </>
          )}
        </Match>
        <Match when={inState(props.status, "cancelled")}>
          <span class={styles.meta}>취소했어요</span>
        </Match>
        <Match when={inState(props.status, "failed")}>
          {(failed) => (
            <span class={styles.failure} title={failed().detail}>
              <StatusChip status="failed" />
              {failures[failed().reason]}
            </span>
          )}
        </Match>
      </Switch>
    </li>
  );
}

function NewChannel(props: { onCreate: (name: string) => Promise<void> }) {
  const [open, setOpen] = createSignal(false);
  return (
    <Popover
      title="새 채널"
      align="end"
      open={open()}
      onOpenChange={setOpen}
      trigger={(trigger) => (
        <Button {...trigger} variant="secondary" size="sm" icon="add">
          새 채널로
        </Button>
      )}
    >
      <NameForm
        focused
        label="채널 이름"
        placeholder="채널 이름"
        submitLabel="옮기기"
        onSubmit={(name) => {
          setOpen(false);
          void props.onCreate(name);
        }}
      />
    </Popover>
  );
}

function Items(props: { channel: ImportChannel; source: ImportSource }) {
  return (
    <section class={styles.items}>
      <SectionHead count={props.channel.items.length}>{props.channel.name}</SectionHead>
      <Show
        when={props.channel.items.length > 0}
        fallback={
          <Empty icon="film" title="가져온 파일이 없어요">
            가져온 파일은 이 채널에 쌓여요.
          </Empty>
        }
      >
        <ul class={styles.list}>
          <For each={props.channel.items} keyed={(item) => item.id}>
            {(item) => (
              <li class={styles.item}>
                <Icon name={item().media === "audio" ? "music" : "film"} size={18} />
                <span class={styles.title}>{item().title}</span>
                <Show when={item().missing}>
                  <StatusChip status="fileMissing" />
                </Show>
                <Button
                  size="sm"
                  variant="ghost"
                  icon="play"
                  disabled={item().media === null || item().missing}
                  onClick={() => props.source.open(item().id)}
                >
                  열기
                </Button>
              </li>
            )}
          </For>
        </ul>
      </Show>
    </section>
  );
}

function progressLabel(status: ImportStatus) {
  switch (status.state) {
    case "probing":
      return "파일을 확인하고 있어요";
    case "copying":
      return "복사하고 있어요";
    default:
      return "아카이브에 저장하고 있어요";
  }
}

function progressValue(status: ImportStatus) {
  if (status.state !== "copying" || !status.durationMs) return null;
  return Math.min(100, (status.positionMs / status.durationMs) * 100);
}

function bytes(size: number) {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = size;
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000;
    unit += 1;
  }
  return `${value.toFixed(unit === 0 ? 0 : 1)} ${units[unit]}`;
}

function fileName(path: string) {
  return path.split(/[\\/]/).pop() ?? path;
}
