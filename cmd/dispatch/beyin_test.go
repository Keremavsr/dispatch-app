package main

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// A fake Dispatch global folder with vault mode on, a vault with general and project notes, and a mapped workspace.
func beyinFixture(t *testing.T, enabled bool) (global, vault, workspace string, env func(string) string) {
	t.Helper()
	root := t.TempDir()
	global, vault, workspace = filepath.Join(root, "global"), filepath.Join(root, "Beyin"), filepath.Join(root, "ws")
	for _, f := range []string{"Ana/Core.md", "Ana/Kurallar.md", "projeler/demo/Core.md", "projeler/demo/Threads.md"} {
		p := filepath.Join(vault, filepath.FromSlash(f))
		_ = os.MkdirAll(filepath.Dir(p), 0o755)
		_ = os.WriteFile(p, []byte("# x\n"), 0o644)
	}
	_ = os.MkdirAll(filepath.Join(workspace, ".dispatch"), 0o755)
	_ = os.WriteFile(filepath.Join(workspace, ".dispatch", "memory-project.json"), []byte(`{"vaultProject":"demo"}`), 0o644)
	_ = os.MkdirAll(filepath.Join(workspace, "src", "deep"), 0o755)
	_ = os.MkdirAll(global, 0o755)
	settings, _ := json.Marshal(map[string]any{"vaultEnabled": enabled, "vaultPath": vault})
	_ = os.WriteFile(filepath.Join(global, "memory-global.json"), settings, 0o644)
	vars := map[string]string{"DISPATCH_GLOBAL_DIR": global}
	env = func(k string) string { return vars[k] }
	return
}

func TestBeyinAddQueuesAndShowsTheAppAnswer(t *testing.T) {
	global, _, ws, env := beyinFixture(t, true)
	inbox := filepath.Join(global, "vault-inbox")
	// the app: answers the first request it sees
	done := make(chan struct{})
	go func() {
		defer close(done)
		for i := 0; i < 100; i++ {
			names, _ := filepath.Glob(filepath.Join(inbox, "*.json"))
			for _, n := range names {
				if strings.HasSuffix(n, ".result.json") {
					continue
				}
				var req map[string]any
				data, _ := os.ReadFile(n)
				if json.Unmarshal(data, &req) != nil {
					continue
				}
				if req["kind"] != "capture" || req["text"] != "Mac için sertifika işini sor" || req["project"] != "demo" || req["source"] != "cli" {
					t.Errorf("unexpected request %v", req)
				}
				_ = os.Remove(n)
				_ = os.WriteFile(filepath.Join(inbox, req["id"].(string)+".result.json"), []byte(`{"ok":true,"path":"daily/2026-12-12.md"}`), 0o644)
				return
			}
			time.Sleep(20 * time.Millisecond)
		}
	}()
	var out, errb bytes.Buffer
	code := beyinMain([]string{"ekle", "Mac", "için", "sertifika", "işini", "sor"}, nil, true, &out, &errb, env, filepath.Join(ws, "src", "deep"), 3*time.Second)
	<-done
	if code != 0 || !strings.Contains(out.String(), "daily/2026-12-12.md") {
		t.Fatalf("code %d out %q err %q", code, out.String(), errb.String())
	}
}

func TestBeyinAddWithoutAppStaysQueued(t *testing.T) {
	global, _, _, env := beyinFixture(t, true)
	var out, errb bytes.Buffer
	if code := beyinMain([]string{"ekle", "--proje", "başka", "bir not"}, nil, true, &out, &errb, env, t.TempDir(), 200*time.Millisecond); code != 0 {
		t.Fatalf("code %d: %s", code, errb.String())
	}
	if !strings.Contains(out.String(), "Queued") {
		t.Fatalf("out %q", out.String())
	}
	names, _ := filepath.Glob(filepath.Join(global, "vault-inbox", "*.json"))
	if len(names) != 1 {
		t.Fatalf("want one queued request, got %v", names)
	}
	data, _ := os.ReadFile(names[0])
	if !strings.Contains(string(data), `"project": "başka"`) || !strings.Contains(string(data), `"text": "bir not"`) {
		t.Fatalf("request %s", data)
	}
	if tmp, _ := filepath.Glob(filepath.Join(global, "vault-inbox", ".*.tmp")); len(tmp) != 0 {
		t.Fatalf("temp files left: %v", tmp)
	}
}

func TestBeyinAddRefusesWhenVaultModeIsOff(t *testing.T) {
	global, _, _, env := beyinFixture(t, false)
	var out, errb bytes.Buffer
	if code := beyinMain([]string{"ekle", "not"}, nil, true, &out, &errb, env, t.TempDir(), time.Second); code != 1 || !strings.Contains(errb.String(), "Vault mode is off") {
		t.Fatalf("code %d err %q", code, errb.String())
	}
	if _, err := os.Stat(filepath.Join(global, "vault-inbox")); err == nil {
		t.Fatal("nothing should be queued")
	}
}

func TestBeyinHookSessionStart(t *testing.T) {
	_, vault, ws, env := beyinFixture(t, true)
	var out, errb bytes.Buffer
	in := strings.NewReader(`{"session_id":"s1","cwd":` + strconvQuote(filepath.Join(ws, "src")) + `,"hook_event_name":"SessionStart"}`)
	if code := beyinMain([]string{"hook", "session-start", "--client", "claude"}, in, false, &out, &errb, env, "", time.Second); code != 0 {
		t.Fatalf("code %d", code)
	}
	var got struct {
		HookSpecificOutput struct {
			HookEventName     string `json:"hookEventName"`
			AdditionalContext string `json:"additionalContext"`
		} `json:"hookSpecificOutput"`
	}
	if err := json.Unmarshal(out.Bytes(), &got); err != nil {
		t.Fatalf("not JSON: %q", out.String())
	}
	c := got.HookSpecificOutput.AdditionalContext
	for _, want := range []string{filepath.Join(vault, "Ana", "Core.md"), filepath.Join(vault, "projeler", "demo", "Threads.md"), `vault project "demo"`, `--proje "demo"`} {
		if !strings.Contains(c, want) {
			t.Fatalf("context misses %q:\n%s", want, c)
		}
	}
	if strings.Contains(c, filepath.Join("projeler", "demo", "Kurallar.md")) {
		t.Fatal("a note that does not exist is not listed")
	}
}

func TestBeyinHookStopQueuesOneTracePerSession(t *testing.T) {
	global, _, ws, env := beyinFixture(t, true)
	for i := 0; i < 3; i++ {
		in := strings.NewReader(`{"session_id":"abc","transcript_path":"/tmp/t.jsonl","cwd":` + strconvQuote(ws) + `}`)
		var out bytes.Buffer
		if code := beyinMain([]string{"hook", "stop", "--client", "codex"}, in, false, &out, &out, env, "", time.Second); code != 0 || out.Len() != 0 {
			t.Fatalf("code %d out %q", code, out.String())
		}
	}
	names, _ := filepath.Glob(filepath.Join(global, "vault-inbox", "trace-codex-*.json"))
	if len(names) != 1 {
		t.Fatalf("want one trace request, got %v", names)
	}
	data, _ := os.ReadFile(names[0])
	if !strings.Contains(string(data), `"project": "demo"`) || !strings.Contains(string(data), `"kind": "trace"`) {
		t.Fatalf("request %s", data)
	}
}

func TestBeyinHookIsSilentInsideDispatchAndForSDKRuns(t *testing.T) {
	global, _, ws, base := beyinFixture(t, true)
	for _, extra := range []map[string]string{{"DISPATCH_AGENT": "boss"}, {"CLAUDE_CODE_ENTRYPOINT": "sdk-cli"}} {
		env := func(k string) string {
			if v, ok := extra[k]; ok {
				return v
			}
			return base(k)
		}
		var out bytes.Buffer
		in := strings.NewReader(`{"session_id":"x","transcript_path":"/tmp/t.jsonl","cwd":` + strconvQuote(ws) + `}`)
		if code := beyinMain([]string{"hook", "stop"}, in, false, &out, &out, env, "", time.Second); code != 0 || out.Len() != 0 {
			t.Fatalf("code %d out %q", code, out.String())
		}
		if extra["DISPATCH_AGENT"] != "" {
			var o bytes.Buffer
			_ = beyinMain([]string{"hook", "session-start"}, strings.NewReader("{}"), false, &o, &o, env, ws, time.Second)
			if o.Len() != 0 {
				t.Fatalf("session-start inside Dispatch printed %q", o.String())
			}
		}
	}
	if names, _ := filepath.Glob(filepath.Join(global, "vault-inbox", "*.json")); len(names) != 0 {
		t.Fatalf("nothing should be queued: %v", names)
	}
	// vault mode off: silent, exit 0
	_, _, _, off := beyinFixture(t, false)
	var o bytes.Buffer
	if code := beyinMain([]string{"hook", "session-start"}, strings.NewReader("{}"), false, &o, &o, off, ws, time.Second); code != 0 || o.Len() != 0 {
		t.Fatalf("vault off: code %d out %q", code, o.String())
	}
}

func TestVaultProjectInsideTheVault(t *testing.T) {
	_, vault, _, _ := beyinFixture(t, true)
	if p := vaultProjectFor(filepath.Join(vault, "projeler", "demo"), vaultSettings{VaultPath: vault}); p != "demo" {
		t.Fatalf("got %q", p)
	}
	if p := vaultProjectFor(filepath.Join(vault, "Ana"), vaultSettings{VaultPath: vault}); p != "" {
		t.Fatalf("got %q", p)
	}
}

func strconvQuote(s string) string { b, _ := json.Marshal(s); return string(b) }
