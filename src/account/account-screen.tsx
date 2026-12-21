import { PageTitle } from "../ui/components/heading";
import { Page, Panel } from "../ui/layout/panel";
import { AccountControls, createAccount } from "./account-controls";
import type { AccountSource } from "./source";

export function AccountScreen(props: { source: AccountSource }) {
  const account = createAccount(() => props.source);
  return (
    <Panel>
      <Page>
        <PageTitle>YouTube 계정</PageTitle>
        <AccountControls state={account} />
      </Page>
    </Panel>
  );
}
