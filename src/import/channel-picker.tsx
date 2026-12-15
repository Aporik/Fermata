import { For, Show, createSignal } from "solid-js";
import type { Target } from "../desktop/bindings";
import { Button } from "../ui/components/button";
import { NameForm } from "../ui/components/name-form";
import { Popover, PopoverItem, PopoverSeparator } from "../ui/components/popover";
import { channelName, targetKey, type PlanActions } from "./plan";

export function ChannelPicker(props: {
  actions: PlanActions;
  from: Target;
  anchor: HTMLElement;
  onClose: () => void;
  onMove: (target: Target) => void;
}) {
  const choices = () =>
    props.actions.targets.filter((target) => targetKey(target) !== targetKey(props.from));
  return (
    <Popover
      title="받을 채널"
      open
      anchor={props.anchor}
      align="end"
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
    >
      <For each={choices()}>
        {(target) => (
          <PopoverItem
            last
            icon={target.kind === "new" ? "add" : "people"}
            label={channelName(target, props.actions.channels)}
            value={target.kind === "new" ? "새 채널" : undefined}
            onSelect={() => props.onMove(target)}
          />
        )}
      </For>
      <Show when={choices().length}>
        <PopoverSeparator />
      </Show>
      <NameForm
        label="새 채널 이름"
        placeholder="새 채널 이름"
        submitLabel="만들어 이동"
        onSubmit={(name) => props.onMove({ kind: "new", name, source: null })}
      />
    </Popover>
  );
}

export function RenameChannel(props: {
  target: Extract<Target, { kind: "new" }>;
  disabled: boolean;
  onRename: (target: Target) => void;
}) {
  const [open, setOpen] = createSignal(false);
  return (
    <Popover
      title="채널 이름 변경"
      align="end"
      open={open()}
      onOpenChange={setOpen}
      trigger={(trigger) => (
        <Button {...trigger} disabled={props.disabled} size="sm" variant="ghost" icon="edit">
          이름 변경
        </Button>
      )}
    >
      <NameForm
        focused
        label="채널 이름"
        placeholder={props.target.name}
        submitLabel="변경"
        onSubmit={(name) => {
          setOpen(false);
          props.onRename({ ...props.target, name });
        }}
      />
    </Popover>
  );
}
