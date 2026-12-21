Items can wait on workflow runs (#449). `work_complete` takes `runs`, the item is Blocked until they all
succeed, and a failed one becomes `fix_check` work or goes to Needs you. Needs log format 64.
