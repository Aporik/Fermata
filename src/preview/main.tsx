import sample from "../fixtures/channel.json";
import longNames from "../fixtures/long-names.json";
import type { ChannelSource } from "../ui/channel-source";
import { mount } from "../ui/mount";

let attempts = 0;

const variants: Record<string, ChannelSource> = {
  sample: { load: async () => sample },
  "long-names": { load: async () => longNames },
  loading: { load: () => new Promise(() => {}) },
  "fails-once": {
    load: async () => {
      if (attempts++ === 0) throw new Error("Fixture failure");
      return sample;
    },
  },
};

const requested = new URLSearchParams(location.search).get("variant") ?? "sample";
mount(variants[requested] ?? variants.sample);
