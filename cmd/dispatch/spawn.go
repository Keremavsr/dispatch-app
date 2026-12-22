package main

import (
	"encoding/json"
	"fmt"
	"strings"
)

// spawnOptions holds the spawn flags; Set names the flags given on the command line, so an option that would do
// nothing is refused instead of being dropped without a word.
type spawnOptions struct {
	Name, Template, Prompt, Provider, Model, Effort, Tools, Apps, Account string
	Level                                                                 int
	Kind                                                                  string
	AutoApprove, Routine                                                  bool
	Set                                                                   map[string]bool
}

// spawnRef builds the second line of the spawn message the app reads.
//
// With --prompt it is a JSON object for a temporary agent. Otherwise it is a saved template name followed by
// per-agent overrides, each "+key" or "+key=value":
//
//	coder+auto-approve+apps=github,figma+effort=high+provider=codex+model=gpt-5+tools=comfyui,unreal
//
// Values never hold "+" or a line break, so the app splits on "+" and takes the text after the first "=".
func spawnRef(o spawnOptions) (string, error) {
	if o.Set["level"] && (o.Level < 1 || o.Level > 4) {
		return "", fmt.Errorf("--level must be 1 to 4")
	}
	if o.Set["kind"] {
		switch o.Kind {
		case "code", "analysis", "research", "writing", "ops", "visual":
		default:
			return "", fmt.Errorf("--kind must be code, analysis, research, writing, ops or visual")
		}
	}
	values := []struct{ flag, value string }{{"template", o.Template}, {"provider", o.Provider}, {"model", o.Model}, {"effort", o.Effort}, {"tools", o.Tools}, {"apps", o.Apps}, {"account", o.Account}}
	for _, v := range append(values, struct{ flag, value string }{"prompt", o.Prompt}) {
		if o.Set[v.flag] && strings.TrimSpace(v.value) == "" {
			return "", fmt.Errorf("--%s is empty; leave the flag out to use the default", v.flag)
		}
	}
	for _, v := range values {
		if strings.ContainsAny(v.value, "+\r\n") {
			return "", fmt.Errorf("--%s %q: a value cannot hold \"+\" or a line break", v.flag, v.value)
		}
	}
	if o.Routine && o.Set["prompt"] {
		return "", fmt.Errorf("--routine requires a saved template")
	}
	if o.Set["prompt"] {
		if o.Set["template"] {
			return "", fmt.Errorf("--template and --prompt do not go together: --prompt makes a temporary agent from that role, --template starts a saved one. Leave one out")
		}
		payload := map[string]any{"name": o.Name, "provider": o.Provider, "model": o.Model, "effort": o.Effort, "body": o.Prompt, "tools": o.Tools, "temporary": true, "autoApprove": o.AutoApprove, "apps": o.Apps, "account": o.Account}
		if o.Set["level"] {
			payload["level"] = o.Level
		}
		if o.Set["kind"] {
			payload["kind"] = o.Kind
		}
		inline, err := json.Marshal(payload)
		return string(inline), err
	}
	ref := strings.TrimSpace(o.Template)
	if ref == "" {
		ref = "coder"
	}
	if o.Routine {
		ref += "+routine=once"
	}
	if o.Set["level"] {
		ref += fmt.Sprintf("+level=%d", o.Level)
	}
	if o.Set["kind"] {
		ref += "+kind=" + o.Kind
	}
	if o.AutoApprove {
		ref += "+auto-approve"
	}
	for _, v := range values[1:] {
		if v.value != "" {
			ref += "+" + v.flag + "=" + strings.TrimSpace(v.value)
		}
	}
	return ref, nil
}
