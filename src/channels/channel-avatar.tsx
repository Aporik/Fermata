import { createContext, useContext, type ComponentProps } from "solid-js";
import type { ChannelId } from "../desktop/bindings";
import { Avatar } from "../ui/components/avatar";

/** The address of each channel's profile image, where the Archive holds one. */
export const ChannelAvatars = createContext<() => ReadonlyMap<ChannelId, string>>(() => new Map());

/** The profile image of a registered channel, or its initial. */
export function ChannelAvatar(
  props: Pick<ComponentProps<typeof Avatar>, "name" | "size"> & {
    /** Leave it out for a channel that is not registered. */
    channel: ChannelId | null | undefined;
  },
) {
  const avatars = useContext(ChannelAvatars);
  return (
    <Avatar
      name={props.name}
      size={props.size}
      image={props.channel ? avatars().get(props.channel) : undefined}
    />
  );
}
