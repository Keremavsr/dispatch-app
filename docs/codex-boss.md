# Codex Boss and agent reports in 0.2.14

## Run a Codex Boss through App Server

In Settings, under Agents, turn on **Codex App Server**. Start or restart a Codex Boss that already runs with automatic approvals and full access. The switch defaults to off. Restricted sessions, other providers and other agents keep their terminal. Turning the switch off and restarting the Boss returns to terminal mode.

This is a chat-only preview. The Boss uses a local stdio connection to the installed Codex CLI. Sign in to Codex with ChatGPT first. Dispatch checks the selected account before opening the thread and refuses API-key accounts in this mode. It never falls back to a separate API call. Normal plan limits apply. Manual compaction and interactive terminal prompts still require terminal mode. Unexpected approval requests are declined.

The Boss role and workspace instructions go to the thread separately from user input. Each incoming message has a Dispatch id and sender. While a turn runs, Dispatch targets that turn with `turn/steer`. After a rejected steer it can start a new turn once the old turn has ended. Dispatch moves the inbox file to .rpc-pending before contacting Codex. A timeout, disconnect or interrupted restart may leave delivery unconfirmed. Dispatch keeps the original file as .rpc-uncertain and warns you instead of replaying it. Check the conversation before resending. This also covers a crash between reserving the file and writing the request.

## Pick a template and read reports

The Boss catalogue shows qualified names. Use the name exactly as listed, such as `global:reviewer` or `built-in:reviewer`. The old short names still work. A provider, model, effort, tool list or app list can be set for one run. Switching providers clears incompatible model, effort and permission defaults. Temporary agents still need `--prompt`.

```sh
dispatch tasks --results
dispatch tasks --results --agent reviewer
dispatch tasks --results --id abcd
```

Only reports addressed to the caller for tasks it assigned are listed. The result includes multiple messages, including reports that arrived after the task closed. An explicit reply id is preferred. Without it, a report belongs to the most recent assignment to that agent at the time it was sent. For overlapping work, use separate agents or an explicit reply id.

## Discover tools and skills

```sh
dispatch capabilities tools --no-health
dispatch capabilities health
dispatch capabilities agents
dispatch capabilities skills typography
dispatch capabilities skill NAME
dispatch capabilities roots
```

Discovery reads the local catalogue. A health check contacts local addresses without starting services. A successful HTTP response does not verify account access. A listed skill may need to be read manually. Check its provider requirements before using it. Connected apps continue to use their existing gateway when present.

## Windows smoke test

1. Keep App Server off. Verify an existing Claude chat, a tool call and a reply from a helper.
2. Enable App Server and restart an eligible Codex Boss. Send two messages during one long turn. Verify that the second instruction affects the same turn.
3. Have a helper send two reports. Verify both in the Boss task results and check that a separate lead cannot read them through this command.
4. Interrupt, resume, and check that the conversation stays in the same thread. Disable the switch and restart to confirm the terminal still works.
