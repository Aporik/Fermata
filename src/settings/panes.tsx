import { createSignal, Show } from "solid-js";
import { AccountControls } from "../account/account-controls";
import { glows, setGlows } from "../player/glow";
import { autoplay, setAutoplay } from "../player/playlist/autoplay";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import {
  SavedSwitchRow,
  SettingBox,
  SettingGroup,
  SettingRow,
  SwitchRow,
} from "../ui/components/setting-row";
import { ModelList } from "./model-list";
import type { SettingsState } from "./state";
import type { ControlId } from "./target";

const AUTOMATION: ControlId = "setting-automation";

export function GeneralPane(props: { state: SettingsState }) {
  return (
    <>
      <SettingGroup title="수집">
        <SettingBox>
          <SwitchRow
            id={AUTOMATION}
            name="자동 갱신"
            note="등록한 모든 채널의 새 영상과 라이브를 계속 확인해요. 무엇을 저장할지는 채널마다 다운로드에서 정해요."
            checked={props.state.automation}
            onChange={(on) => props.state.onAutomation(on)}
          />
          <SettingRow
            name="파일 가져오기"
            note={
              props.state.importing
                ? "가져오기가 끝나지 않았어요."
                : "가지고 있는 영상 파일을 아카이브에 복사해요."
            }
          >
            <Button size="sm" icon="folder" onClick={() => props.state.onImport()}>
              {props.state.importing ? "이어서 보기" : "가져오기"}
            </Button>
          </SettingRow>
        </SettingBox>
      </SettingGroup>
      <SettingGroup title="재생">
        <SettingBox>
          <SwitchRow
            name="채널·검색 목록 자동 재생"
            note="영상이 끝나면 목록의 다음 영상을 재생해요."
            checked={autoplay()}
            onChange={setAutoplay}
          />
          <SwitchRow
            name="조명 효과"
            note="플레이어 둘레에 영상 색이 번져요."
            checked={glows()}
            onChange={setGlows}
          />
        </SettingBox>
      </SettingGroup>
      <SettingGroup title="문제 해결">
        <SettingBox>
          <LogsRow openLogs={props.state.openLogs} />
        </SettingBox>
      </SettingGroup>
    </>
  );
}

function LogsRow(props: { openLogs: () => Promise<void> }) {
  const [problem, setProblem] = createSignal<string>();
  function open() {
    setProblem(undefined);
    props.openLogs().catch((error: unknown) => setProblem(String(error)));
  }
  return (
    <SettingRow
      name="진단 로그"
      note="모니터링, 저장, 계정 확인 기록을 이 PC에만 남기고 어디로도 보내지 않아요. 쿠키나 계정 정보는 남기지 않고, 90일이 지난 기록은 지워요."
      below={
        problem() && (
          <Alert
            tone="danger"
            title="로그 폴더를 열지 못했어요"
            action={<Button onClick={() => setProblem(undefined)}>닫기</Button>}
          >
            <ErrorText error={problem()} />
          </Alert>
        )
      }
    >
      <Button size="sm" icon="folder" onClick={open}>
        폴더 열기
      </Button>
    </SettingRow>
  );
}

export function AccountPane(props: { state: SettingsState }) {
  const waiting = () => {
    for (const problem of props.state.problems) if ("saves" in problem) return problem.saves;
    return undefined;
  };
  return <AccountControls account={props.state.account} waiting={waiting()} />;
}

export function AnalysisPane(props: { state: SettingsState }) {
  const source = () => props.state.downloads;
  return (
    <>
      <SettingGroup
        title="저장한 방송 처리"
        note={props.state.automation === false ? undefined : "저장이 끝난 방송에 적용돼요."}
      >
        <Show when={props.state.automation === false}>
          <Alert
            tone="info"
            title="자동 갱신이 꺼져 있어요"
            action={<Button onClick={() => props.state.onAutomation(true)}>자동 갱신 켜기</Button>}
          >
            켜기 전에는 아래 작업을 자동으로 시작하지 않아요.
          </Alert>
        </Show>
        <SettingBox>
          <SavedSwitchRow
            name="노래 구간 자동 분석"
            note="방송에서 노래한 구간을 찾아요."
            read={() => source().automaticDetection()}
            save={(on) => source().setAutomaticDetection(on)}
          />
          <SavedSwitchRow
            name="스크립트 자동 생성"
            note="방송에서 한 말을 글로 옮겨요."
            read={() => source().automaticTranscription()}
            save={(on) => source().setAutomaticTranscription(on)}
          />
          <SavedSwitchRow
            name="요약 자동 생성"
            note="스크립트를 한국어로 간추려요."
            read={() => source().automaticSummary()}
            save={(on) => source().setAutomaticSummary(on)}
          />
        </SettingBox>
      </SettingGroup>
      <SettingGroup title="요약 모델">
        <ModelList id="setting-summary-model" models={props.state.summary} label="요약 모델" />
      </SettingGroup>
    </>
  );
}

export function TranslationPane(props: { state: SettingsState }) {
  return (
    <SettingGroup title="번역 모델" note="자막과 채팅을 한국어로 옮길 때 써요.">
      <ModelList
        id="setting-translation-model"
        models={props.state.translation}
        label="번역 모델"
      />
    </SettingGroup>
  );
}
