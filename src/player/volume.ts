import { createSignal } from "solid-js";

const KEY = "fermata.volume";
/** What turning the sound on at volume 0 raises it to, since 0 stays silent. */
const AUDIBLE = 10;

/** The person's volume, in percent. */
interface Sound {
  volume: number;
  muted: boolean;
}

function kept(): Sound {
  try {
    const found: unknown = JSON.parse(localStorage.getItem(KEY) ?? "null");
    if (typeof found === "object" && found && "volume" in found && "muted" in found) {
      const { volume, muted } = found;
      if (typeof volume === "number" && volume >= 0 && volume <= 100)
        return { volume, muted: muted === true };
    }
  } catch {
    // Plays at full volume, as on the first launch.
  }
  return { volume: 100, muted: false };
}

// Carries from one item to the next, and to the next launch.
const [sound, setSound] = createSignal(kept());

export { sound };

function change(next: Sound) {
  setSound(next);
  try {
    localStorage.setItem(KEY, JSON.stringify(next));
  } catch {
    // Holds until Fermata quits.
  }
}

export function setVolume(percent: number) {
  change({ volume: percent, muted: percent === 0 });
}

export function toggleMuted() {
  const { volume, muted } = sound();
  change({ volume: muted && volume === 0 ? AUDIBLE : volume, muted: !muted });
}
