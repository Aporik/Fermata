/** Tries of an image's address that follow on their own. */
const TRIES = 2;
const DELAY_MS = 1000;

/**
 * Loads an image again when it fails, twice on its own, and whenever the window gets the focus or
 * the network back. The image stays hidden and has `data-broken` while it is broken. Pass it an
 * `img` as a `ref`, and call `dispose` when the image goes away.
 */
export function createImageRecovery() {
  let image: HTMLImageElement | undefined;
  let address = "";
  let tries = 0;
  let failed = false;
  let timer: ReturnType<typeof setTimeout> | undefined;

  function retry() {
    clearTimeout(timer);
    if (!image || !failed) return;
    failed = false;
    // Setting the same address asks for it again.
    const { src } = image;
    image.src = src;
  }
  function onError() {
    if (!image) return;
    if (image.src !== address) tries = 0;
    address = image.src;
    failed = true;
    image.style.visibility = "hidden";
    image.dataset.broken = "";
    clearTimeout(timer);
    if (tries < TRIES) timer = setTimeout(retry, DELAY_MS * ++tries);
  }
  function onLoad() {
    if (!image) return;
    clearTimeout(timer);
    failed = false;
    tries = 0;
    image.style.visibility = "";
    delete image.dataset.broken;
  }
  return {
    attach: (found: HTMLImageElement) => {
      image = found;
      image.addEventListener("error", onError);
      image.addEventListener("load", onLoad);
      window.addEventListener("online", retry);
      window.addEventListener("focus", retry);
    },
    dispose() {
      if (!image) return;
      clearTimeout(timer);
      image = undefined;
      window.removeEventListener("online", retry);
      window.removeEventListener("focus", retry);
    },
  };
}
