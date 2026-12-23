import { createMemo } from "solid-js";
import { Segmented, type Option } from "../../ui/components/segmented";
import { setFilter, type Filter } from "./playlist";

/**
 * What plays of the video, and of the others in the list it plays in. `songs` and `talk` tell
 * whether the playing video has something for that filter, and one it has nothing for is off.
 */
export function RangeControl(props: { value: Filter; songs: boolean; talk: boolean }) {
  // The same three until what the video offers changes, so the control keeps its items.
  const options = createMemo((): Option<Filter>[] => [
    { value: "all", label: "전체" },
    { value: "songs", label: "노래만", icon: "music", disabled: !props.songs },
    { value: "talk", label: "잡담만", icon: "talk", disabled: !props.talk },
  ]);
  return (
    <Segmented label="재생 구간" value={props.value} options={options()} onChange={setFilter} />
  );
}
