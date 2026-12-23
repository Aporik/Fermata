import type { PlayerSource } from "../player/source";
import type { PostsSource } from "../posts/source";
import type {
  ChannelDetail,
  ChannelId,
  ChannelItemView,
  ChannelLookupDto,
  ChannelSummary,
  Home,
  HomeItem,
  HomeList,
  LinkedSourceDto,
  RefreshStatusDto,
  ScanEventDto,
} from "../desktop/bindings";

export interface ChannelsSource {
  list(): Promise<ChannelSummary[]>;
  get(id: ChannelId): Promise<ChannelDetail>;
  /** The first items of each list that Home shows. */
  home(): Promise<Home>;
  /** One of those lists, whole. */
  homeList(list: HomeList): Promise<HomeItem[]>;
  /** The channels that an address, handle, ID or name stands for. A name searches YouTube. */
  find(input: string): Promise<ChannelLookupDto[]>;
  register(name: string, source: LinkedSourceDto | null): Promise<ChannelSummary>;
  /** Stops collecting the channel. Its files, records and place in the Archive stay. */
  remove(id: ChannelId): Promise<void>;
  rename(id: ChannelId, name: string): Promise<ChannelSummary>;
  linkSource(id: ChannelId, source: LinkedSourceDto): Promise<ChannelSummary>;
  refresh(id: ChannelId, full: boolean): Promise<void>;
  /** Turns background polling on or off. A fresh Workspace starts with it off. */
  setAutomation(on: boolean): Promise<boolean>;
  refreshStatus(): Promise<RefreshStatusDto>;
  subscribeEvents(listener: (event: ScanEventDto) => void): Promise<void>;
  thumbnailUrl(item: ChannelItemView): string | undefined;
  avatarUrl(channel: ChannelSummary): string | undefined;
  player: PlayerSource;
  posts: PostsSource;
}

/** A found channel as a source to link, with the name and handle that YouTube gave it. */
export function toLink({ source, name, handle }: ChannelLookupDto): LinkedSourceDto {
  return { source, name, handle };
}

export interface Scan {
  active: boolean;
  full: boolean;
  pages: number;
  created: number;
  error: string | null;
}
