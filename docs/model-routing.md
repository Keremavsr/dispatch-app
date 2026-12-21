# Model routing in Dispatch

Open **Manual** between the context indicator and **New chat** in the Boss chat. Options apply to the current workspace and start off. A separate global setting enables live usage tracking. With tracking disabled, the menu shows Paused when an option needs quota data.

- **Select models automatically** chooses the provider, model and effort before an eligible Boss message or template launch. Picking a model, effort or provider for Boss manually turns this off. Explicit spawn overrides and inline agents retain their settings.
- **Show model suggestions** displays the proposed or selected model with its most restrictive measured window and reset time. This can run alone.
- **Assign departments automatically** opens separate one-job sessions for identifiable social drafts, comparisons and operational checks. The templates stay available across jobs. A repeated brief reuses its running worker. The Boss reviews the task, and acceptance plus an idle session permits automatic shutdown. This option does not approve commands. With model selection off, departments require their original template model to be eligible.
- Choose Balanced, Save quota or Prioritize quality. Provider checkmarks allow participation. Only enabled, installed providers with a recognized model and current account usage qualify.

A provider change starts a new chat. The previous chat stays in history. Follow-ups, explicit model references, busy turns and pending questions stay with the existing Boss. Routing runs on new local chat submissions, not on background events. With no eligible choice Dispatch retains the manual model. A provider exclusion applies to automatic picks only.

The planner estimates complexity and model cost in tiers. It compares headroom with time left in each applicable window, discounts concurrent activity, and favors usable quota near reset. A depleted weekly or overall window disqualifies the candidate. Claude keeps one weekly percentage point in reserve. Estimates cannot predict the exact charge for a turn. Claude and Codex measurements expire after ten minutes. Antigravity uses a manual measurement for up to two hours because a refresh spends a turn. Refresh in Providers. Unknown models, missing reset times and failed measurements cannot win automatic selection.

## Offline integration check

On Windows, point ROUTING_TEST_CLI at a built Dispatch CLI, set DISPATCH_HOME to a new, nonexistent directory named dispatch-route-<unique id> directly under the temporary folder and run `cargo test --offline isolated_routing -- --ignored` from native. This uses Node terminal fixtures, simulated usage and the actual CLI inbox and task board. No subscription calls are required.
