# Compare fixtures

What Compare makes of a set of runs, as cases the web app and the CLI are both held to. The web app's rules are `packages/run-view/src/compare-figures.ts` in rvrs-dev/app. The CLI's port is `rvrs compare` in rvrs-dev/cli, which keeps a byte-for-byte copy of this folder in `schema/compare`.

Each file is one case:

- `name` and `description` say what the case holds.
- `reports` are the runs in the order Compare takes them. The first is the baseline. Each is a run report as `schema/run-report.schema.json` in rvrs-dev/cli describes it.
- `expected.names` is each run's name in a comparison: the tool and target, then the probe's protocol and port and its TOS byte where they aren't ICMP echo with a TOS byte of 0, joined by " · ".
- `expected.figures` is one row per figure any run measured, in Compare's order, with a cell per run. A cell is `null` where the run didn't measure the figure, and otherwise `text`, the figure as written, and `delta`, its distance from the baseline's or `null`.
- `expected.pathChanges` has one value per run after the baseline: the TTL where its path leaves the baseline's, `null` when no hop differs, or `"none"` when either run has no path. At each TTL two runs are on the same path while the addresses that answered there overlap. A hop's addresses are its `responders` when the report lists them, else its `address`. A hop without a reply in either run is passed over.

`pnpm --filter @rvrs/run-view compare:fixtures` writes the files from the rules as they are. Run it after changing a rule on purpose, read the diff, and copy the folder to the CLI.
