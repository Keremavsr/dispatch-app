package main

import (
	"path/filepath"
	"strings"
	"testing"
)

func TestRecommend(t *testing.T) {
	root := t.TempDir()
	capWrite(t, filepath.Join(root, "operations", "trial.json"), `{"agents":[
 {"name":"main","template":{"provider":"codex","model":"gpt-6.2-sol","effort":"high","body":"PRIVATE"}},
 {"name":"screen","template":{"provider":"codex","model":"gpt-6.1-terra"}},
 {"name":"deep","template":{"provider":"codex","model":"gpt-6.3-astra","extra":{"dispatch_mcp":"ddgs"}}},
 {"name":"future","template":{"provider":"codex","model":"unknown"}},
 {"name":"off","stopped":true,"template":{"provider":"claude","model":"claude-fable-5-2"}}]}`)
	for _, tc := range []struct{ args, want string }{
		{"--task local", "No model needed"},
		{"--task code --eligible main,deep", "main codex/gpt-6.2-sol effort=high"},
		{"--task code --eligible main,deep,off --mode maximum", "deep codex"},
		{"--task code --eligible main,deep --tool ddgs", "deep codex"},
		{"--task code --eligible main,deep --tool ddgs --agent main", ""},
		{"--task code --eligible main,deep --mode maximum --agent main", "main codex"},
		{"--task review --eligible screen,main --mode economy", "screen codex"},
		{"--task review --eligible screen,main --mode economy --critical", ""},
		{"--task code --eligible main,deep --blocker logic --previous main", "deep codex"},
		{"--task code --eligible main --blocker logic --previous main", ""},
		{"--task code --blocker context", "Resolve context"},
		{"--task code --eligible future,off", ""},
		{"--task code --agent deep --eligible main", ""},
		{"--task code", ""},
	} {
		var out strings.Builder
		err := recommend(root, "trial", strings.Fields(tc.args), &out)
		if (err != nil) != (tc.want == "") || !strings.Contains(out.String(), tc.want) || strings.Contains(out.String(), "PRIVATE") {
			t.Fatal(tc.args, err, out.String())
		}
	}
}
