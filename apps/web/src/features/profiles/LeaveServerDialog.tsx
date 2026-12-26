import { Button, Dialog } from "@prism/ui";

/** Asks before a phone gives up its downloads for another server. */
export function LeaveServerDialog({ onLeave, onClose }: { onLeave: () => void; onClose: () => void }) {
  return (
    <Dialog
      open
      onClose={onClose}
      size="sm"
      title="Remove downloads?"
      data-testid="leave-server-dialog"
      onSubmit={onLeave}
      footer={
        <>
          <Button type="button" variant="ghost" size="sm" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" size="sm" variant="destructive" data-testid="leave-server-submit">
            Remove and continue
          </Button>
        </>
      }
    >
      <p className="text-sm text-muted-foreground">
        This phone keeps downloads from one server at a time. Come back to this one and sync to download them again.
      </p>
    </Dialog>
  );
}
