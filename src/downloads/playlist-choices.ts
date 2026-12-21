import { createSignal } from "solid-js";
import type { SourceId } from "../desktop/bindings";
import type { PlansSource } from "./plans";

type State =
  | { state: "loading" }
  | { state: "failed" }
  | { state: "ready"; list: [string, string][] };

/** The playlists of linked YouTube channels as `[id, name]`. Reads YouTube once, when asked. */
export function createPlaylistChoices(options: {
  source: () => PlansSource;
  linked: () => SourceId[];
}) {
  const [state, setState] = createSignal<State>();
  return {
    state,
    load() {
      if (state()) return;
      setState({ state: "loading" });
      const source = options.source();
      Promise.all(options.linked().map((linked) => source.channelPlaylists(linked))).then(
        // Two linked channels can list one playlist.
        (lists) => setState({ state: "ready", list: [...new Map(lists.flat()).entries()] }),
        () => setState({ state: "failed" }),
      );
    },
  };
}

export type PlaylistChoices = ReturnType<typeof createPlaylistChoices>;
