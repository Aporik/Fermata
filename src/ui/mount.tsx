import { render } from "@solidjs/web";
import { ChannelScreen } from "./channel-screen";
import type { ChannelSource } from "./channel-source";
import "./style.css";

export function mount(source: ChannelSource) {
  render(() => <ChannelScreen source={source} />, document.getElementById("root")!);
}
