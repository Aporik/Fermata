import type { ChannelDetails } from "../desktop/bindings";

export interface ChannelSource {
  load(): Promise<ChannelDetails>;
}
