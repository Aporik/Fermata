import { createMemo, createSignal, Errored, Loading, Show } from "solid-js";
import { formatMoment } from "../channels/date";
import type { EarlierDetails, ItemId } from "../desktop/bindings";
import { Dialog } from "../ui/components/dialog";
import { toastError } from "../ui/components/error-text";
import { MenuItem } from "../ui/components/menu";
import { Select } from "../ui/components/select";
import styles from "./earlier-details.module.css";
import { LinkedText } from "./linked-text";
import type { PlayerSource } from "./source";

const NAME = "이전 제목과 설명";

/** Opens what the item was called before. Disabled when that never changed. */
export function EarlierDetailsItem(props: {
  source: PlayerSource;
  item: ItemId;
  onOpen: (found: EarlierDetails[]) => void;
}) {
  // The menu mounts its items when it opens, so this reads the Archive only then.
  const found = createMemo(() => props.source.earlierDetails(props.item));
  const disabled = (
    <MenuItem icon="history" disabled>
      {NAME}
    </MenuItem>
  );
  return (
    <Errored
      fallback={(error) => (
        <MenuItem icon="history" onSelect={() => toastError("기록을 읽지 못했어요.", error())}>
          {NAME}
        </MenuItem>
      )}
    >
      <Loading fallback={disabled}>
        <Show when={found().length > 0} fallback={disabled}>
          <MenuItem icon="history" onSelect={() => props.onOpen(found())}>
            {NAME}
          </MenuItem>
        </Show>
      </Loading>
    </Errored>
  );
}

/** Reads one earlier title and description at a time, the newest first. */
export function EarlierDetailsDialog(props: {
  /** Closed without any. */
  found: EarlierDetails[] | undefined;
  onClose: () => void;
  onOpenLink: (url: string) => void;
}) {
  return (
    <Dialog
      wide
      open={props.found !== undefined}
      onOpenChange={(open) => !open && props.onClose()}
      title={NAME}
    >
      <Show when={props.found} keyed>
        {(found) => <Details found={found} onOpenLink={props.onOpenLink} />}
      </Show>
    </Dialog>
  );
}

function Details(props: { found: EarlierDetails[]; onOpenLink: (url: string) => void }) {
  const [picked, setPicked] = createSignal("0");
  const shown = () => props.found[Number(picked())];
  return (
    <div class={styles.details}>
      <Select
        label="언제까지"
        labelHidden
        value={picked()}
        options={props.found.map(({ until }, index) => ({
          value: String(index),
          label: until ? `${formatMoment(until)}까지` : "날짜 미상",
        }))}
        onChange={setPicked}
      />
      <article class={styles.text}>
        <h3>{shown().title}</h3>
        <Show when={shown().description}>
          {(text) => (
            <p>
              <LinkedText text={text()} onOpen={props.onOpenLink} onSeek={() => {}} still />
            </p>
          )}
        </Show>
      </article>
    </div>
  );
}
