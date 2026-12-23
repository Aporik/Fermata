import type { JSX } from "@solidjs/web";
import type { IconName } from "../ui/components/icon";
import type { Reading } from "../ui/reading";
import { EnginePane, failureOf } from "./engine-pane";
import { lacksMemory, type Models } from "./models";
import { AccountPane, AnalysisPane, GeneralPane, TranslationPane } from "./panes";
import { problemWords } from "./problems";
import type { SettingsState } from "./state";
import type { CategoryId } from "./target";
import { TrashPane } from "./trash-pane";

interface Category {
  label: string;
  icon: IconName;
  /** What is wrong, beyond the problems that stop collection. */
  trouble?: (state: SettingsState) => string | undefined;
  Pane: (props: { state: SettingsState }) => JSX.Element;
}

function troubleIn<T extends object>(
  reading: Reading<T>,
  find?: (value: T) => string | undefined,
): string | undefined {
  if (reading.unread()) return "읽지 못했어요";
  const value = reading.value();
  return value && find?.(value);
}

const modelTrouble = (models: Models) =>
  troubleIn(models.reading, (found) => (lacksMemory(found) ? "GPU 메모리 부족" : undefined));

export const categories: Record<CategoryId, Category> = {
  general: { label: "일반", icon: "settings", Pane: GeneralPane },
  account: {
    label: "YouTube 계정",
    icon: "youtube",
    trouble: ({ account }) => troubleIn(account.reading),
    Pane: AccountPane,
  },
  analysis: {
    label: "분석과 요약",
    icon: "fileText",
    trouble: ({ summary }) => modelTrouble(summary),
    Pane: AnalysisPane,
  },
  translation: {
    label: "번역",
    icon: "translate",
    trouble: ({ translation }) => modelTrouble(translation),
    Pane: TranslationPane,
  },
  engine: {
    label: "다운로드 도구",
    icon: "download",
    trouble: ({ ytDlp }) =>
      troubleIn(ytDlp.reading, (status) =>
        !status.checking && status.channel !== "bundled" && failureOf(status)
          ? "확인 실패"
          : undefined,
      ),
    Pane: EnginePane,
  },
  trash: {
    label: "휴지통",
    icon: "trash",
    trouble: ({ trash }) => troubleIn(trash.reading),
    Pane: TrashPane,
  },
};

/** What the list says under a category, only while the person must notice something in it. */
export function troubleOf(id: CategoryId, state: SettingsState): string | undefined {
  const problem = state.problems.find(({ kind }) => problemWords[kind].target.category === id);
  return problem ? problemWords[problem.kind].badge : categories[id].trouble?.(state);
}
