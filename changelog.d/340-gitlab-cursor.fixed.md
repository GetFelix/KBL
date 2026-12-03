GitLab cursor ordering now preserves fractional timestamp precision when
comparing updates and sorting issues, comments, and offset timestamps.
If an issue changes while a paged listing is in progress, its earlier timestamp
is retained as the cursor so the next poll re-reads that group.
