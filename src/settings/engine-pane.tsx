import { Match, Show, Switch } from "solid-js";
import type { UpdateFailure, YtDlpChannel, YtDlpStatus } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import { Segmented } from "../ui/components/segmented";
import { SettingBox, SettingRow } from "../ui/components/setting-row";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { StatusChip } from "../ui/components/status";
import { formatWhen } from "../ui/format";
import { Read } from "../ui/components/read";
import styles from "./panes.module.css";
import type { SettingsState } from "./state";
import type { ControlId } from "./target";
import type { YtDlp } from "./yt-dlp";

const channels: { value: YtDlpChannel; label: string }[] = [
  { value: "nightly", label: "나이틀리" },
  { value: "stable", label: "안정" },
  { value: "bundled", label: "앱에 포함된 버전" },
];

const channelNotes = {
  nightly: "가장 먼저 나오는 수정판을 받아요.",
  stable: "정식으로 나온 버전만 받아요.",
  bundled: "새 버전을 확인하지 않아요.",
} satisfies Record<YtDlpChannel, string>;

const failures = {
  network: "GitHub에 연결하지 못했어요",
  limited: "GitHub가 요청을 제한했어요. 나중에 다시 확인해요",
  signature: "서명이 맞지 않아 설치하지 않았어요",
  checksum: "체크섬이 맞지 않아 설치하지 않았어요",
  version: "내려받은 yt-dlp가 버전을 알리지 않아 설치하지 않았어요",
  storage: "도구 폴더에 쓰지 못했어요",
} satisfies Record<UpdateFailure, string>;

const TOOL: ControlId = "setting-tool";

/** What the last check could not do. */
export function failureOf(status: YtDlpStatus): string | undefined {
  const outcome = status.lastCheck?.outcome;
  return outcome?.kind === "failed" ? failures[outcome.failure] : undefined;
}

/** The yt-dlp that saves run, with its updates and the way back. */
export function EnginePane(props: { state: SettingsState }) {
  const ytDlp = () => props.state.ytDlp;
  return (
    <>
      <Show when={ytDlp().problem()}>
        {(message) => (
          <div class={styles.problem}>
            <Alert
              tone="danger"
              title="요청을 처리하지 못했어요"
              action={<Button onClick={() => ytDlp().dismiss()}>닫기</Button>}
            >
              <ErrorText error={message()} />
            </Alert>
          </div>
        )}
      </Show>
      <Read
        from={ytDlp().reading}
        failure="yt-dlp 상태를 읽지 못했어요"
        loading={<EngineSkeleton />}
      >
        {(status) => <EngineRows ytDlp={ytDlp()} status={status()} />}
      </Read>
      <div class={styles.foot}>
        <p>
          새 yt-dlp는 GitHub 릴리스에서 받아 서명을 확인한 뒤 써요. 소스와 라이선스 고지도 릴리스에
          있어요.
        </p>
        <Show when={ytDlp().status()?.current?.downloaded}>
          <Button size="sm" variant="ghost" icon="link" onClick={() => ytDlp().openRelease()}>
            릴리스와 고지
          </Button>
        </Show>
      </div>
    </>
  );
}

function EngineRows(props: { ytDlp: YtDlp; status: YtDlpStatus }) {
  const updates = () => props.status.channel !== "bundled";
  /** The bundled yt-dlp is never checked, so another channel is what brings a newer one. */
  const stuck = () => !updates() && props.status.current !== null;
  const checking = () => props.ytDlp.running() === "check";
  return (
    <SettingBox>
      <SettingRow
        name={
          <>
            yt-dlp <span class={styles.version}>{props.status.current?.version}</span>
          </>
        }
        note={<EngineNote status={props.status} />}
      >
        <Show
          when={props.status.current}
          fallback={
            <Button
              id={TOOL}
              size="sm"
              variant="primary"
              icon="download"
              disabled={props.ytDlp.busy() && !checking()}
              onClick={() => (updates() ? props.ytDlp.check() : props.ytDlp.setChannel("nightly"))}
            >
              도구 받기
            </Button>
          }
        >
          <Button
            id={stuck() ? undefined : TOOL}
            size="sm"
            icon="refresh"
            disabled={!updates() || (props.ytDlp.busy() && !checking())}
            onClick={() => props.ytDlp.check()}
          >
            지금 확인
          </Button>
        </Show>
      </SettingRow>
      <SettingRow name="업데이트 채널" note={channelNotes[props.status.channel]}>
        <Segmented
          id={stuck() ? TOOL : undefined}
          label="업데이트 채널"
          value={props.status.channel}
          options={channels}
          onChange={(channel) => void props.ytDlp.setChannel(channel)}
          busy={props.ytDlp.busy()}
        />
      </SettingRow>
      <Show when={updates() && props.status.previous}>
        {(previous) => (
          <SettingRow name="이전 버전" note={<span class={styles.version}>{previous()}</span>}>
            <Button
              size="sm"
              icon="history"
              disabled={props.ytDlp.busy() && props.ytDlp.running() !== "rollBack"}
              onClick={() => props.ytDlp.rollBack()}
            >
              되돌리기
            </Button>
          </SettingRow>
        )}
      </Show>
    </SettingBox>
  );
}

function EngineNote(props: { status: YtDlpStatus }) {
  const at = () => props.status.lastCheck && formatWhen(props.status.lastCheck.at);
  const updated = () => {
    const outcome = props.status.lastCheck?.outcome;
    return outcome?.kind === "updated" ? outcome.tag : undefined;
  };
  return (
    <Switch fallback={`최신 버전이에요 · ${at()}`}>
      <Match when={props.status.checking}>
        <StatusChip status="collecting" label="확인하는 중" />
      </Match>
      <Match when={!props.status.current}>
        <span class={styles.outcome}>
          <StatusChip status="fileMissing" />
          <span>· {failureOf(props.status) ?? "영상을 받지 못해요"}</span>
        </span>
      </Match>
      <Match when={props.status.channel === "bundled"}>앱에 포함된 버전을 써요</Match>
      <Match when={!props.status.lastCheck}>아직 확인하지 않았어요</Match>
      <Match when={failureOf(props.status)}>
        {(failure) => (
          <span class={styles.outcome}>
            <StatusChip status="failed" label={failure()} />
            <span>· {at()}</span>
          </span>
        )}
      </Match>
      <Match when={updated()}>
        {(tag) => (
          <>
            {tag()} 버전으로 업데이트했어요 · {at()}
          </>
        )}
      </Match>
    </Switch>
  );
}

function EngineSkeleton() {
  return (
    <div class={skeleton.place} role="status" aria-label="yt-dlp 상태 불러오는 중">
      <SettingBox>
        <SettingRow name={<Bar width="180px" />} note={<Bar width="220px" />} />
        <SettingRow name={<Bar width="90px" />} note={<Bar width="200px" />} />
      </SettingBox>
    </div>
  );
}
