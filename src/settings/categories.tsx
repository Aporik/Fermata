import type { JSX } from "@solidjs/web";
import type { IconName } from "../ui/components/icon";
import { AccountPane, CollectionPane, GeneralPane, ToolsPane } from "./panes";
import type { SettingsState } from "./state";
import type { CategoryId } from "./target";
import { TrashPane } from "./trash-pane";

interface Category {
  label: string;
  icon: IconName;
  Pane: (props: { state: SettingsState }) => JSX.Element;
}

export const categories: Record<CategoryId, Category> = {
  general: { label: "일반", icon: "settings", Pane: GeneralPane },
  account: { label: "YouTube 계정", icon: "youtube", Pane: AccountPane },
  collection: { label: "수집과 처리", icon: "analysis", Pane: CollectionPane },
  tools: { label: "도구와 모델", icon: "tools", Pane: ToolsPane },
  trash: { label: "휴지통", icon: "trash", Pane: TrashPane },
};
