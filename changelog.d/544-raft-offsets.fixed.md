A write to `work.events` no longer fails with `moved under this write` when Felix's Raft group took the offset with an
entry of its own, as happens in the first moments of a new log or after a leader change. The tracker reads the log
again and, if it holds nothing new, sends the write again.
