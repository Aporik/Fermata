import { toast } from "@ui-sdk/solid/toast";

/** Answers a control that is only drawn in the draft. */
export function later() {
  toast.info("시안이라 아직 동작하지 않아요.");
}
