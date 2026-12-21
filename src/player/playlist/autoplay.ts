import { keptSwitch } from "../kept-switch";

/** Whether Watch goes through a channel's or a search's list. Playlists always play through. */
export const [autoplay, setAutoplay] = keptSwitch("fermata.autoplay");
