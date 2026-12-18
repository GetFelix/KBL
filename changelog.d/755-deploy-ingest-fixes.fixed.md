Deploy ingest no longer records a false rollback when GitHub cannot compare a
deployed commit with a merge (a 404): it writes nothing and tries again on a
later poll, so a rollback count that only ever rises is not poisoned. It skips
transient preview environments and lists production environments first, so
previews no longer push production out of the 8-environment cap or show another
branch's commit. A poll's deploy budget is also charged for a read that failed,
the repo it starts with rotates each poll, and an environment whose newest
deployment is unchanged costs no status reads. A revert counts only a line that
is exactly `Reverts owner/repo#N` or `Reverts #N` (a final period allowed), every
such line in a batch revert counts, and a line inside a code fence does not. A
`reverted` record the log refuses is no longer asked for on every poll.
