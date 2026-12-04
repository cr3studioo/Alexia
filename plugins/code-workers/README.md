# Coding workers

Hands coding jobs to **Codex** or **OpenCode**, and drives **Orca** from chat. Off until you turn
it on.

## What each needs

- **Codex**: the `codex` CLI, installed and signed in (`codex login`).
- **OpenCode**: the `opencode` CLI, installed and signed in (`opencode auth login`).
- **Orca**: the Orca app running, with its `orca` CLI on your PATH.

Everything runs under **your own accounts**. Alexia reads and stores no credential.

## It asks first

Starting a Codex or OpenCode job, dispatching in Orca and answering a worker each ask you first.
These programs have no per-action approval Alexia can answer, so after your yes a job works on its
own. Codex runs in its `workspace-write` sandbox. OpenCode follows its own permission settings,
and rejects what it would have to ask about.

A job's folder must be one you opened to Alexia. The task goes to Codex and OpenCode on stdin,
never on the command line.

## Orca's limits

- Dispatch takes the id of a task that **already exists** in the run; create tasks in Orca. (Orca
  takes new task text only on the command line.) It starts a Claude worker, and your project
  folder must be a worktree Orca knows.
- Orca takes an answer only on the command line, so other programs on this computer can see it
  while it is being sent.
- Dispatch and answer are sent as the run's coordinator.

## Versions read

Codex CLI 0.160.0 (`codex exec --help` and its `exec_events.rs`), OpenCode 1.19.6 (source of
`opencode run`; it was not installed), Orca 1.4.244 (`--help` and read-only `--json` output).
