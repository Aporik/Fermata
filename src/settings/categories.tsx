import type { JSX } from "@solidjs/web";
import type { AccountStatusDto } from "../desktop/bindings";
import type { IconName } from "../ui/components/icon";
import type { Reading } from "../ui/reading";
import { EnginePane, failureOf } from "./engine-pane";
import { describeModels } from "./models";
import { AccountPane, AnalysisPane, GeneralPane, TranslationPane } from "./panes";
import { problemWords } from "./problems";
import type { SettingsState } from "./state";
import type { CategoryId } from "./target";
import { describeTrash } from "./trash";
import { TrashPane } from "./trash-pane";

/** What the list says of a category without opening it. */
export interface CategoryStatus {
  text: string;
  warns?: boolean;
}

interface Category {
  label: string;
  icon: IconName;
  /** `undefined` until it is read. */
  status: (state: SettingsState) => CategoryStatus | undefined;
  Pane: (props: { state: SettingsState }) => JSX.Element;
}

const accountStatus = {
  signedOut: "로그인 안 함",
  signedIn: "로그인됨",
  expired: "로그인 만료",
  unknown: "확인 전",
} satisfies Record<AccountStatusDto, string>;

function statusFrom<T extends object>(
  reading: Reading<T>,
  describe: (value: T) => CategoryStatus,
): CategoryStatus | undefined {
  if (reading.unread()) return { text: "읽지 못했어요", warns: true };
  const value = reading.value();
  return value && describe(value);
}

export const categories: Record<CategoryId, Category> = {
  general: {
    label: "일반",
    icon: "settings",
    status(state) {
      if (state.importing) return { text: "파일 가져오는 중" };
      if (state.automation === undefined) return undefined;
      return { text: state.automation ? "자동 갱신 켜짐" : "자동 갱신 꺼짐" };
    },
    Pane: GeneralPane,
  },
  account: {
    label: "YouTube 계정",
    icon: "youtube",
    status: ({ account }) =>
      statusFrom(account.reading, ({ status }) => ({ text: accountStatus[status] })),
    Pane: AccountPane,
  },
  analysis: {
    label: "분석과 요약",
    icon: "fileText",
    status: (state) =>
      state.automation === false
        ? { text: "자동 처리 멈춤" }
        : statusFrom(state.summary.reading, (found) => ({ text: describeModels(found) })),
    Pane: AnalysisPane,
  },
  translation: {
    label: "번역",
    icon: "translate",
    status: (state) =>
      statusFrom(state.translation.reading, (found) => ({ text: describeModels(found) })),
    Pane: TranslationPane,
  },
  engine: {
    label: "다운로드 도구",
    icon: "download",
    status: ({ ytDlp }) =>
      statusFrom(ytDlp.reading, (status) => {
        if (status.checking) return { text: "확인하는 중" };
        if (status.channel !== "bundled" && failureOf(status))
          return { text: "확인 실패", warns: true };
        return { text: status.current?.version ?? "버전 모름" };
      }),
    Pane: EnginePane,
  },
  trash: {
    label: "휴지통",
    icon: "trash",
    status: (state) => statusFrom(state.trash.reading, (found) => ({ text: describeTrash(found) })),
    Pane: TrashPane,
  },
};

/** A category's problem, which keeps Fermata from collecting, stands over what it says else. */
export function statusOf(id: CategoryId, state: SettingsState): CategoryStatus | undefined {
  const problem = state.problems.find(({ kind }) => problemWords[kind].target.category === id);
  return problem
    ? { text: problemWords[problem.kind].badge, warns: true }
    : categories[id].status(state);
}
