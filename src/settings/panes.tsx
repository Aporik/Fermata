import { createSignal, Show } from "solid-js";
import { AccountControls } from "../account/account-controls";
import { glows, setGlows } from "../player/glow";
import { autoplay, setAutoplay } from "../player/playlist/autoplay";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { Failed } from "../ui/components/failed";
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
import { ThemeTiles } from "./theme-tiles";

const AUTOMATION: ControlId = "setting-automation";

export function GeneralPane(props: { state: SettingsState }) {
  return (
    <>
      <SettingGroup title="화면">
        <SettingBox>
          <SettingRow name="테마" below={<ThemeTiles />} />
        </SettingBox>
      </SettingGroup>
      <SettingGroup title="수집">
        <SettingBox>
          <SwitchRow
            id={AUTOMATION}
            name="자동 갱신"
            checked={props.state.automation}
            onChange={(on) => props.state.onAutomation(on)}
          />
          <SettingRow name="파일 가져오기">
            <Button size="sm" icon="folder" onClick={() => props.state.onImport()}>
              {props.state.importing ? "이어서 보기" : "가져오기"}
            </Button>
          </SettingRow>
        </SettingBox>
      </SettingGroup>
      <SettingGroup title="재생">
        <SettingBox>
          <SwitchRow name="채널·검색 목록 자동 재생" checked={autoplay()} onChange={setAutoplay} />
          <SwitchRow
            name="조명 효과"
            hint="영상 주변에 색이 번져요."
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
      hint="이 PC에만 남고, 쿠키나 계정 정보는 없어요."
      below={
        problem() && (
          <Failed
            title="로그 폴더를 열지 못했어요"
            error={problem()}
            onDismiss={() => setProblem(undefined)}
          />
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
      <SettingGroup title="저장한 방송 처리">
        <Show when={props.state.automation === false}>
          <Alert
            tone="info"
            title="자동 갱신을 켜야 시작해요"
            action={<Button onClick={() => props.state.onAutomation(true)}>자동 갱신 켜기</Button>}
          />
        </Show>
        <SettingBox>
          <SavedSwitchRow
            name="노래 구간 자동 분석"
            read={() => source().automaticDetection()}
            save={(on) => source().setAutomaticDetection(on)}
          />
          <SavedSwitchRow
            name="스크립트 자동 생성"
            read={() => source().automaticTranscription()}
            save={(on) => source().setAutomaticTranscription(on)}
          />
          <SavedSwitchRow
            name="요약 자동 생성"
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
    <SettingGroup title="번역 모델">
      <ModelList
        id="setting-translation-model"
        models={props.state.translation}
        label="번역 모델"
      />
    </SettingGroup>
  );
}
