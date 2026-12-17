import { useDialogStore, type DialogState } from "@/stores/useDialogStore";
import { AddChannelDialog } from "./dialogs/AddChannelDialog";
import { BundleDialog } from "./dialogs/BundleDialog";
import { CollectionDialog } from "./dialogs/CollectionDialog";
import { ConfirmUninstallDialog } from "./dialogs/ConfirmUninstallDialog";
import { ConfirmUnsignedDialog } from "./dialogs/ConfirmUnsignedDialog";
import { PlanDialog } from "./dialogs/PlanDialog";
import { ProxyDialog } from "./dialogs/ProxyDialog";
import { ReleaseIdeaDialog } from "./dialogs/ReleaseIdeaDialog";
import { ReportDialog } from "./dialogs/ReportDialog";
import { SuggestIdeaDialog } from "./dialogs/SuggestIdeaDialog";
import { TrustConfirmDialog } from "./dialogs/TrustConfirmDialog";

/**
 * Renders the open dialog (`useDialogStore`). The dialogs themselves arrive with the screens that
 * open them: the plan confirmation in M4; add channel, trust confirmation, report, suggest idea
 * and release idea in M5. Until a kind is registered here, opening it shows nothing.
 */
export function DialogHost() {
  const dialog = useDialogStore((s) => s.dialog);
  return dialog ? renderDialog(dialog) : null;
}

function renderDialog(dialog: DialogState) {
  switch (dialog.kind) {
    case "report":
      return <ReportDialog target={dialog.target} />;
    case "plan":
      return <PlanDialog plan={dialog.plan} />;
    case "releaseIdea":
      return <ReleaseIdeaDialog ideaId={dialog.ideaId} />;
    case "addChannel":
      return <AddChannelDialog />;
    case "trustConfirm":
      return <TrustConfirmDialog channelId={dialog.channelId} />;
    case "suggestIdea":
      return <SuggestIdeaDialog appId={dialog.appId} />;
    case "confirmUninstall":
      return <ConfirmUninstallDialog appId={dialog.appId} />;
    case "confirmUnsigned":
      return <ConfirmUnsignedDialog appId={dialog.appId} channelId={dialog.channelId} />;
    case "proxy":
      return <ProxyDialog />;
    case "collection":
      return <CollectionDialog collectionId={dialog.collectionId} />;
    case "bundle":
      return <BundleDialog />;
  }
}
