import type {
  ChannelDetailDto,
  ChannelId,
  ChannelItemDto,
  ChannelLookupDto,
  ChannelSummaryDto,
  ItemId,
  RefreshStatusDto,
  ScanEventDto,
  SourceId,
} from "../desktop/bindings";

export interface ChannelsSource {
  list(): Promise<ChannelSummaryDto[]>;
  get(id: ChannelId): Promise<ChannelDetailDto>;
  lookup(input: string): Promise<ChannelLookupDto>;
  register(name: string, source: SourceId | null): Promise<ChannelSummaryDto>;
  rename(id: ChannelId, name: string): Promise<ChannelSummaryDto>;
  linkSource(id: ChannelId, source: SourceId): Promise<ChannelSummaryDto>;
  refresh(id: ChannelId, full: boolean): Promise<void>;
  refreshSubscribed(): Promise<number>;
  setRefreshPaused(paused: boolean): Promise<boolean>;
  refreshStatus(): Promise<RefreshStatusDto>;
  subscribeEvents(listener: (event: ScanEventDto) => void): Promise<void>;
  thumbnailUrl(item: ChannelItemDto): string | undefined;
  openItem(item: ItemId): Promise<void>;
}

export interface WindowControls {
  minimize: () => void;
  maximize: () => void;
  close: () => void;
}

export interface Scan {
  active: boolean;
  full: boolean;
  pages: number;
  observed: number;
  created: number;
  feedError: string | null;
  error: string | null;
}
