/** What the UI SDK tells about a popup that opens or closes. */
interface Change {
  reason: string;
  event?: Event;
  cancel: () => void;
}

/** Matches what a menu, select, popover or dialog opens. */
export const POPUP = ":is([role='menu'], [role='listbox'], [role='dialog'], [role='alertdialog'])";

export const openPopups = () => [...document.querySelectorAll(`${POPUP}:popover-open`)];

/** Matches what a person types in, which keeps the keys. */
export const TYPED_IN = "input:not([type='range']), textarea, [contenteditable]";

/**
 * Keeps a tooltip away while a popup is open beside its trigger. The UI SDK stacks the tooltip on
 * the popup, and a press on the trigger would then leave that popup open.
 */
export function yieldToPopup(open: boolean, details: Change) {
  if (!open) return;
  const at = details.event?.target;
  const beside = openPopups().some((popup) => !(at instanceof Node && popup.contains(at)));
  if (beside) details.cancel();
}

/**
 * Lets the press that closes a menu open the next one. The UI SDK spends that press on closing, so
 * the trigger under it gets the press once more. `modal={false}` would do that too, but a press
 * beside the menu would then also open the card under it.
 */
export function passToTrigger(open: boolean, details: Change) {
  const press = details.event;
  if (open || details.reason !== "outside-press" || !(press instanceof PointerEvent)) return;
  const trigger =
    press.target instanceof Element && press.target.closest<HTMLElement>("[aria-haspopup]");
  if (!trigger) return;
  queueMicrotask(() => {
    // The next popup returns the focus to where it was, which is inside the one that closes.
    trigger.focus({ preventScroll: true });
    trigger.dispatchEvent(new PointerEvent(press.type, press));
  });
}
