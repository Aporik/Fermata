import { ChannelScreen } from "../ui/channel-screen";
import { mount } from "../ui/mount";
import { commands } from "./bindings";

mount(() => <ChannelScreen source={{ load: commands.sampleChannel }} />);
