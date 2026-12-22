The dev stack guide says that on Felix 0.8 the tracker's first write to a new `work.events` can be refused while the shard's
Raft group forms, and that sending it again works. The dev stack checks retry that refusal.
