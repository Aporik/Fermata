import { toast } from "@ui-sdk/solid/toast";
import type { LibraryItem } from "../desktop/bindings";
import type { LibrarySource } from "../library/source";
import { listen, performanceEntries } from "../listen/entries";
import { toastError } from "../ui/components/error-text";

/** Plays every performance of the song `key` in song mode, from the first that can play. */
export async function playSong(library: LibrarySource, key: string) {
  try {
    const page = await library.song(key);
    const entries = page
      ? performanceEntries(page, (item: LibraryItem) => library.thumbnailUrl(item))
      : [];
    if (entries.length === 0) toast.error("재생할 수 있는 공연이 없어요.");
    else listen(entries);
  } catch (error) {
    toastError("노래를 불러오지 못했어요.", error);
  }
}
