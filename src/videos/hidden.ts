import { toast } from "@ui-sdk/solid/toast";
import { createSignal } from "solid-js";
import type { ItemId } from "../desktop/bindings";
import { createEdits } from "../organize/edits";
import { fail } from "../organize/organizer";
import type { OrganizeSource } from "../organize/source";

/** The videos that the person took out of lists. */
export type Hidden = ReturnType<typeof createHidden>;

export function createHidden(options: {
  source: () => Pick<OrganizeSource, "hidden" | "hide">;
  /** Runs after each edit, for lists that the Archive fills. */
  onChanged: () => void;
}) {
  const [items, setItems] = createSignal<ReadonlySet<ItemId>>(new Set());
  const [revision, setRevision] = createSignal(0);
  const edits = createEdits({
    read: () => options.source().hidden(),
    show: (hidden) => setItems(new Set(hidden)),
    onError: (error) => fail(error, "다시 읽지 못했어요."),
  });

  function set(chosen: ItemId[], hidden: boolean) {
    const moved = chosen.filter((item) => items().has(item) !== hidden);
    if (!moved.length) return;
    setItems((current) => {
      const next = new Set(current);
      for (const item of moved) {
        if (hidden) next.add(item);
        else next.delete(item);
      }
      return next;
    });
    void edits
      .enqueue(() => options.source().hide(moved, hidden))
      .catch((error: unknown) => {
        fail(error, hidden ? "숨기지 못했어요." : "다시 보이지 못했어요.");
        edits.spoil();
      })
      .then(() => {
        setRevision((count) => count + 1);
        options.onChanged();
      });
    if (hidden)
      toast.success(`${moved.length}개를 숨겼어요.`, {
        action: { label: "되돌리기", onAction: () => set(moved, false) },
      });
  }

  return {
    load: edits.reload,
    has: (item: ItemId) => items().has(item),
    any: () => items().size > 0,
    /** Changes with every edit that the Archive holds. */
    revision,
    set,
  };
}
