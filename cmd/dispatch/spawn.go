package main

import (
	"encoding/json"
	"fmt"
	"strings"
)

// spawnOptions holds the spawn flags; Set names the flags given on the command line, so an option that would do
// nothing is refused instead of being dropped without a word.
type spawnOptions struct {
	Name, Template, Prompt, Provider, Model, Effort, Tools, Apps string
	AutoApprove, Routine                                         bool
	Set                                                          map[string]bool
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
	values := []struct{ flag, value string }{{"template", o.Template}, {"provider", o.Provider}, {"model", o.Model}, {"effort", o.Effort}, {"tools", o.Tools}, {"apps", o.Apps}}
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
		inline, err := json.Marshal(map[string]any{"name": o.Name, "provider": o.Provider, "model": o.Model, "effort": o.Effort, "body": o.Prompt, "tools": o.Tools, "temporary": true, "autoApprove": o.AutoApprove, "apps": o.Apps})
		return string(inline), err
	}
	ref := strings.TrimSpace(o.Template)
	if ref == "" {
		ref = "coder"
	}
	if o.Routine {
		ref += "+routine=once"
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
