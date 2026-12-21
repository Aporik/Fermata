import type { ChannelId, LibraryItem, LinkDto, PostId, PostPage } from "../desktop/bindings";

/** A channel's saved posts and their image files. */
export interface PostsSource {
  /** The newest `limit` posts, newest first, each with its earlier revisions. */
  list(channel: ChannelId, limit: number): Promise<PostPage>;
  imageUrl(post: PostId, file: string): string;
  /** Opens a picture in the default app. */
  openImage(post: PostId, file: string): Promise<void>;
  /** The item of a YouTube video, or `null` when Fermata holds none. */
  item(video: string): Promise<LibraryItem | null>;
  /** Opens a link of a post in the browser. */
  open(link: LinkDto): Promise<void>;
}
