import type { ChannelId, LinkDto, PostDto, PostId } from "../desktop/bindings";

/** A channel's saved posts and their image files. */
export interface PostsSource {
  /** Newest first, each with its earlier revisions. */
  list(channel: ChannelId): Promise<PostDto[]>;
  imageUrl(post: PostId, file: string): string;
  /** Opens a link of a post in the browser. */
  open(link: LinkDto): Promise<void>;
}
