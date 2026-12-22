import { AccountControls, createAccount } from "../account/account-controls";
import type { AccountSource } from "../account/source";
import type { SettingsSection } from "../channels/route";
import type { DownloadsSource } from "../downloads/source";
import { DetectionSwitch } from "../downloads/singing";
import { GenerationSwitch } from "../downloads/transcripts";
import { autoplay, setAutoplay } from "../player/playlist/autoplay";
import { glows, setGlows } from "../player/glow";
import { Match, Show, Switch as Cases, createEffect, createSignal } from "solid-js";
import type { UpdateFailure, YtDlpChannel, YtDlpCheck } from "../desktop/bindings";
import type { LiveSource } from "../live/source";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import { PageTitle, SectionHead } from "../ui/components/heading";
import { Segmented } from "../ui/components/segmented";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { StatusChip } from "../ui/components/status";
import { Switch } from "../ui/components/switch";
import { claimScroll } from "../ui/layout/kept-scroll";
import { Page, Panel } from "../ui/layout/panel";
import { ModelsSection } from "./models";
import { TrashSection } from "./trash-section";
import type { YtDlp } from "./yt-dlp";
import styles from "./settings-screen.module.css";

const channels: { value: YtDlpChannel; label: string }[] = [
  { value: "nightly", label: "나이틀리" },
  { value: "stable", label: "안정" },
  { value: "bundled", label: "앱에 포함된 버전" },
];

const failures = {
  network: "GitHub에 연결하지 못했어요",
  limited: "GitHub가 요청을 제한했어요. 나중에 다시 확인해요",
  signature: "서명이 맞지 않아 설치하지 않았어요",
  checksum: "체크섬이 맞지 않아 설치하지 않았어요",
  version: "내려받은 yt-dlp가 버전을 알리지 않아 설치하지 않았어요",
  storage: "도구 폴더에 쓰지 못했어요",
} satisfies Record<UpdateFailure, string>;

const when = new Intl.DateTimeFormat("ko-KR", { dateStyle: "medium", timeStyle: "short" });

function outcome(check: YtDlpCheck) {
  const result = check.outcome;
  switch (result.kind) {
    case "upToDate":
      return "최신 버전이에요";
    case "updated":
      return `${result.tag}(으)로 업데이트했어요`;
    case "failed":
      return failures[result.failure];
    default: {
      const _exhaustive: never = result;
      return _exhaustive;
    }
  }
}

const sectionId = (section: SettingsSection) => "settings-" + section;

export function SettingsScreen(props: {
  /** Opens there instead of at the top. */
  section: SettingsSection | undefined;
  downloads: DownloadsSource;
  account: AccountSource;
  /** An import runs or waits for a decision. */
  importing: boolean;
  ytDlp: YtDlp;
  trash: LiveSource;
  onTrashChanged: () => void;
  openLogs: () => Promise<void>;
}) {
  const account = createAccount(() => props.account);
  const status = () => props.ytDlp.status();
  const updates = () => status()?.channel !== "bundled";
  const [logProblem, setLogProblem] = createSignal<string>();
  function openLogs() {
    setLogProblem(undefined);
    props.openLogs().catch((error: unknown) => setLogProblem(String(error)));
  }
  createEffect(
    () => props.section,
    (section) => {
      if (!section) return;
      claimScroll();
      const place = document.getElementById(sectionId(section));
      place?.focus({ preventScroll: true });
      place?.scrollIntoView({ block: "start" });
    },
  );
  return (
    <Panel>
      <Page>
        <PageTitle>설정</PageTitle>
        <section class={styles.section}>
          <div class={styles.switches}>
            <Switch label="채널·검색 목록 자동 재생" checked={autoplay()} onChange={setAutoplay} />
            <Switch label="조명 효과" checked={glows()} onChange={setGlows} />
          </div>
        </section>
        <section class={styles.section}>
          <div class={styles.switches}>
            <DetectionSwitch source={props.downloads} />
            <GenerationSwitch
              label="스크립트 자동 생성"
              read={props.downloads.automaticTranscription}
              save={props.downloads.setAutomaticTranscription}
            />
            <GenerationSwitch
              label="요약 자동 생성"
              read={props.downloads.automaticSummary}
              save={props.downloads.setAutomaticSummary}
            />
          </div>
          <p class={styles.note}>자동 갱신이 켜져 있으면 저장이 끝난 방송에 적용돼요.</p>
        </section>
        <section id={sectionId("account")} class={styles.section} tabindex={-1}>
          <SectionHead>YouTube 계정</SectionHead>
          <AccountControls state={account} />
        </section>
        <section class={styles.section}>
          <SectionHead
            action={
              <Button icon="folder" onClick={() => (location.hash = "import")}>
                {props.importing ? "이어서 보기" : "가져오기"}
              </Button>
            }
          >
            파일 가져오기
          </SectionHead>
        </section>
        <div id={sectionId("summary")} class={styles.place} tabindex={-1}>
          <ModelsSection purpose="summary" title="요약 모델" source={props.downloads} />
        </div>
        <ModelsSection purpose="translation" title="번역 모델" source={props.downloads} />
        <section id={sectionId("yt-dlp")} class={styles.section} tabindex={-1}>
          <SectionHead
            note="다운로드 엔진"
            action={
              <Button
                icon={props.ytDlp.busy() ? "loading" : "refresh"}
                disabled={!status() || !updates() || props.ytDlp.busy()}
                onClick={() => props.ytDlp.check()}
              >
                지금 확인
              </Button>
            }
          >
            yt-dlp
          </SectionHead>
          <p class={styles.note}>
            Fermata는 앱에 포함된 것보다 새로운 yt-dlp를 GitHub 릴리스에서 받아, 서명을 확인한 뒤
            실행할 수 있어요. 받은 버전의 소스와 라이선스 고지는 릴리스 페이지에 있어요.
          </p>
          <Show when={props.ytDlp.problem()}>
            {(message) => (
              <div class={styles.problem}>
                <Alert
                  tone="danger"
                  title="요청을 처리하지 못했어요"
                  action={<Button onClick={() => props.ytDlp.dismiss()}>닫기</Button>}
                >
                  <ErrorText error={message()} />
                </Alert>
              </div>
            )}
          </Show>
          <Show
            when={status()}
            fallback={
              <Show when={props.ytDlp.loading()}>
                <YtDlpSkeleton />
              </Show>
            }
          >
            {(status) => (
              <dl class={styles.rows}>
                <dt>사용 중</dt>
                <dd>
                  <Show when={status().current} fallback={<StatusChip status="fileMissing" />}>
                    {(current) => (
                      <>
                        <Show when={current().version}>
                          {(version) => <span class={styles.version}>{version()}</span>}
                        </Show>
                        <span class={styles.meta}>
                          {current().downloaded ? "내려받음" : "앱에 포함됨"}
                        </span>
                        <Show when={current().downloaded}>
                          <Button
                            variant="ghost"
                            size="sm"
                            icon="link"
                            onClick={() => props.ytDlp.openRelease()}
                          >
                            릴리스와 고지
                          </Button>
                        </Show>
                      </>
                    )}
                  </Show>
                </dd>
                <dt>채널</dt>
                <dd>
                  <Segmented
                    label="yt-dlp 채널"
                    value={status().channel}
                    options={channels}
                    onChange={(channel) => props.ytDlp.setChannel(channel)}
                    disabled={props.ytDlp.busy()}
                  />
                </dd>
                <Show when={updates() && status().previous}>
                  {(previous) => (
                    <>
                      <dt>이전 버전</dt>
                      <dd>
                        <span class={styles.version}>{previous()}</span>
                        <Button
                          size="sm"
                          icon="history"
                          disabled={props.ytDlp.busy()}
                          onClick={() => props.ytDlp.rollBack()}
                        >
                          되돌리기
                        </Button>
                      </dd>
                    </>
                  )}
                </Show>
                <Show when={updates()}>
                  <dt>마지막 확인</dt>
                  <dd>
                    <Cases fallback={<span class={styles.meta}>아직 확인하지 않았어요</span>}>
                      <Match when={status().checking}>
                        <StatusChip status="collecting" label="확인하는 중" />
                      </Match>
                      <Match when={status().lastCheck}>
                        {(check) => (
                          <>
                            <span class={styles.meta}>{when.format(new Date(check().at))}</span>
                            <Show
                              when={check().outcome.kind === "failed"}
                              fallback={<span>{outcome(check())}</span>}
                            >
                              <StatusChip status="failed" label={outcome(check())} />
                            </Show>
                          </>
                        )}
                      </Match>
                    </Cases>
                  </dd>
                </Show>
              </dl>
            )}
          </Show>
        </section>
        <TrashSection source={props.trash} onChanged={() => props.onTrashChanged()} />
        <section class={styles.section}>
          <SectionHead
            note="알파"
            action={
              <Button icon="folder" onClick={openLogs}>
                폴더 열기
              </Button>
            }
          >
            진단 로그
          </SectionHead>
          <p class={styles.note}>
            모니터링, 저장, 계정 확인 기록을 이 컴퓨터에만 남기고 어디로도 보내지 않아요. 쿠키나
            계정 정보는 남기지 않고, 90일이 지난 기록은 지워요.
          </p>
          <Show when={logProblem()}>
            {(message) => (
              <div class={styles.problem}>
                <Alert
                  tone="danger"
                  title="로그 폴더를 열지 못했어요"
                  action={<Button onClick={() => setLogProblem(undefined)}>닫기</Button>}
                >
                  <ErrorText error={message()} />
                </Alert>
              </div>
            )}
          </Show>
        </section>
      </Page>
    </Panel>
  );
}

function YtDlpSkeleton() {
  return (
    <dl class={styles.rows}>
      <dt>사용 중</dt>
      <dd class={skeleton.place} role="status" aria-label="yt-dlp 상태 불러오는 중">
        <Bar width="180px" />
      </dd>
      <dt>채널</dt>
      <dd class={skeleton.place}>
        <Bar width="240px" />
      </dd>
      <dt>마지막 확인</dt>
      <dd class={skeleton.place}>
        <Bar width="220px" />
      </dd>
    </dl>
  );
}
