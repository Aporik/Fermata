import { createSignal } from "solid-js";

// Choices that stay when another video opens.

export const [glow, setGlow] = createSignal(true);
export const [autoplay, setAutoplay] = createSignal(true);
export const [volume, setVolume] = createSignal(70);
export const [muted, setMuted] = createSignal(false);
export const [panelOpen, setPanelOpen] = createSignal(true);
export const [panelTab, setPanelTab] = createSignal<string>();
export const [chatTranslated, setChatTranslated] = createSignal(false);
/** The model comes once, when the user first asks for a translation. */
export const [hasModel, setHasModel] = createSignal(false);

export type Repeat = "off" | "list" | "one";
export const [repeat, setRepeat] = createSignal<Repeat>("off");
/** Ids of the queue in a random order, while it is shuffled. */
export const [shuffled, setShuffled] = createSignal<string[]>();
