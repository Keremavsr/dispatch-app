# Routine work in Dispatch

Use an existing department definition across jobs. Start each unrelated assignment with a new worker name. The built-in social, analysis and operations templates use Codex with connected apps disabled by default. Enable only the apps needed for an authorized assignment. A project may limit which templates are visible.

The lead supplies the current goal, relevant project rules and source locations. It reviews the result and decides which durable facts belong in the project's shared vault. A new chat does not need old conversations. Previous chats remain available.

## One assignment

Example commands for a lead inside an active operation, with a fictional task ID.

    dispatch spawn --template built-in:analysis --routine --name analysis-17 --task-file brief.md
    dispatch tasks --brief --agent analysis-17
    dispatch tasks --results --id example17
    dispatch tasks --id example17 --review accepted

Only use accepted after checking the work. Use rework or rejected for other outcomes. The last decision is a lead's assessment, never the user's permission to take external action. Routine mode is opt-in. It requires a saved template, an unused worker name and a task.

On the periodic check, Dispatch stops a routine agent only after an observed turn end and a matching acceptance by its assigning agent. A new task, question, running child, unresolved prompt, pending input or unread inbox prevents closure. If the client cannot establish idleness, the process stays open. The stop preserves history and does not delete the template. No background schedule is created.

## File isolation

Run the following at the repository root with the original Dispatch project selected. Edit only the path returned by start. Starting again returns the same path. Worktrees share the Git repository and are not a security boundary.

    dispatch tasks --id example17 --workspace start
    dispatch tasks --id example17 --workspace status
    dispatch tasks --id example17 --workspace diff
    dispatch tasks --id example17 --workspace reset

Start creates a detached sibling checkout at the current commit. Uncommitted work, untracked files and submodule contents are not copied. Reset starts another checkout at the same commit while preserving earlier attempts. Status shows previous locations, tracked changes and untracked paths. Diff includes tracked changes only. Untracked files must be reviewed separately. These commands do not merge changes, delete worktrees, change the original branch or switch an agent's working directory. Review each attempt before any cleanup.

## Compact evidence

    dispatch tool log demo --brief
    dispatch summarize --file build.log
    dispatch summarize --file response.json --fields /status,/items/0/name
    dispatch summarize --file source.go --line 42
    dispatch capabilities health demo --changes
    dispatch capabilities health demo --changes --fresh

Use --since with the fingerprint returned by summarize or a brief tool log to suppress identical results. A JSON projection compares only selected values. To inspect the original use summarize --file build.log --full or omit --brief on a tool log. Keep piped source data separately if it will be needed again. Diagnostics are pattern matches, not proof of a passing test. Verify the process exit status.

Health changes are scoped to the project, operation and reader. A repeated check can reuse up to five seconds of results. The log modification time and tool configuration invalidate cached checks. A forced check still suppresses an unchanged response. Omit --changes for full current results.
