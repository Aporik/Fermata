import { Segmented } from "../../ui/components/segmented";
import type { IconName } from "../../ui/components/icon";
import { setFilter, type Filter } from "./playlist";

const filters: { value: Filter; label: string; icon?: IconName }[] = [
  { value: "all", label: "전체" },
  { value: "songs", label: "노래만", icon: "music" },
  { value: "talk", label: "잡담만", icon: "talk" },
];

/** What plays of the video, and of the others in the list it plays in. */
export function RangeControl(props: { value: Filter }) {
  return <Segmented label="재생 구간" value={props.value} options={filters} onChange={setFilter} />;
}
