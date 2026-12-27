import { Match, Show, Switch } from "solid-js";
import type { UpdateFailure, YtDlpChannel, YtDlpStatus } from "../desktop/bindings";
import { Button } from "../ui/components/button";
import { Failed } from "../ui/components/failed";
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
  { value: "nightly", label: "Nightly" },
  { value: "stable", label: "Stable" },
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

/** The yt-dlp that saves run, with its updates. */
export function EnginePane(props: { state: SettingsState }) {
  return (
    <>
      <Show when={props.state.ytDlp.problem()}>
        {(message) => (
          <Failed
            title="요청을 처리하지 못했어요"
            error={message()}
            onDismiss={() => props.state.ytDlp.dismiss()}
          />
        )}
      </Show>
      <Read
        from={props.state.ytDlp.reading}
        failure="다운로드 도구 상태를 읽지 못했어요"
        loading={<ToolSkeleton />}
      >
        {(status) => <ToolRows ytDlp={props.state.ytDlp} status={status()} />}
      </Read>
      <Show when={props.state.ytDlp.status()?.current?.downloaded}>
        <div class={styles.foot}>
          <Button
            size="sm"
            variant="ghost"
            icon="link"
            onClick={() => props.state.ytDlp.openRelease()}
          >
            릴리스와 라이선스
          </Button>
        </div>
      </Show>
    </>
  );
}

function ToolRows(props: { ytDlp: YtDlp; status: YtDlpStatus }) {
  const quiet = () => {
    const { current, checking, lastCheck } = props.status;
    return current !== null && !checking && !lastCheck;
  };
  const missing = () => props.status.current === null;
  return (
    <SettingBox>
      <SettingRow
        name={
          <>
            yt-dlp <span class={styles.version}>{props.status.current?.version}</span>
          </>
        }
        note={quiet() ? undefined : <ToolNote status={props.status} />}
      >
        <Button
          id={TOOL}
          size="sm"
          variant={missing() ? "primary" : undefined}
          icon={missing() ? "download" : "refresh"}
          disabled={props.ytDlp.busy() && props.ytDlp.running() !== "check"}
          onClick={() => props.ytDlp.check()}
        >
          {missing() ? "도구 다운로드" : "업데이트 확인"}
        </Button>
      </SettingRow>
      <SettingRow name="업데이트 채널">
        <Segmented
          label="업데이트 채널"
          value={props.status.channel}
          options={channels}
          onChange={(channel) => void props.ytDlp.setChannel(channel)}
          busy={props.ytDlp.busy()}
        />
      </SettingRow>
    </SettingBox>
  );
}

/** A check without a failure shows when it ran, as a newer version can be out since. */
function ToolNote(props: { status: YtDlpStatus }) {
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

function ToolSkeleton() {
  return (
    <div class={skeleton.place} role="status" aria-label="다운로드 도구 상태 불러오는 중">
      <SettingBox>
        <SettingRow name={<Bar width="180px" />} note={<Bar width="220px" />} />
        <SettingRow name={<Bar width="90px" />} />
      </SettingBox>
    </div>
  );
}
