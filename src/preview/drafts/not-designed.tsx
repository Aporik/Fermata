import { Empty } from "../../ui/components/empty";
import type { IconName } from "../../ui/components/icon";

/** Screens that start from a new design instead of the inherited one. */
export function NotDesigned(props: { icon: IconName }) {
  return (
    <Empty icon={props.icon} title="아직 디자인하지 않은 화면이에요">
      예전 화면을 따르지 않고 처음부터 새로 디자인할 예정이에요.
    </Empty>
  );
}
