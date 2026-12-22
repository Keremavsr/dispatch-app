package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/fatihacan1/dispatch-app/internal/capabilities"
)

func capWrite(t *testing.T, path, text string) {
	t.Helper()
	_ = os.MkdirAll(filepath.Dir(path), 0o755)
	if err := os.WriteFile(path, []byte(text), 0o644); err != nil {
		t.Fatal(err)
	}
}

// A home folder with ~/.dispatch (one tool answering, one down, one hidden from agents) and skills in three places.
func capFixture(t *testing.T) capabilities.Places {
	t.Helper()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { fmt.Fprint(w, "ok") }))
	t.Cleanup(srv.Close)
	down := httptest.NewServer(http.NotFoundHandler())
	downURL := down.URL
	down.Close()
	root := t.TempDir()
	home, ws := filepath.Join(root, "home"), filepath.Join(root, "ws")
	env := func(k string) string { return map[string]string{}[k] }
	p := capabilityPlaces(filepath.Join(ws, ".dispatch"), ws, home, env)
	tools := []map[string]any{
		{"id": "grab", "name": "Grab", "command": "grab.exe --api-key SECRET123", "cwd": ws, "page": srv.URL, "note": "Paste a link, get the video.", "agents": true},
		{"id": "inkling", "name": "Inkling", "command": "llama-server --key SECRET456", "note": "Local LLM. Health: GET " + downURL + "/health.", "agents": true},
		{"id": "private", "name": "Private", "command": "x", "note": "not for agents", "agents": false},
	}
	data, _ := json.Marshal(tools)
	capWrite(t, filepath.Join(p.Global, "custom-tools.json"), string(data))
	capWrite(t, filepath.Join(p.Project, "skills", "skills", "release", "SKILL.md"), "---\nname: release\ndescription: Builds the Windows installer.\n---\n")
	capWrite(t, filepath.Join(home, ".agents", "skills", "agent-reach", "SKILL.md"), "---\nname: agent-reach\ndescription: Reads video subtitles and posts.\n---\n")
	capWrite(t, filepath.Join(home, ".claude", "skills", "pdf", "SKILL.md"), "---\nname: pdf\ndescription: Works with PDF files.\n---\n")
	return p
}

func runCap(p capabilities.Places, args ...string) (int, string, string) {
	var out, errb bytes.Buffer
	code := capabilitiesMain(args, p, &out, &errb)
	return code, out.String(), errb.String()
}

func TestCapabilityPlaces(t *testing.T) {
	env := func(k string) string {
		return map[string]string{"CLAUDE_CONFIG_DIR": "C:/cc", "DISPATCH_GLOBAL_DIR": "C:/g"}[k]
	}
	p := capabilityPlaces(filepath.Join("C:/w", ".dispatch"), "C:/elsewhere", "C:/h", env)
	if p.Global != "C:/g" || p.Claude != "C:/cc" || p.Workspace != filepath.Clean("C:/w") || p.Home != "C:/h" {
		t.Fatalf("p = %+v", p)
	}
	p = capabilityPlaces("C:/bus", "C:/cwd", "C:/h", func(string) string { return "" })
	if p.Global != filepath.Join("C:/h", ".dispatch") || p.Workspace != "C:/cwd" || p.Claude != filepath.Join("C:/h", ".claude") {
		t.Fatalf("p = %+v", p)
	}
}

func TestCapabilitiesSummaryNeverShowsCommands(t *testing.T) {
	p := capFixture(t)
	code, out, errs := runCap(p)
	if code != 0 {
		t.Fatalf("code %d: %s", code, errs)
	}
	for _, s := range []string{"grab", "up", "inkling", "down", "dispatch-project", "claude-user", "1 skills"} {
		if !strings.Contains(out, s) {
			t.Errorf("summary misses %q:\n%s", s, out)
		}
	}
	for _, s := range []string{"SECRET", "private", "--api-key"} {
		if strings.Contains(out, s) {
			t.Errorf("summary leaks %q:\n%s", s, out)
		}
	}
	_, js, _ := runCap(p, "--json")
	if strings.Contains(js, "SECRET") || strings.Contains(js, "command") {
		t.Fatalf("json leaks the command:\n%s", js)
	}
	var v struct {
		Tools      []capabilities.Tool `json:"tools"`
		SkillRoots []capabilities.Root `json:"skillRoots"`
	}
	if err := json.Unmarshal([]byte(js), &v); err != nil || len(v.Tools) != 2 || len(v.SkillRoots) != 6 {
		t.Fatalf("json = %v %+v", err, v)
	}
}

func TestCapabilitiesToolsSearchAndDetail(t *testing.T) {
	p := capFixture(t)
	_, out, _ := runCap(p, "tools", "video", "--no-health")
	if !strings.Contains(out, "grab") || strings.Contains(out, "inkling") {
		t.Fatalf("search:\n%s", out)
	}
	_, out, _ = runCap(p, "tools", "nothing-like-this")
	if !strings.Contains(out, "No custom tool matches") {
		t.Fatalf("no match:\n%s", out)
	}
	code, out, _ := runCap(p, "tool", "Grab")
	if code != 0 || !strings.Contains(out, "health:    up") || !strings.Contains(out, "grab.log") || strings.Contains(out, "SECRET") {
		t.Fatalf("detail:\n%s", out)
	}
	if code, _, errs := runCap(p, "tool", "private"); code != 1 || !strings.Contains(errs, "no custom tool") {
		t.Fatalf("a tool hidden from agents must not be found: %d %s", code, errs)
	}
	_, out, _ = runCap(p, "health", "inkling", "--json")
	var h []map[string]any
	if err := json.Unmarshal([]byte(out), &h); err != nil || len(h) != 1 || h[0]["health"].(map[string]any)["state"] != "down" {
		t.Fatalf("health = %v %s", err, out)
	}
}

func TestCapabilitiesSkills(t *testing.T) {
	p := capFixture(t)
	_, out, _ := runCap(p, "skills")
	for _, s := range []string{"release", "[dispatch-project]", "agent-reach", "[shared-user]", "pdf", "[claude-user]"} {
		if !strings.Contains(out, s) {
			t.Errorf("skills misses %q:\n%s", s, out)
		}
	}
	_, out, _ = runCap(p, "skills", "video", "--limit", "5")
	if !strings.Contains(out, "agent-reach") || strings.Contains(out, "pdf") {
		t.Fatalf("search:\n%s", out)
	}
	_, out, _ = runCap(p, "skills", "--limit", "1")
	if !strings.Contains(out, "2 more") {
		t.Fatalf("limit:\n%s", out)
	}
	code, out, _ := runCap(p, "skill", "pdf")
	if code != 0 || !strings.Contains(out, "SKILL.md:") || !strings.Contains(out, "Codex") || !strings.Contains(out, "by hand") || !strings.Contains(out, "loaded by: Claude Code") {
		t.Fatalf("skill detail:\n%s", out)
	}
	if code, _, errs := runCap(p, "skill", "nope"); code != 1 || !strings.Contains(errs, "no skill") {
		t.Fatalf("missing skill: %d %s", code, errs)
	}
	_, out, _ = runCap(p, "roots")
	if !strings.Contains(out, "missing") || !strings.Contains(out, "Codex and other agents") {
		t.Fatalf("roots:\n%s", out)
	}
}

func TestCapabilitiesBadInput(t *testing.T) {
	p := capFixture(t)
	if code, _, _ := runCap(p, "--limit"); code != 2 {
		t.Fatalf("missing limit value: %d", code)
	}
	if code, _, _ := runCap(p, "--bogus"); code != 2 {
		t.Fatalf("unknown flag: %d", code)
	}
	if code, _, _ := runCap(p, "dance"); code != 2 {
		t.Fatalf("unknown command: %d", code)
	}
	if code, out, _ := runCap(p, "--help"); code != 0 || !strings.Contains(out, "usage: dispatch capabilities") {
		t.Fatalf("help: %d", code)
	}
}

func TestAgentRosterOnlyShowsSelections(t *testing.T) {
	root := t.TempDir()
	dir := filepath.Join(root, "operations")
	if err := os.MkdirAll(dir, 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "demo.json"), []byte(`{"agents":[{"name":"reviewer","template":{"provider":"codex","model":"sample","body":"PRIVATE","extra":{"dispatch_mcp":"ddgs","dispatch_apps":"none"}}},{"name":"other"}]}`), 0600); err != nil {
		t.Fatal(err)
	}
	var b strings.Builder
	if err := agentRoster(root, root, "demo", "ddgs", true, &b); err != nil {
		t.Fatal(err)
	}
	for _, k := range []string{"reviewer", "codex", "sample", "none"} {
		if !strings.Contains(b.String(), k) {
			t.Fatal(b.String())
		}
	}
	if strings.Contains(b.String(), "PRIVATE") || strings.Contains(b.String(), "other") {
		t.Fatal(b.String())
	}
	if agentRoster(root, root, "../demo", "", false, &b) == nil {
		t.Fatal("accepted invalid operation")
	}
}

func TestAgentRosterNamesAccountsOnlyWhenThereAreSeveral(t *testing.T) {
	root := t.TempDir()
	_ = os.MkdirAll(filepath.Join(root, "operations"), 0700)
	_ = os.WriteFile(filepath.Join(root, "operations", "demo.json"), []byte(`{"agents":[{"name":"a","accountId":"acc-1","template":{"provider":"claude"}},{"name":"b","accountId":"default","template":{"provider":"codex"}}]}`), 0600)
	_ = os.WriteFile(filepath.Join(root, "accounts.json"), []byte(`[{"provider":"claude","id":"default","label":"Main","active":true},{"provider":"claude","id":"acc-1","label":"Second"},{"provider":"codex","id":"default","label":"Only","active":true}]`), 0600)
	var b strings.Builder
	if err := agentRoster(root, root, "demo", "", false, &b); err != nil {
		t.Fatal(err)
	}
	if o := b.String(); !strings.Contains(o, "account=Second") || !strings.Contains(o, `"Main" (default) in use`) || strings.Contains(o, "Only") {
		t.Fatal(o)
	}
}
