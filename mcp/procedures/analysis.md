# kbl-analysis: mapping a feature

For `analysis` items under a feature.

Required result: link proposals on the feature through `work_propose_link`, and, where they help, a
pull request with flow files. Never a ruling, a fix or a change to the spec.

1. Read the feature with `work_docs`: its docs and their summaries, its items and links, the
   proposals so far and the code index. Read the spec and the code the docs name.
2. Propose what a person would want linked: which docs each item changes or reads, the order between
   items (one waits for another), docs that are missing or not yet linked, and the code symbols an
   item will change. Give each proposal a reason a triager can check.
3. Propose only what you found. Do not repeat a proposal that is already open or was rejected.
4. If a flow diagram would explain the feature, open a pull request that adds or changes `flow`
   files and report it with `work_progress`.
5. Complete the item. Your proposals stay open for a person to accept or reject.
