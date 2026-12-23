import { confirm } from "../ui/components/dialog";

const objects = { 스크린샷: "스크린샷을", 클립: "클립을", 메모: "메모를" };

/** Asks once whether to delete records of one kind, given by name. */
export const askToDelete = (kind: keyof typeof objects, names: string[], description: string) =>
  confirm({
    title:
      names.length === 1
        ? `'${names[0]}' ${objects[kind]} 삭제할까요?`
        : `${kind} ${names.length}개를 삭제할까요?`,
    description,
    items: names.length === 1 ? undefined : names,
    confirmLabel: "삭제",
    danger: true,
  });
