import { Segmented } from "../../ui/components/segmented";
import { setFilter, type Filter } from "./playlist";

/**
 * What plays of the video, and of the others in the list it plays in. `offers` tells what the
 * playing video has for each filter, and one it has nothing for is off.
 */
export function RangeControl(props: { value: Filter; offers: { songs: boolean; talk: boolean } }) {
  return (
    <Segmented
      label="재생 구간"
      value={props.value}
      options={[
        { value: "all", label: "전체" },
        { value: "songs", label: "노래만", icon: "music", disabled: !props.offers.songs },
        { value: "talk", label: "잡담만", icon: "talk", disabled: !props.offers.talk },
      ]}
      onChange={setFilter}
    />
  );
}
