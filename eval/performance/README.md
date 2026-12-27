# Performance measurements

`measure.py` times Rhumbly on the repositories pinned in [`eval/corpus/repos.toml`](../corpus/repos.toml). It runs no other tool and scores no accuracy. `charts.py` turns the raw data into `summary.json` and the charts in the README. Both need Python 3.11 and no packages.

```sh
rhumbly eval corpus fetch --allow-network
python3 eval/performance/measure.py ~/.cache/rhumbly-eval/repos eval/results/DATE-SHA
python3 eval/performance/charts.py eval/results/DATE-SHA docs/assets
```

Run it on an otherwise idle machine. Repositories are measured one at a time on temporary copies.

- **First index:** `rhumbly index` with no Rhumbly index present. The operating system's file cache is not cleared, so this is not a cold-disk time.
- **Unchanged index:** the same command again, with no file changed.
- **Queries:** `symbol`, `callers`, `refs` and a literal `search`, for up to ten functions or methods per repository, chosen with a fixed seed from the first 1,000 names. Each is a new process, timed from start to exit.
- **Lines:** lines in tracked files of the seven supported languages, tests and vendored code included.
- **Failures:** a failed or timed-out command stays in `raw.jsonl` with its exit code and error, and is counted in `summary.json`.
- **Left out of the charts:** repositories where one index run reached the limit of stored facts (`extraction_skipped` above zero). `summary.json` lists them. Running `rhumbly index` again continues with the remaining files.
- **Deadline:** a query that reaches its 10-second default returns a partial answer with exit code 0. `summary.json` counts these.
