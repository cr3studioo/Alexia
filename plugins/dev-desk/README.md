# Dev desk

Knows the git repositories in the folders you opened, picks out the lines of a log that matter, and drafts release notes. It only reads.

| Tool | What it does |
|---|---|
| `repos` | Every repository: branch, ahead and behind, uncommitted files |
| `repo` | One repository, with what changed and the last five commits |
| `log_tail` | The error lines at the end of a log file |
| `explain_error` | The same filter over pasted text |
| `release_notes` | Markdown from the commits between two tags |

It also raises a quiet notice for uncommitted work older than `stale_days`, and adds commits per repository to the weekly brief.

Needs `git` on the PATH. Only `rev-parse`, `status`, `log`, `diff --stat`, `tag` (listing), `remote -v` and `for-each-ref` are allowed, without a shell. User names and tokens are removed from remote addresses before they are stored.

Limits: a repository's own clean filters can still run when git compares files. UTF-16 log files are refused as binary.
