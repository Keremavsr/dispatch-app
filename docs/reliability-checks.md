# Local verification and operator choices

These commands apply to the verification build. They do not install an application or switch a live account. Run them from the project root in the active operation.

## Delivery, browser and compatibility

A final send's identifier remains on its card across restart. A replay cannot close another card for that worker. A send older than the open assignment cannot close it. Check uncertain RPC deliveries against chat before resending. Unknown and malformed log rows remain in the original log.

Run `dispatch browser status` to probe both Dispatch endpoints. Pass `--host available|empty|unavailable|unknown` and `--direct available|unavailable|unknown` for observations from the active client. Never use one endpoint to infer the others. The CLI cannot open the host inside another process.

On a provider upgrade run `node desktop/scripts/check-provider-compat.cjs PREVIOUS.json`. Omit the file for the first snapshot. Save stdout as UTF-8 JSON locally. Versions, help flags and a hash of the executable path are recorded. A changed row or missing signal needs review. Run `go test -count=1 ./internal/provider ./cmd/dispatch`, then `cargo test --offline` in native for stream fixtures, permissions, CLI paths, reconnect, fallback and metering. Keep the previous verified build until an interactive test passes. Help flags alone cannot prove login or connectivity.

## Scope and rollback

Use a fresh name with `dispatch spawn --routine` and a saved role. An identical assignment already open under the same lead is rejected when visible on the board. Different wording and simultaneous submissions can bypass this check. Use one writer per file. Lead acceptance and a quiet inbox are required for routine shutdown. No chat deletion.

For each non-sensitive input or expected output run `dispatch tasks --id ID --claim PATH`, then `dispatch tasks --id ID --workspace turn`. Edit only the returned linked checkout. Its initial snapshot includes the claimed regular files up to 32 MiB each, including dirty and new ones. Unclaimed files start at HEAD. Keep the first checkout for reset. `--workspace diff` compares only the claimed paths, using an isolated Git index and object store. `--workspace reset` keeps previous attempts and restores that snapshot into another checkout. Do not remove the original worktree during a task. No automatic merge. To start from committed files only use `--workspace start` instead of turn.

## Bounded evidence

- `dispatch summarize --file after.txt --before before.txt --quiet` compares line counts, omits identical lines, reports pure reordering, and stays quiet on identical snapshots. This accepts a text export of an accessibility tree.
- `dispatch summarize --file tests.log --exit-code 1` propagates failure. Supply the actual process exit code. Diagnostic matches are hints.
- `dispatch summarize --calc "0.1 + 0.2"` returns an exact rational. No shell evaluation.
- `dispatch tasks --usage --costs costs.json` reads a local snapshot without copying it. Use the exact task start stamp. Unknown amounts remain unknown. Example with synthetic data

```json
{"AsOf":"2026-01-02T10:00:00Z","Tasks":{"trial":{"StartedAt":"2026-01-02T09:00:00Z","RemainingPercent":50,"APIEquivalentUSDCents":12,"PaidUSDCents":0}}}
```

## Local recommendation

`dispatch recommend --task code --eligible coder --constraints limits.json` intersects the caller's allowlist with matching agents. Use an unexpired snapshot for this operation. Remaining, required and reserve are percentage points. Seconds and cents are per attempt. A missing numeric constraint fails closed. Equal tiers favor existing context, then lower cost and time. No automatic launch or purchase. Without the file the caller remains responsible for limits.

```json
{"Operation":"trial","Expires":"2026-01-02T10:00:00Z","Reserve":1,"DeadlineSeconds":90,"MaxCents":0,"Agents":{"coder":{"ProjectAllowed":true,"Permission":true,"ContextReady":true,"Provider":"codex","Model":"gpt-6.2-sol","Remaining":5,"Required":1,"Seconds":30,"Cents":0}}}
```

For logic failures add `--blocker logic --previous coder --consult packet.json` with a higher-tier eligible agent. Only Conflict, Source and Diff strings up to 4096 bytes each are accepted. Review and redact them before use. The CLI prints a local packet and sends nothing.

## Corrections and memory

A lead marks the old attempt rejected or rework, links the new task via --retry-of, and accepts the corrected result. Only the local operator outside the agent context can add `dispatch tasks --id NEW --confirm-correction --reason verification`. The annotation links the two existing cards under the same lead. This records provenance by caller context, without identity authentication or authority to act. Inspect via --history. Never use an agent review as evidence of user approval.

For new memory_learn entries supply source, condition and revisit. Incomplete legacy calls create a review warning. Explicit current validity requires all three. Set validity to conflict for disputed evidence. A due review_at or conflict suppresses the summary in the opening context pending verification. Existing notes are not rewritten.

## Opt-in process checks

Run from native with an installed Codex CLI. These ignored tests are never run by the default suite.

- `cargo test --offline live_provider_terminals -- --ignored --nocapture` launches version checks for each installed CLI using the Dispatch resolver and pseudo terminal. It returns to Codex at the end. Run the separate compatibility script to inspect supported help flags.
- For `cargo test --offline live_process_review_and_replay -- --ignored --nocapture`, point DISPATCH_HOME and DISPATCH_TEST_HOME to the same new temporary directory directly under the system temp folder named dispatch-live-<unique>. Point DISPATCH_FIXTURE_CLI to a verified dispatch.exe. Use a new folder for each run. The fixture starts two Codex terminal processes and feeds turn boundaries to the real engine in a controlled order. The CLI reviews isolated cards. The test invokes the normal shutdown check directly instead of waiting for its periodic timer.
- Only after permission to use the subscription, set DISPATCH_LIVE_PROBES=1 to obtain the fixture replies from two additional independent Codex App Server sessions. This uses three short model turns. DISPATCH_LIVE_DISCONNECT=1 interrupts the first disposable server after its reply before resuming the thread. The fixture never targets the active desktop application. The check covers cross-thread routing and recovery after a completed response. It does not establish delivery if the network fails before acknowledgement.

## Switching Boss between providers

The provider switch defaults to a new chat. After switching away from a Codex or Claude Boss, choose Resume previous to reattach the last saved chat for that provider in this operation. The template includes its model, tool selection and permissions. Check the account and saved chat before stopping the running Boss. Do not transfer a session identifier to another provider. A missing, modified or incompatible saved session should leave the current Boss in place. A CLI failure after startup is separate from these preflight checks.

- Run the isolated_boss_switch ignored Rust test with DISPATCH_HOME set to a new, absent directory directly under the system temp directory named dispatch-switch- followed by a unique ID. The test uses a Node stand-in for each terminal.
- With subscription access and sufficient remaining allowance, select DISPATCH_LIVE_PROVIDER=switch for TestLiveRoundTrip. Two turns per provider alternate Codex, Claude, Codex, Claude in one temporary working directory. Each CLI must remember its own random literal on resume without another copy in the prompt.
- On a Windows test desktop run tools/bellyflop/bench/window-guard.ps1 with -Exe pointing to the built Bellyflop executable. Two local test windows share the same title. The check exercises explicit selection, ambiguous names, focus changes, closed targets and stale window numbers. It never needs an external model or a real user message. A focus change does not simulate a physical mouse interruption.

## Browser routes and provider round trips

The browser status command suggests a route based on the active client reports and the two independent loopback checks. It neither changes the selected profile nor starts Chrome. A working direct connector can be selected even if the unified browser host fails. Pass only measured states, for example `dispatch browser status --host unavailable --direct available`.

Use `--target brave|edge|chrome|app` for a specific window. Report the observed window state separately with `--desktop controls|image|minimized|blocked|unknown`. For example, `dispatch browser status --target brave --host unavailable --direct available --desktop controls` keeps the requested browser. For a desktop application use `dispatch browser status --target app --desktop image` to skip browser probes. These are client observations, not permissions. Never pass a title, a URL or message contents.

If the tab host fails, inspect the requested window independently. Verify one matching window, restore it if minimized, then refresh its state. When the accessibility tree is missing, check a fresh screenshot if allowed. Verify each action by observing its result. A screenshot alone does not establish input access. Preserve the user's profile and restore the original window state.

`TestLiveRoundTrip` in internal/provider is opt-in. After verifying subscription access and allowance, set DISPATCH_LIVE_PROVIDER for one test process to claude, antigravity, gemini, opencode, qoder or copilot, then run `go test -count=1 -run TestLiveRoundTrip -v ./internal/provider`. Leave the variable unset for ordinary test runs. Copilot also requires an explicit positive DISPATCH_COPILOT_TEST_CREDITS per-turn ceiling. A ceiling does not prevent billing after plan exhaustion. Do not run with exhausted allowance or unverified cost.

The probe runs in an empty temporary working directory, omits API keys and environment tokens, and uses the installed CLI's existing authentication. It requests a random literal and resumes the session in a separate process without repeating that literal. It checks parsed text and session continuity and fails if the parser observes a tool request. The provider may retain test conversations. Only the status, event categories and a short list of recognized error signals are reported. This check covers the CLI path, not every interactive desktop flow.
