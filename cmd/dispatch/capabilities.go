package main

import (
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"github.com/fatihacan1/dispatch-app/internal/capabilities"
)

const capabilitiesUsage = `usage: dispatch capabilities [COMMAND] [--json]

What an agent can use on this computer. Reads files and asks local pages only; never starts a tool,
never shows a tool's command, environment or settings.

  (none)              custom tools with their health, and the skill folders
  agents [QUERY]      configured providers, models, tools and app selection for this operation
  tools [QUERY]       custom tools, filtered by every word of QUERY   [--no-health]
  tool ID             one tool: note, page, folder, log file, health
  health [ID...]      ask each tool's local address whether it answers
  skills [QUERY]      skills (SKILL.md) in every folder, filtered      [--limit N]
  skill NAME          one skill: where its SKILL.md is, what it is for, who loads it
  roots               the skill folders and who loads them

Flags: --json prints JSON; --limit N caps a list (default 60, 0 = all).`

// capabilityOpts are the flags; everything else is a word of the command.
type capabilityOpts struct {
	json     bool
	noHealth bool
	limit    int
	words    []string
}

func parseCapabilityArgs(args []string) (capabilityOpts, error) {
	o := capabilityOpts{limit: 60}
	for i := 0; i < len(args); i++ {
		a := args[i]
		switch {
		case a == "--json" || a == "-json":
			o.json = true
		case a == "--no-health":
			o.noHealth = true
		case a == "--limit" || a == "-limit":
			if i+1 >= len(args) {
				return o, fmt.Errorf("--limit needs a number")
			}
			i++
			n, err := strconv.Atoi(args[i])
			if err != nil || n < 0 {
				return o, fmt.Errorf("--limit needs a number")
			}
			o.limit = n
		case strings.HasPrefix(a, "--limit="):
			n, err := strconv.Atoi(strings.TrimPrefix(a, "--limit="))
			if err != nil || n < 0 {
				return o, fmt.Errorf("--limit needs a number")
			}
			o.limit = n
		case strings.HasPrefix(a, "-") && a != "-":
			return o, fmt.Errorf("unknown flag %s", a)
		default:
			o.words = append(o.words, a)
		}
	}
	return o, nil
}

// capabilityPlaces works out the folders: the app's global folder, this project's Dispatch folder (the CLI's bus
// root) and its project folder, the home folder and Claude Code's folder.
func capabilityPlaces(busRoot, cwd, home string, env func(string) string) capabilities.Places {
	p := capabilities.Places{Global: beyinGlobalDir(env), Home: home}
	if home != "" && env("DISPATCH_GLOBAL_DIR") == "" {
		p.Global = filepath.Join(home, ".dispatch")
	}
	if busRoot != "" {
		p.Project = busRoot
		if filepath.Base(busRoot) == ".dispatch" {
			p.Workspace = filepath.Dir(busRoot)
		}
	}
	if p.Workspace == "" {
		p.Workspace = cwd
	}
	if c := env("CLAUDE_CONFIG_DIR"); c != "" {
		p.Claude = c
	} else if home != "" {
		p.Claude = filepath.Join(home, ".claude")
	}
	return p
}

const healthWait = 1500 * time.Millisecond

func capabilitiesMain(args []string, p capabilities.Places, stdout, stderr io.Writer) int {
	if len(args) > 0 && (args[0] == "--help" || args[0] == "-h" || args[0] == "help") {
		fmt.Fprintln(stdout, capabilitiesUsage)
		return 0
	}
	o, err := parseCapabilityArgs(args)
	if err != nil {
		fmt.Fprintln(stderr, err)
		fmt.Fprintln(stderr, capabilitiesUsage)
		return 2
	}
	cmd, rest := "", []string(nil)
	if len(o.words) > 0 {
		cmd, rest = o.words[0], o.words[1:]
	}
	query := strings.Join(rest, " ")
	fail := func(e error) int { fmt.Fprintln(stderr, e); return 1 }
	tools := func() ([]capabilities.Tool, bool) {
		t, e := capabilities.LoadTools(p.Global, false)
		if e != nil {
			fmt.Fprintf(stderr, "could not read the custom tools list: %v\n", e)
			return nil, false
		}
		return t, true
	}
	switch cmd {
	case "agents":
		if e := agentRoster(p.Project, p.Global, os.Getenv("DISPATCH_OPERATION_ID"), query, o.json, stdout); e != nil {
			return fail(e)
		}
		return 0
	case "", "summary":
		t, ok := tools()
		if !ok {
			return 1
		}
		capabilities.CheckAll(t, healthWait)
		roots := capabilities.Roots(p)
		_ = capabilities.Scan(roots)
		if o.json {
			return writeJSON(stdout, map[string]any{"tools": t, "skillRoots": roots})
		}
		printTools(stdout, t)
		fmt.Fprintln(stdout)
		printRoots(stdout, roots)
		fmt.Fprintln(stdout, "\nMore: dispatch capabilities tool ID | skills QUERY | skill NAME | --help")
	case "tools":
		t, ok := tools()
		if !ok {
			return 1
		}
		t = capabilities.SearchTools(t, query)
		if !o.noHealth {
			capabilities.CheckAll(t, healthWait)
		}
		t = capped(t, o.limit)
		if o.json {
			return writeJSON(stdout, t)
		}
		if len(t) == 0 {
			fmt.Fprintf(stdout, "No custom tool matches %q.\n", query)
			return 0
		}
		printTools(stdout, t)
	case "tool":
		if query == "" {
			return fail(fmt.Errorf("usage: dispatch capabilities tool ID"))
		}
		t, ok := tools()
		if !ok {
			return 1
		}
		x, found := capabilities.FindTool(t, query)
		if !found {
			return fail(fmt.Errorf("no custom tool %q; dispatch capabilities tools lists them", query))
		}
		h := capabilities.Check(x, healthWait)
		x.Health = &h
		if o.json {
			return writeJSON(stdout, x)
		}
		printTool(stdout, x)
	case "health":
		t, ok := tools()
		if !ok {
			return 1
		}
		if len(rest) > 0 {
			var picked []capabilities.Tool
			for _, id := range rest {
				x, found := capabilities.FindTool(t, id)
				if !found {
					return fail(fmt.Errorf("no custom tool %q", id))
				}
				picked = append(picked, x)
			}
			t = picked
		}
		capabilities.CheckAll(t, healthWait)
		if o.json {
			out := make([]map[string]any, len(t))
			for i, x := range t {
				out[i] = map[string]any{"id": x.ID, "name": x.Name, "url": x.HealthURL, "health": x.Health}
			}
			return writeJSON(stdout, out)
		}
		for _, x := range t {
			fmt.Fprintf(stdout, "%-22s %s\n", x.ID, healthLine(x))
		}
	case "skills":
		roots := capabilities.Roots(p)
		s := capabilities.SearchSkills(capabilities.Scan(roots), query)
		total := len(s)
		s = capped(s, o.limit)
		if o.json {
			return writeJSON(stdout, map[string]any{"total": total, "skills": s, "roots": roots})
		}
		if total == 0 {
			if query == "" {
				fmt.Fprintln(stdout, "No skills found.")
			} else {
				fmt.Fprintf(stdout, "No skill matches %q.\n", query)
			}
			printRoots(stdout, roots)
			return 0
		}
		for _, x := range s {
			fmt.Fprintf(stdout, "%-28s [%s] %s\n", x.Name, x.Scope, capabilities.Summary(x.Description, 110))
		}
		if total > len(s) {
			fmt.Fprintf(stdout, "... %d more; narrow it with a query or use --limit 0\n", total-len(s))
		}
		fmt.Fprintln(stdout, "Details and the SKILL.md path: dispatch capabilities skill NAME")
	case "skill":
		if query == "" {
			return fail(fmt.Errorf("usage: dispatch capabilities skill NAME"))
		}
		roots := capabilities.Roots(p)
		found := capabilities.FindSkill(capabilities.Scan(roots), query)
		if len(found) == 0 {
			return fail(fmt.Errorf("no skill %q; dispatch capabilities skills %s searches for it", query, query))
		}
		if o.json {
			return writeJSON(stdout, found)
		}
		loads := map[string]string{}
		for _, r := range roots {
			loads[r.Scope] = r.Loads
		}
		for i, x := range found {
			if i > 0 {
				fmt.Fprintln(stdout)
			}
			fmt.Fprintf(stdout, "%s [%s]\n", x.Name, x.Scope)
			if x.Description != "" {
				fmt.Fprintf(stdout, "  %s\n", x.Description)
			}
			fmt.Fprintf(stdout, "  SKILL.md:  %s\n  loaded by: %s\n", x.File, loads[x.Scope])
			if x.Note != "" {
				fmt.Fprintf(stdout, "  note:      %s\n", x.Note)
			}
		}
	case "roots":
		roots := capabilities.Roots(p)
		_ = capabilities.Scan(roots)
		if o.json {
			return writeJSON(stdout, roots)
		}
		printRoots(stdout, roots)
	default:
		fmt.Fprintf(stderr, "unknown command %q\n%s\n", cmd, capabilitiesUsage)
		return 2
	}
	return 0
}

func capped[T any](l []T, n int) []T {
	if n > 0 && len(l) > n {
		return l[:n]
	}
	return l
}

func writeJSON(w io.Writer, v any) int {
	e := json.NewEncoder(w)
	e.SetIndent("", "  ")
	e.SetEscapeHTML(false)
	if err := e.Encode(v); err != nil {
		fmt.Fprintln(os.Stderr, err)
		return 1
	}
	return 0
}

func healthLine(t capabilities.Tool) string {
	h := t.Health
	if h == nil {
		return "not checked"
	}
	s := h.State
	if h.Status != 0 {
		s += fmt.Sprintf(" (HTTP %d, %d ms)", h.Status, h.MS)
	}
	if t.HealthURL != "" {
		s += " " + t.HealthURL
	}
	if h.Detail != "" {
		s += " - " + h.Detail
	}
	return s
}

func printTools(w io.Writer, tools []capabilities.Tool) {
	if len(tools) == 0 {
		fmt.Fprintln(w, "Custom tools: none.")
		return
	}
	fmt.Fprintf(w, "Custom tools (%d):\n", len(tools))
	for _, t := range tools {
		state := ""
		if t.Health != nil {
			state = t.Health.State
		}
		fmt.Fprintf(w, "  %-22s %-8s %s\n", t.ID, state, capabilities.Summary(t.Name+": "+t.Note, 110))
	}
	fmt.Fprintln(w, "Details: dispatch capabilities tool ID")
}

func printTool(w io.Writer, t capabilities.Tool) {
	fmt.Fprintf(w, "%s [id %s] %s\n", t.Name, t.ID, t.Kind)
	fmt.Fprintf(w, "  health:    %s\n", healthLine(t))
	if t.Page != "" {
		fmt.Fprintf(w, "  page:      %s\n", t.Page)
	}
	if t.Folder != "" {
		fmt.Fprintf(w, "  folder:    %s\n", t.Folder)
	}
	if t.Log != "" {
		when := "no output yet"
		if !t.LogAt.IsZero() {
			when = "updated " + t.LogAt.Format("2006-01-02 15:04")
		}
		fmt.Fprintf(w, "  log:       %s (%s)\n", t.Log, when)
	}
	flags := []string{}
	if t.Autostart {
		flags = append(flags, "starts with Dispatch")
	}
	if t.KeepAlive {
		flags = append(flags, "page kept open")
	}
	if t.Stopped {
		flags = append(flags, "stopped by the user")
	}
	if len(flags) > 0 {
		fmt.Fprintf(w, "  state:     %s\n", strings.Join(flags, ", "))
	}
	if t.Note != "" {
		fmt.Fprintf(w, "  note:\n    %s\n", strings.ReplaceAll(strings.TrimSpace(t.Note), "\n", "\n    "))
	}
	if t.Kind == "service" {
		fmt.Fprintln(w, "  Dispatch runs it; this command never starts it. If it is down, tell your lead (the boss runs dispatch tool).")
	}
}

func printRoots(w io.Writer, roots []capabilities.Root) {
	fmt.Fprintln(w, "Skill folders (<folder>/<name>/SKILL.md):")
	for _, r := range roots {
		count := "missing"
		if r.Found {
			count = fmt.Sprintf("%d skills", r.Count)
		}
		fmt.Fprintf(w, "  %-17s %-10s %s\n", r.Scope, count, r.Dir)
		fmt.Fprintf(w, "  %-17s loaded by %s. %s\n", "", r.Loads, r.Note)
	}
}

// agentRoster uses the operation selected by the engine, never the newest file.
// Read only the public selection fields. The template also holds private prompts.
func agentRoster(root, global, id, query string, asJSON bool, out io.Writer) error {
	if id == "" || filepath.Base(id) != id || strings.ContainsAny(id, "/\\:") || id == "." || id == ".." {
		return fmt.Errorf("run this command from an active Dispatch operation")
	}
	var operation struct {
		Agents []struct {
			Name      string
			Stopped   bool
			AccountID string
			Template  struct {
				Provider, Model, Effort string
				Extra                   struct {
					Tools string `json:"dispatch_mcp"`
					Apps  string `json:"dispatch_apps"`
				}
			}
		}
	}
	data, err := os.ReadFile(filepath.Join(root, "operations", id+".json"))
	if err != nil {
		return err
	}
	if err = json.Unmarshal(data, &operation); err != nil {
		return err
	}
	type selection struct {
		Name, Provider, Model, Effort, Tools, Apps, Account string
		Stopped                                             bool
	}
	rows := []selection{}
	accounts := loadAccounts(global)
	for _, a := range operation.Agents {
		t := a.Template
		row := selection{a.Name, t.Provider, t.Model, t.Effort, t.Extra.Tools, t.Extra.Apps, accountName(accounts, t.Provider, a.AccountID), a.Stopped}
		if row.Model == "" {
			row.Model = "default"
		}
		if row.Tools == "" {
			row.Tools = "none"
		}
		if row.Apps == "" {
			row.Apps = "all"
		}
		if query != "" && !strings.Contains(strings.ToLower(strings.Join([]string{row.Name, row.Provider, row.Model, row.Tools}, " ")), strings.ToLower(query)) {
			continue
		}
		rows = append(rows, row)
	}
	if asJSON {
		return json.NewEncoder(out).Encode(rows)
	}
	fmt.Fprintln(out, "Configured agents (use dispatch list to check which are running):")
	for _, r := range rows {
		fmt.Fprintf(out, "%s\t%s\t%s\teffort=%s\ttools=%s\tapps=%s\t%sstopped=%t\n", r.Name, r.Provider, r.Model, r.Effort, r.Tools, r.Apps, account(r.Account), r.Stopped)
	}
	for _, p := range []string{"claude", "codex", "qoder"} {
		names := []string{}
		for _, a := range accounts {
			if a.Provider == p {
				n := fmt.Sprintf("%q (%s)", a.Label, a.ID)
				if a.Active {
					n += " in use"
				}
				names = append(names, n)
			}
		}
		if len(names) > 1 {
			fmt.Fprintf(out, "Accounts of %s: %s. dispatch spawn --account NAME puts an agent on one of them.\n", p, strings.Join(names, ", "))
		}
	}
	return nil
}

func account(name string) string {
	if name == "" {
		return ""
	}
	return "account=" + name + "\t"
}

// providerAccount is one login of a provider that can have several (~/.dispatch/accounts.json, written by the app).
type providerAccount struct {
	Provider, ID, Label string
	Active              bool
}

func loadAccounts(global string) []providerAccount {
	var l []providerAccount
	if data, err := os.ReadFile(filepath.Join(global, "accounts.json")); err == nil {
		_ = json.Unmarshal(data, &l)
	}
	return l
}

// accountName is empty when the provider has one account only: then there is nothing to tell apart.
func accountName(l []providerAccount, provider, id string) string {
	n, name := 0, ""
	for _, a := range l {
		if a.Provider == provider {
			n++
			if a.ID == id {
				name = a.Label
			}
		}
	}
	if n < 2 {
		return ""
	}
	return name
}
