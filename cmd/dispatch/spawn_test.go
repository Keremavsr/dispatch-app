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
	ref, err := spawnRef(spawnOptions{Template: "project:reviewer", Routine: true})
	if err != nil || ref != "project:reviewer+routine=once" {
		t.Fatal(ref, err)
	}
	if _, err = spawnRef(spawnOptions{Prompt: "temporary", Set: set("prompt"), Routine: true}); err == nil {
		t.Fatal("expected saved template")
	}
}

func TestWorkerClassification(t *testing.T) {
	o := spawnOptions{Template: "coder", Level: 4, Kind: "ops", Set: map[string]bool{"level": true, "kind": true}}
	if ref, err := spawnRef(o); err != nil || ref != "coder+level=4+kind=ops" {
		t.Fatal(ref, err)
	}
	o.Prompt = "test"
	o.Set["prompt"] = true
	if ref, err := spawnRef(o); err != nil || !strings.Contains(ref, `"level":4`) || !strings.Contains(ref, `"kind":"ops"`) {
		t.Fatal(ref, err)
	}
	o.Level = 5
	if _, err := spawnRef(o); err == nil {
		t.Fatal("invalid level")
	}
	o.Level = 2
	o.Kind = "bogus"
	if _, err := spawnRef(o); err == nil {
		t.Fatal("invalid kind")
	}
}

func TestSpawnRefAccount(t *testing.T) {
	ref, err := spawnRef(spawnOptions{Name: "a", Template: "coder", Account: "second one", Set: set("account")})
	if err != nil || ref != "coder+account=second one" {
		t.Fatalf("%q %v", ref, err)
	}
	ref, err = spawnRef(spawnOptions{Name: "a", Prompt: "role", Account: "second", Set: set("prompt", "account")})
	if err != nil || !strings.Contains(ref, `"account":"second"`) {
		t.Fatalf("%q %v", ref, err)
	}
}
