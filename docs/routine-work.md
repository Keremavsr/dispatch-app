# Routine work in Dispatch

Enable **Task coordination** in project settings. Use a saved template, a fresh worker name and only the apps needed for the assignment. The examples assume a project template named reviewer.

The lead supplies the current goal, relevant project rules and source locations. It reviews the result and decides which durable facts belong in the project's shared vault. A new chat does not need old conversations. Previous chats remain available.

## One assignment

Example commands for a lead inside an active operation, with a fictional task ID.

    dispatch spawn --template project:reviewer --routine --name reviewer-17 --task-file brief.md
    dispatch tasks --brief --agent reviewer-17
    dispatch tasks --results --id example17
    dispatch tasks --id example17 --review accepted

Only use accepted after checking the work. Use rework or rejected for other outcomes. The last decision is a lead's assessment, never the user's permission to take external action. Routine mode is opt-in. It requires a saved template, an unused worker name and a task.

An idle routine stops after the lead accepts or rejects the completed attempt. Rework leaves it available. After 30 minutes without work it can stop even without a review. Pending input, active work, open questions and running children prevent shutdown. History and the template remain available.

## File isolation

Run the following at the repository root with the original Dispatch project selected. Edit only the path returned by start. Starting again returns the same path. Worktrees share the Git repository and are not a security boundary.

    dispatch tasks --id example17 --workspace start
    dispatch tasks --id example17 --workspace status
    dispatch tasks --id example17 --workspace diff
    dispatch tasks --id example17 --workspace reset

Start creates a detached checkout under `.dispatch/task-workspaces/` at the current commit. Reset keeps previous attempts. Use `--workspace turn` after claiming files to include local edits and new files in the baseline. The turn’s file list is fixed at creation. Status and diff warn about excluded changes. The lead can release a claim with `dispatch tasks --id ID --release FILE`. A stalled task no longer blocks another writer.

Closing the task removes clean workspaces. If any attempt has edits, untracked files or a different commit, review and save the changes first. Then use `dispatch tasks --id ID --workspace remove` to discard all attempts. Nothing is merged automatically.

## Compact evidence

    dispatch summarize --file build.log
    dispatch summarize --file response.json --fields /status,/items/0/name
    dispatch summarize --file source.go --line 42
    dispatch summarize --calc "0.1 + 0.2"

Use --since with the fingerprint returned by summarize to suppress identical results. A JSON projection compares only selected values. To inspect the original use summarize --file build.log --full. Diagnostics are pattern matches. Verify the process exit status.
