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
import type { ImportChannel, ImportFailure, ImportStatus } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { Field } from "../ui/components/field";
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
  duplicate: "이 YouTube 영상 ID를 가진 항목이 이미 있어요.",
  copy: "파일을 복사하지 못했어요.",
  archive: "아카이브에 저장하지 못했어요.",
};

interface Job {
  /** `null` until the app accepts the job. */
  id: number | null;
  file: string;
  status: ImportStatus;
}

function inState<S extends ImportStatus["state"]>(status: ImportStatus, state: S) {
  return status.state === state ? (status as Extract<ImportStatus, { state: S }>) : undefined;
}

const running = (status: ImportStatus) =>
  status.state === "probing" || status.state === "copying" || status.state === "publishing";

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
  const [chosen, setChosen] = createSignal<string>();
  const [file, setFile] = createSignal<string>();
  const [youtubeId, setYoutubeId] = createSignal("");
  const [job, setJob] = createSignal<Job>();

  const channel = createMemo(() => {
    const channels = library().channels;
    return channels.find((channel) => channel.id === chosen()) ?? channels[0];
  });
  const busy = () => {
    const current = job();
    return current !== undefined && running(current.status);
  };

  async function createChannel(name: string) {
    const created = await props.source.createChannel(name);
    setChosen(created.id);
    void refresh(library);
  }

  async function pickFile() {
    const picked = await props.source.pickFile();
    if (picked) setFile(picked);
  }

  async function start() {
    const target = channel();
    const source = file();
    if (!target || !source) return;
    const id = youtubeId().trim();
    setJob({ id: null, file: source, status: { state: "probing" } });
    const update = (status: ImportStatus) => {
      setJob((current) => current && { ...current, status });
      if (status.state === "done") {
        setFile(undefined);
        setYoutubeId("");
        void refresh(library);
      }
    };
    try {
      const jobId = await props.source.start(
        { channel: target.id, source, youtubeId: id === "" ? null : id },
        update,
      );
      setJob((current) => current && { ...current, id: jobId });
    } catch (error) {
      update({ state: "failed", reason: "copy", detail: String(error) });
    }
  }

  return (
    <>
      <PageTitle
        action={<NewChannel onCreate={createChannel} primary={library().channels.length === 0} />}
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
      <Show
        when={channel()}
        fallback={
          <Empty icon="folder" title="채널이 없어요">
            파일을 담을 채널을 먼저 만들어 주세요.
          </Empty>
        }
      >
        {(current) => (
          <>
            <form
              class={styles.form}
              onSubmit={(event) => {
                event.preventDefault();
                void start();
              }}
            >
              <Select
                label="채널"
                value={current().id}
                options={library().channels.map((channel) => ({
                  value: channel.id,
                  label: channel.name,
                }))}
                disabled={busy()}
                onChange={setChosen}
              />
              <div class={styles.file}>
                <span class={styles.label}>파일</span>
                <div class={styles.picker}>
                  <Button icon="folder" disabled={busy()} onClick={pickFile}>
                    파일 선택
                  </Button>
                  <span class={styles.path} title={file()}>
                    {file() ? fileName(file()!) : "선택한 파일이 없어요"}
                  </span>
                </div>
              </div>
              <Field
                label="YouTube 영상 ID"
                description="원본 영상을 알 때만 적어 주세요."
                placeholder="dQw4w9WgXcQ"
                value={youtubeId()}
                disabled={busy()}
                onValueChange={(value: string) => setYoutubeId(value)}
              />
              <div class={styles.submit}>
                <Button
                  type="submit"
                  variant="primary"
                  icon="download"
                  disabled={busy() || !file() || library().missingTool !== null}
                >
                  가져오기
                </Button>
              </div>
            </form>
            <Show when={job()}>
              {(current) => <JobCard job={current()} source={props.source} />}
            </Show>
            <Items channel={current()} source={props.source} />
          </>
        )}
      </Show>
    </>
  );
}

function NewChannel(props: { primary: boolean; onCreate: (name: string) => Promise<void> }) {
  const [open, setOpen] = createSignal(false);
  return (
    <Popover
      title="새 채널"
      align="end"
      open={open()}
      onOpenChange={setOpen}
      trigger={(trigger) => (
        <Button {...trigger} variant={props.primary ? "primary" : "secondary"} size="sm" icon="add">
          새 채널
        </Button>
      )}
    >
      <NameForm
        focused
        label="채널 이름"
        placeholder="채널 이름"
        submitLabel="만들기"
        onSubmit={(name) => {
          setOpen(false);
          void props.onCreate(name);
        }}
      />
    </Popover>
  );
}

function JobCard(props: { job: Job; source: ImportSource }) {
  const status = () => props.job.status;
  return (
    <section class={styles.job} aria-label="가져오기 상태">
      <p class={styles.jobFile} title={props.job.file}>
        {fileName(props.job.file)}
      </p>
      <Switch>
        <Match when={running(status())}>
          <div class={styles.progress}>
            <Progress label={progressLabel(status())} value={progressValue(status())} />
            <Button
              variant="outline"
              size="sm"
              icon="close"
              disabled={props.job.id === null || status().state === "publishing"}
              onClick={() => props.job.id !== null && props.source.cancel(props.job.id)}
            >
              취소
            </Button>
          </div>
        </Match>
        <Match when={inState(status(), "done")}>
          {(done) => (
            <div class={styles.outcome}>
              <StatusChip status="saved" />
              <span>아카이브에 가져왔어요.</span>
              <Button size="sm" icon="play" onClick={() => props.source.open(done().item)}>
                열기
              </Button>
            </div>
          )}
        </Match>
        <Match when={status().state === "cancelled"}>
          <p class={styles.outcome}>
            <Icon name="close" size={16} />
            가져오기를 취소했어요. 원본 파일은 그대로예요.
          </p>
        </Match>
        <Match when={inState(status(), "failed")}>
          {(failed) => (
            <Alert tone="danger" title={failures[failed().reason]}>
              {failed().detail}
            </Alert>
          )}
        </Match>
      </Switch>
    </section>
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

function fileName(path: string) {
  return path.split(/[\\/]/).pop() ?? path;
}
