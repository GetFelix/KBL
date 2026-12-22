An action confirmed in a dialog (Accept, Reject, Close, Unflag, Block, Assign, Set
needs, Redo) could be dropped before it reached the tracker: the dialog closed as
it sent and took the request with it. The item then ignored every button until the
page was reloaded.
