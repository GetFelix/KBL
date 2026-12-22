Items can wait on workflow runs (#449). `work_complete` takes `runs`, the item is Blocked until they all
succeed, and a failed one becomes `fix_check` work or goes to Needs you. Needs log format 65.

The golden corpus gains `format_65`: a wait on two runs, one passing and one failing into a `fix_check`.
