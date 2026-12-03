A GitLab issue listing cut short by the page cap could skip an issue when more
issues shared one update time than a page holds. The cursor now goes back to
that time, so the next poll reads the group again.
