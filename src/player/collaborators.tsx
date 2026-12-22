import { createMemo, For, Loading, Show } from "solid-js";
import type { ItemId, VersionId } from "../desktop/bindings";
import { Button } from "../ui/components/button";
import { Popover } from "../ui/components/popover";
import styles from "./collaborators.module.css";
import type { PlayerSource } from "./source";

/** Stands beside the item's channel and lists who else made it. Nothing without anyone else. */
export function Collaborators(props: {
  source: PlayerSource;
  item: ItemId;
  /** Read again when another version plays, since the first save brings the names. */
  version: VersionId | null;
}) {
  // A side fact, so a file that cannot be read now only leaves it out.
  const names = createMemo(() => {
    props.version;
    return props.source.collaborators(props.item).catch((): string[] => []);
  });
  return (
    <Loading>
      <Show when={names().length > 0}>
        <Popover
          title="공동작업자"
          trigger={(trigger) => (
            <Button {...trigger} variant="ghost" size="sm">
              외 {names().length}명
            </Button>
          )}
        >
          <ul class={styles.names}>
            <For each={names()}>{(name) => <li>{name}</li>}</For>
          </ul>
        </Popover>
      </Show>
    </Loading>
  );
}
