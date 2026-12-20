package main

import (
	"encoding/json"
	"strings"
	"testing"
)

func set(flags ...string) map[string]bool {
	m := map[string]bool{}
	for _, f := range flags {
		m[f] = true
	}
	return m
}

func TestSpawnRefTemplateOverrides(t *testing.T) {
	ref, err := spawnRef(spawnOptions{Name: "a", Template: "coder", Provider: "codex", Model: "gpt-5", Effort: "high", Tools: "comfyui,unreal", Apps: "github", AutoApprove: true,
		Set: set("template", "provider", "model", "effort", "tools", "apps", "auto-approve")})
	if err != nil {
		t.Fatal(err)
	}
	if want := "coder+auto-approve+provider=codex+model=gpt-5+effort=high+tools=comfyui,unreal+apps=github"; ref != want {
		t.Fatalf("got %q want %q", ref, want)
	}
	if ref, _ := spawnRef(spawnOptions{Name: "a", Template: "coder", Set: set()}); ref != "coder" {
		t.Fatalf("plain template: %q", ref)
	}
}

func TestSpawnRefTemporary(t *testing.T) {
	ref, err := spawnRef(spawnOptions{Name: "tmp", Template: "coder", Prompt: "You review code.", Provider: "claude", Model: "opus", Tools: "unreal", Apps: "none", Set: set("prompt", "provider", "model", "tools", "apps")})
	if err != nil {
		t.Fatal(err)
	}
	var inline map[string]any
	if err := json.Unmarshal([]byte(ref), &inline); err != nil {
		t.Fatalf("temporary ref is not JSON: %q", ref)
	}
	if inline["body"] != "You review code." || inline["provider"] != "claude" || inline["model"] != "opus" || inline["tools"] != "unreal" || inline["apps"] != "none" || inline["temporary"] != true {
		t.Fatalf("inline: %v", inline)
	}
}

func TestSpawnRefRefusesSilentDrops(t *testing.T) {
	for name, o := range map[string]spawnOptions{
		"template with prompt":  {Template: "coder", Prompt: "role", Set: set("template", "prompt")},
		"empty prompt":          {Template: "coder", Prompt: "  ", Set: set("prompt")},
		"empty model":           {Template: "coder", Set: set("model")},
		"plus in model":         {Template: "coder", Model: "a+b", Set: set("model")},
		"line break in tools":   {Template: "coder", Tools: "a\nb", Set: set("tools")},
		"plus in template name": {Template: "coder+auto-approve", Set: set("template")},
	} {
		if _, err := spawnRef(o); err == nil {
			t.Errorf("%s: no error", name)
		} else if strings.TrimSpace(err.Error()) == "" {
			t.Errorf("%s: empty error", name)
		}
	}
}

func TestRoutineRef(t *testing.T) {
	ref, err := spawnRef(spawnOptions{Template: "built-in:analysis", Routine: true})
	if err != nil || ref != "built-in:analysis+routine=once" {
		t.Fatal(ref, err)
	}
	if _, err = spawnRef(spawnOptions{Prompt: "temporary", Set: set("prompt"), Routine: true}); err == nil {
		t.Fatal("expected saved template")
	}
}
