import { createSignal } from "solid-js";
import type { CollectionId } from "../desktop/bindings";
import type { Rename } from "../ui/components/name-input";
import type { Organizer } from "./organizer";

/** Renames one of the person's lists in the place its name shows, once started. */
export function createRename(organizer: () => Organizer, id: () => CollectionId) {
  const [renaming, setRenaming] = createSignal(false);
  const rename = (): Rename | undefined =>
    renaming()
      ? {
          label: "재생목록 이름",
          onEnd: (name) => {
            setRenaming(false);
            if (name) organizer().rename(id(), name);
          },
        }
      : undefined;
  return [rename, () => setRenaming(true)] as const;
}
