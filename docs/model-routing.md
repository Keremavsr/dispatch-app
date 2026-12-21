# Model routing in Dispatch

Open **Manual** between the context indicator and **New chat** in the Boss chat. Options apply to the current workspace and start off. A separate global setting enables live usage tracking. With tracking disabled, the menu shows Paused when an option needs quota data.

- **Select models automatically** chooses the provider, model and effort before an eligible Boss message or template launch. Picking a model, effort or provider for Boss manually turns this off. Explicit spawn overrides and inline agents retain their settings.
- **Show model suggestions** displays the proposed or selected model with its most restrictive measured window and reset time. This can run alone.
- **Assign departments automatically** opens separate one-job sessions for identifiable social drafts, comparisons and operational checks. The templates stay available across jobs. A repeated brief reuses its running worker. The Boss reviews the task, and acceptance plus an idle session permits automatic shutdown. This option does not approve commands. With model selection off, departments require their original template model to be eligible.
- Choose Balanced, Save quota or Prioritize quality. Provider checkmarks allow participation. Only enabled, installed providers with a recognized model and current account usage qualify.

A provider change starts a new chat. The previous chat stays in history. Follow-ups, explicit model references, busy turns and pending questions stay with the existing Boss. Routing runs on new local chat submissions, not on background events. With no eligible choice Dispatch retains the manual model. A provider exclusion applies to automatic picks only.

The planner estimates complexity and model cost in tiers. It compares headroom with time left in each applicable window, discounts concurrent activity, and favors usable quota near reset. A depleted weekly or overall window disqualifies the candidate. Claude keeps one weekly percentage point in reserve. Estimates cannot predict the exact charge for a turn. Claude and Codex measurements expire after ten minutes. Antigravity uses a manual measurement for up to two hours because a refresh spends a turn. Refresh in Providers. Unknown models, missing reset times and failed measurements cannot win automatic selection.

## Fairness and local calibration

New templates have no continuity bonus. A running Boss can keep three points for session continuity. Exact ties use a fresh random seed with a provider key first and a model key second. More tied models at one provider give it no additional draws.

Version-specific starting preferences in route_evidence.rs are heuristics. Astra 6.3 receives a small preference for code migration, interface implementation, debugging and financial tasks. Evidence includes [Vals](https://www.vals.ai/research/gpt-6-3-astra-evaluation), [WebDev Arena](https://arena.ai/leaderboard/code/webdev) and [ATLAS-Finance](https://artificialanalysis.ai/evaluations/atlas-finance-aa). Fable 5.2 can qualify for complex requirements and data engineering, subject to shared Claude limits and an observed Fable window. Its extra headroom is an estimate. See [Anthropic](https://www.anthropic.com/claude-fable-and-mythos-5-2) and [Epoch AI](https://epoch.ai/publications/how-good-are-fable-5-2-and-gpt-6-2-astra-at-real-work). The latter compared an earlier Astra version. These sources do not establish an ordering for every workflow.

Boss and worker decisions can use reviewed tasks from the current operation. Up to 200 cards within 90 days are matched by domain and difficulty. The last valid lead verdict counts once. The adjustment starts at three samples per model and is capped at -16 to +14 points. Rework, rejection and retries lower the score. Median elapsed time, observed tokens and session usage differences use accepted samples only. Token and session measurements compare models within one provider. Session differences require the same account and reset window, fresh samples at both ends and no other same-provider Dispatch terminal at sampling. Other applications can still affect the estimate. No additional quota requests are made. Unreviewed replies do not train the selector.

## Effort selection and verification

The launch picker and the chat header use Claude's model catalog and the Codex account cache. Missing catalogs use fallback levels. The requested setting is distinct from the latest CLI observation, which can lag a command. An explicit model reference, a tool restriction or a provider-specific permission can limit automatic switching. The automatic range is low to xhigh. Creative but bounded jobs start at medium. A complex constraint problem can start at xhigh and drop to high under budget pressure. Max and Ultra require manual selection.

Only recorded effort levels are compared, within one model and comparable job class. Both adjacent levels need three or more reviewed observations. Approval policies do not produce lead reviews. Blanket acceptance confers no extra quality credit for volume.

For an offline transport test set CLAUDE_BIN and CODEX_BIN to the absolute paths of the native CLIs and run `node native/tools/effort-probe.cjs`. The disposable loopback fixture rejects requests once the model and effort fields can be inspected. PROBE_ULTRA=1 adds an optional diagnostic. With Codex 0.179.0 the custom endpoint received xhigh for Ultra. This does not verify how a subscription backend executes the request.

## Optional paired benchmark

The ignored Rust test isolated_workload_matrix uses the actual selector with a synthetic Codex catalog, fixed remaining limits and the eight cases in native/tools/effort-workload.json. Set DISPATCH_HOME to a nonexistent direct child of the temporary folder named dispatch-bench-<unique id> before running it. It writes choices.json in that directory. Restore the original environment afterwards.

The next step spends subscription usage. In an empty directory containing a copy of choices.json, set DISPATCH_REAL_BENCH=1 and CODEX_BIN to an absolute path to a signed-in Codex binary. Run node with the absolute path of native/tools/effort-workload.cjs. It alternates fixed Astra with the selected model and effort. Set REVERSE_ORDER=1 for a second run in a fresh folder with the same choices. Each run makes 16 calls. Results contain timing and usage counters, with exact answer checks. Keep results local.

## Offline integration check

On Windows, point ROUTING_TEST_CLI at a built Dispatch CLI, set DISPATCH_HOME to a new, nonexistent directory named dispatch-route-<unique id> directly under the temporary folder and run `cargo test --offline isolated_routing -- --ignored` from native. This uses Node terminal fixtures, simulated usage and the actual CLI inbox and task board. No subscription calls are required.
