package main

import (
	"flag"
	"fmt"
	"io"
	"slices"
	"strings"
)

// Relative tiers are local planning heuristics from the 2026-12-21 comparison,
// not prices or a quality guarantee. Do not rank unknown versions by name.
type profile struct {
	tier   int
	effort string
}

var profiles = map[string]profile{
	"claude/claude-haiku-5-5":  {1, "default"},
	"codex/gpt-6.1-terra":      {2, "medium"},
	"claude/claude-sonnet-5-5": {3, "medium"},
	"codex/gpt-6.2-sol":        {3, "medium"},
	"claude/claude-opus-5-5":   {4, "high"},
	"codex/gpt-6.3-astra":      {4, "high"},
	"claude/claude-fable-5-2":  {5, "high"},
}

func recommend(root, operation string, args []string, out io.Writer) error {
	f := flag.NewFlagSet("recommend", flag.ContinueOnError)
	f.SetOutput(out)
	allowed := f.String("eligible", "", "comma-separated agents already allowed by project, permissions, quota and cost (required for model work)")
	family := f.String("task", "", "local, transform, visual, code, review, architecture")
	mode := f.String("mode", "balanced", "economy, balanced, maximum")
	manual := f.String("agent", "", "require this agent, no substitution")
	tool := f.String("tool", "", "required configured tool")
	risk := f.Bool("critical", false, "high error cost or hard to verify")
	blocker := f.String("blocker", "", "tool, context, scope, verification or logic")
	previous := f.String("previous", "", "agent whose reasoning failed")
	if err := f.Parse(args); err == flag.ErrHelp {
		return nil
	} else if err != nil {
		return err
	}
	if f.NArg() != 0 {
		return fmt.Errorf("unexpected arguments")
	}
	targets := map[string]int{"local": 0, "transform": 1, "visual": 2, "code": 3, "review": 3, "architecture": 4}
	target, ok := targets[*family]
	if !ok || !slices.Contains([]string{"economy", "balanced", "maximum"}, *mode) {
		return fmt.Errorf("invalid task or mode, see recommend --help")
	}
	switch *blocker {
	case "tool", "context", "scope", "verification":
		fmt.Fprintf(out, "Resolve %s first. Verify the fix locally before another model attempt.\n", *blocker)
		return nil
	case "logic":
		if *previous == "" {
			return fmt.Errorf("identify --previous for a reasoning failure")
		}
	case "":
	default:
		return fmt.Errorf("unknown blocker")
	}
	if target == 0 && *manual == "" && *tool == "" && *blocker == "" {
		fmt.Fprintln(out, "Local check. No model needed.")
		return nil
	}
	if *allowed == "" {
		return fmt.Errorf("supply --eligible after checking project rules, permissions, quota and cost")
	}
	rows, err := rosterRows(root, operation, "")
	if err != nil {
		return err
	}
	if *risk {
		target = max(target, 4)
	}

	if *mode == "economy" && !*risk && *family == "review" {
		target = 2
	}
	if *blocker == "logic" {
		prior := 0
		for _, r := range rows {
			if r.Name == *previous {
				prior = profiles[r.Provider+"/"+r.Model].tier
			}
		}
		if prior == 0 {
			return fmt.Errorf("prior model unknown, review manually")
		}
		target = max(target, prior+1)
	}
	eligible := strings.Split(*allowed, ",")
	var best selection
	bestTier := 0
	for _, r := range rows {
		if r.Stopped || !slices.Contains(eligible, r.Name) || (*manual != "" && r.Name != *manual) {
			continue
		}
		if *tool != "" && (r.Tools == "none" || !slices.Contains(strings.Split(r.Tools, ","), *tool)) {
			continue
		}
		p, known := profiles[r.Provider+"/"+r.Model]
		if *manual == "" {
			if !known || p.tier < target || (bestTier > 0 && ((*mode == "maximum" && p.tier <= bestTier) || (*mode != "maximum" && p.tier >= bestTier))) {
				continue
			}
			if *family == "visual" && r.Model != "gpt-6.1-terra" {
				continue
			}
		}
		if *blocker == "logic" && (!known || p.tier < target || r.Name == *previous) {
			continue
		}
		if r.Effort == "" {
			r.Effort = p.effort
			if r.Effort == "" {
				r.Effort = "default"
			}
		}
		best = r
		bestTier = p.tier
	}
	if best.Name == "" {
		return fmt.Errorf("no eligible match, keep current settings and check constraints")
	}
	why := "lowest eligible tier meeting the task threshold"
	if *mode == "maximum" {
		why = "highest eligible tier meeting the task threshold"
	}
	if *manual != "" {
		why = "manual selection"
	} else if *blocker == "logic" {
		why = "higher tier after reasoning failure; share only conflict, source and relevant diff"
	}
	fmt.Fprintf(out, "Advisory only: %s %s/%s effort=%s mode=%s task=%s critical=%t. %s. Local catalog 2026-12-21, heuristic. No model called.\n", best.Name, best.Provider, best.Model, best.Effort, *mode, *family, *risk, why)
	return nil
}
