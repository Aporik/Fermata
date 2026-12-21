import { since } from "../engine";

/** Farther ahead than any broadcast runs. YouTube takes a seek there to the live edge. */
export const LIVE_EDGE = 1e9;
/** Reports sent before a seek can arrive this long after it. */
export const SETTLE_MS = 1_000;
/** A report this close to where a seek should be by now was made after it. */
const NEAR = 1;

/**
 * Where an online player is: its last report, moved on by the clock while it plays, never past
 * its length or by more than `coast` seconds of real time. A seek stands until a report catches
 * up with it.
 */
export class Reported {
  readonly #coast: number;
  #seconds: number;
  #at = performance.now();
  #rate = 1;
  #length = 0;
  #moving = false;
  #seek: { target: number; at: number } | undefined;

  constructor(start: number, coast = Infinity) {
    this.#seconds = Math.max(start, 0);
    this.#coast = coast;
  }

  get position(): number {
    const moved = this.#moving ? Math.min(since(this.#at, 1), this.#coast) * this.#rate : 0;
    const position = this.#seconds + moved;
    return this.#length > 0 ? Math.min(position, this.#length) : position;
  }

  get moving() {
    return this.#moving;
  }

  /** A seek still waits for its first report, so an end reported now may predate it. */
  get settling() {
    return this.#seek !== undefined && performance.now() - this.#seek.at < SETTLE_MS;
  }

  /** Takes a report of `seconds`, unless it predates the last seek. Returns whether it counts. */
  report(seconds: number): boolean {
    const seek = this.#seek;
    if (seek) {
      const due = seek.target + (this.#moving ? since(seek.at, this.#rate) : 0);
      if (Math.abs(seconds - due) > NEAR && this.settling) return false;
      this.#seek = undefined;
    }
    this.#set(seconds);
    return true;
  }

  /** Moves to `seconds`, at least 0, ahead of the reports. Returns where. */
  seek(seconds: number): number {
    const target = Math.max(seconds, 0);
    this.#set(target);
    this.#seek = { target, at: performance.now() };
    return target;
  }

  setMoving(moving: boolean) {
    if (moving === this.#moving) return;
    this.#set(this.position);
    this.#moving = moving;
  }

  setRate(rate: number) {
    this.#set(this.position);
    this.#rate = rate;
  }

  /** Returns whether `seconds` is new. */
  setLength(seconds: number): boolean {
    if (seconds <= 0 || seconds === this.#length) return false;
    this.#length = seconds;
    return true;
  }

  #set(seconds: number) {
    this.#seconds = seconds;
    this.#at = performance.now();
  }
}
