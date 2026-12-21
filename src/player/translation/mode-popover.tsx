import { createMemo, createSignal, useContext, type ComponentProps } from "solid-js";
import type { CaptionMode, ChatMode } from "../../desktop/bindings";
import { IconButton } from "../../ui/components/button";
import type { IconName } from "../../ui/components/icon";
import { Popover, PopoverRadio } from "../../ui/components/popover";
import { TranslationStatus, troubleOf } from "./status";
import { isKorean, TranslationContext } from "./translation";

type ButtonProps = ComponentProps<typeof IconButton>;

/** Opens the modes of the captions or the chat, and tells why Korean does not come. */
export function ModePopover<T extends CaptionMode | ChatMode>(props: {
  label: string;
  icon: IconName;
  look: Pick<ButtonProps, "shape" | "size" | "variant">;
  modes: { value: T; label: string }[];
  mode: T;
  /** Resolves whether nothing is left to tell, so that the popover can close. */
  onChoose: (mode: T) => Promise<boolean>;
  anchor?: Element;
  sideOffset?: number;
}) {
  const translation = useContext(TranslationContext);
  const [open, setOpen] = createSignal(false);
  const trouble = createMemo(() =>
    isKorean(props.mode) ? troubleOf(translation.state()) : undefined,
  );
  return (
    <Popover
      open={open()}
      onOpenChange={setOpen}
      title={props.label}
      titleLook="hidden"
      side="top"
      align="end"
      anchor={props.anchor}
      sideOffset={props.sideOffset}
      trigger={(trigger) => (
        <IconButton
          {...trigger}
          {...props.look}
          icon={trouble()?.icon ?? props.icon}
          label={props.label}
          hint={trouble()?.label}
        />
      )}
    >
      <TranslationStatus mode={props.mode} />
      <PopoverRadio
        label={props.label}
        value={props.mode}
        options={props.modes}
        onChange={(chosen, passing) =>
          void props.onChoose(chosen).then((done) => {
            if (done && !passing) setOpen(false);
          })
        }
      />
    </Popover>
  );
}
