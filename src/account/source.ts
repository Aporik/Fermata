import type { AccountDto, YoutubeChannelDto } from "../desktop/bindings";

/** What the account screen asks of the desktop app, or of a preview fixture. */
export interface AccountSource {
  status(): Promise<AccountDto>;
  /** Calls `listener` with every later change of status until the returned function runs. */
  subscribe(listener: (account: AccountDto) => void): Promise<() => void>;
  /**
   * Opens Google's sign-in window and resolves when it closes. The status changes once YouTube
   * accepts the session.
   */
  signIn(): Promise<void>;
  /** Resolves to `false` when the person closes the file dialog. */
  importFile(): Promise<boolean>;
  signOut(): Promise<void>;
  /** Refreshes the session and asks YouTube whether it still works. */
  check(): Promise<AccountDto>;
  channels(): Promise<YoutubeChannelDto[]>;
  /** `null` picks the Google account's own channel. */
  choose(pageId: string | null): Promise<void>;
}
