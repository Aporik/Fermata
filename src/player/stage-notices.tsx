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
      >
        녹화와 채팅 수집은 계속돼요.
      </Empty>
    </WatchPlaceholder>
  );
}

/** Neither the video nor another in its list has a range the filter plays. */
export function NoRanges(props: { list: boolean }) {
  return (
    <WatchPlaceholder>
      <Empty icon="playlist" title="재생할 구간이 없어요">
        {props.list ? "다른 구간이나 영상을 골라 보세요." : "다른 구간을 골라 보세요."}
      </Empty>
    </WatchPlaceholder>
  );
}

export function PlaysOutside() {
  return (
    <WatchPlaceholder>
      <Empty icon="play" title="기본 플레이어에서 열었어요">
        이 파일은 시간 정보가 어긋나 앱에서 정확히 이동할 수 없어요.
      </Empty>
    </WatchPlaceholder>
  );
}
