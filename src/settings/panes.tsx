import { createSignal } from "solid-js";
import { AccountControls } from "../account/account-controls";
import { glows, setGlows } from "../player/glow";
import { autoplay, setAutoplay } from "../player/playlist/autoplay";
import { Button } from "../ui/components/button";
import { Failed } from "../ui/components/failed";
import {
  SavedSwitchRow,
  SettingBox,
  SettingGroup,
  SettingRow,
  SwitchRow,
} from "../ui/components/setting-row";
import { DownloadTool } from "./download-tool";
import { ModelList } from "./model-list";
import type { SettingsState } from "./state";
import { ThemeTiles } from "./theme-tiles";

export function GeneralPane(props: { state: SettingsState }) {
  return (
    <>
      <SettingGroup title="화면">
        <SettingBox>
          <SettingRow name="테마" below={<ThemeTiles />} />
        </SettingBox>
      </SettingGroup>
      <SettingGroup title="재생">
        <SettingBox>
          <SwitchRow name="자동 재생" checked={autoplay()} onChange={setAutoplay} />
          <SwitchRow
            name="조명 효과"
            hint="영상 주변에 색이 번져요."
            checked={glows()}
            onChange={setGlows}
          />
        </SettingBox>
      </SettingGroup>
      <SettingGroup title="시스템">
        <SettingBox>
          <SavedSwitchRow
            name="Windows 시작 시 자동 실행"
            read={() => props.state.system.autostart()}
            save={(on) => props.state.system.setAutostart(on)}
          />
        </SettingBox>
      </SettingGroup>
      <SettingGroup title="문제 해결">
        <SettingBox>
          <LogsRow openLogs={() => props.state.system.openLogs()} />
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

export function CollectionPane(props: { state: SettingsState }) {
  const source = () => props.state.downloads;
  return (
    <>
      <SettingGroup title="수집">
        <SettingBox>
          <SettingRow name="파일 가져오기">
            <Button size="sm" icon="folder" onClick={() => props.state.onImport()}>
              {props.state.importing ? "이어서 보기" : "가져오기"}
            </Button>
          </SettingRow>
        </SettingBox>
      </SettingGroup>
      <SettingGroup title="저장한 방송 처리">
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
    </>
  );
}

export function ToolsPane(props: { state: SettingsState }) {
  return (
    <>
      <DownloadTool ytDlp={props.state.ytDlp} />
      <SettingGroup title="요약 모델">
        <ModelList id="setting-summary-model" models={props.state.summary} label="요약 모델" />
      </SettingGroup>
      <SettingGroup title="번역 모델">
        <ModelList
          id="setting-translation-model"
          models={props.state.translation}
          label="번역 모델"
        />
      </SettingGroup>
    </>
  );
}
