export type StillHandOff = ReturnType<typeof createStillHandOff>;

/** Hands the last picture of a player to the one that takes its place. */
export function createStillHandOff() {
  let kept: HTMLCanvasElement | undefined;
  return {
    /** Keeps `still` until the next frame, for a player that starts right after. */
    leave(still: HTMLCanvasElement | undefined) {
      kept = still;
      requestAnimationFrame(() => {
        if (kept === still) kept = undefined;
      });
    },
    take() {
      const still = kept;
      kept = undefined;
      return still;
    },
  };
}
