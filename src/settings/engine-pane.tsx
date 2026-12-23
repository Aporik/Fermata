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
import { Read } from "../ui/components/read";
import { formatWhen } from "../ui/format";
import styles from "./panes.module.css";
import type { SettingsState } from "./state";
import type { ControlId } from "./target";
import type { YtDlp } from "./yt-dlp";

const channels: { value: YtDlpChannel; label: string }[] = [
  { value: "nightly", label: "최신 수정판" },
  { value: "stable", label: "정식 버전" },
  { value: "bundled", label: "앱에 포함된 버전" },
];

/** Something else than what was asked for arrived, and the log says what. */
const refused = "받은 파일이 올바르지 않아 설치하지 않았어요";

const failures = {
  network: "GitHub에 연결하지 못했어요",
  limited: "GitHub가 요청을 제한했어요",
  signature: refused,
  checksum: refused,
  version: refused,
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
        failure="다운로드 도구 상태를 읽지 못했어요"
        loading={<EngineSkeleton />}
      >
        {(status) => <EngineRows ytDlp={ytDlp()} status={status()} />}
      </Read>
      <Show when={ytDlp().status()?.current?.downloaded}>
        <div class={styles.foot}>
          <Button size="sm" variant="ghost" icon="link" onClick={() => ytDlp().openRelease()}>
            릴리스와 라이선스
          </Button>
        </div>
      </Show>
    </>
  );
}

function EngineRows(props: { ytDlp: YtDlp; status: YtDlpStatus }) {
  const updates = () => props.status.channel !== "bundled";
  /** The bundled yt-dlp is never checked, so another channel is what brings a newer one. */
  const stuck = () => !updates() && props.status.current !== null;
  const quiet = () => {
    const { current, checking, lastCheck } = props.status;
    return current !== null && !checking && (!updates() || !lastCheck);
  };
  const checking = () => props.ytDlp.running() === "check";
  return (
    <SettingBox>
      <SettingRow
        name={
          <>
            yt-dlp <span class={styles.version}>{props.status.current?.version}</span>
          </>
        }
        note={quiet() ? undefined : <EngineNote status={props.status} />}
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
              도구 다운로드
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
            업데이트 확인
          </Button>
        </Show>
      </SettingRow>
      <SettingRow name="다운로드할 버전">
        <Segmented
          id={stuck() ? TOOL : undefined}
          label="다운로드할 버전"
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

/**
 * A check without a failure shows when it ran, not that this is the newest version: the person may
 * have gone back or changed the channel since.
 */
function EngineNote(props: { status: YtDlpStatus }) {
  return (
    <Switch
      fallback={
        <Show
          when={failureOf(props.status)}
          fallback={
            <Show when={props.status.lastCheck}>
              {(check) => <>마지막 확인 {formatWhen(check().at)}</>}
            </Show>
          }
        >
          {(failure) => <StatusChip status="failed" label={failure()} />}
        </Show>
      }
    >
      <Match when={props.status.checking}>
        <StatusChip status="collecting" label="확인하는 중" />
      </Match>
      <Match when={!props.status.current}>
        <span class={styles.outcome}>
          <StatusChip status="fileMissing" />
          <span>· {failureOf(props.status) ?? "영상을 다운로드하지 못해요"}</span>
        </span>
      </Match>
    </Switch>
  );
}

function EngineSkeleton() {
  return (
    <div class={skeleton.place} role="status" aria-label="다운로드 도구 상태 불러오는 중">
      <SettingBox>
        <SettingRow name={<Bar width="180px" />} note={<Bar width="220px" />} />
        <SettingRow name={<Bar width="90px" />} />
      </SettingBox>
    </div>
  );
}
