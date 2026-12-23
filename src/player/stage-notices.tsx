import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { WatchPlaceholder } from "./watch-layout";

/** Neither the embed nor the signed-in window plays the broadcast. */
export function UnseenBroadcast(props: { onBrowse: () => void }) {
  return (
    <WatchPlaceholder>
      <Empty
        icon="youtube"
        title="여기서는 영상을 볼 수 없어요"
        action={
          <Button icon="youtube" onClick={() => props.onBrowse()}>
            YouTube에서 열기
          </Button>
        }
      />
    </WatchPlaceholder>
  );
}

export function PlaysOutside() {
  return (
    <WatchPlaceholder>
      <Empty icon="play" title="기본 플레이어에서 열었어요" />
    </WatchPlaceholder>
  );
}
