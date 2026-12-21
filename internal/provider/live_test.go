package provider

import (
	"bytes"
	"context"
	"crypto/rand"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"regexp"
	"strings"
	"testing"
	"time"
)

// Explicit opt-in only. Never print conversations, account information or session handles.
func TestLiveRoundTrip(t *testing.T) {
	name := os.Getenv("DISPATCH_LIVE_PROVIDER")
	if name == "" {
		t.Skip("select one provider after checking subscription limits")
	}
	if name == "switch" {
		dir := t.TempDir()
		codex := echoTrial(t, "codex", dir)
		claude := echoTrial(t, "claude", dir)
		codex(1)
		claude(1)
		codex(2)
		claude(2)
		return
	}
	trial := echoTrial(t, name, t.TempDir())
	trial(1)
	trial(2)
}

func echoTrial(t *testing.T, name, dir string) func(int) {
	t.Helper()
	bin, err := Binary(name)
	if err != nil {
		t.Fatal("missing client")
	}
	var id [5]byte
	if _, err = rand.Read(id[:]); err != nil {
		t.Fatal(err)
	}
	expected := fmt.Sprintf("TRIAL%X", id)
	opts := Options{Prompt: "Plain text echo test. Do not use tools or read files. Reply with only " + expected}
	var flags []string
	switch name {
	case "codex":
		opts.Model = "gpt-6.1-terra"
		flags = []string{"--skip-git-repo-check", "--ignore-user-config", "--sandbox", "read-only"}
	case "claude":
		opts.Model = "haiku"
		flags = []string{"--tools", "", "--strict-mcp-config", "--disable-slash-commands", "--permission-mode", "dontAsk"}
	case "antigravity":
		opts.Model = "gemini-4-hydrogen-low"
		flags = []string{"--disable-slash-commands", "--mode", "plan"}
	case "gemini":
		flags = []string{"--allowed-mcp-server-names", "none"}
	case "opencode":
		opts.Model = "opencode/mimo-v2.6-flash-free"
		flags = []string{"--agent", "plan"}
	case "qoder":
		flags = []string{"--tools", "", "--strict-mcp-config", "--permission-mode", "dont_ask"}
	case "copilot":
		cap := os.Getenv("DISPATCH_COPILOT_TEST_CREDITS")
		if !regexp.MustCompile("^([1-9][0-9]?|0[.][0-9]{0,2}[1-9])$").MatchString(cap) {
			t.Fatal("verify plan balance and set a positive per-turn cap before testing Copilot")
		}
		flags = []string{"--disable-builtin-mcps", "--no-auto-update", "--no-custom-instructions", "--no-ask-user", "--deny-tool", "*", "--max-ai-credits", cap}
	default:
		t.Fatal("unsupported test provider")
	}
	return func(turn int) {
		ctx, cancel := context.WithTimeout(context.Background(), 75*time.Second)
		args := Args(name, opts)
		if name == "codex" {
			args = append([]string{"exec"}, append(flags, args[1:]...)...)
		} else if name == "opencode" {
			args = append([]string{"run"}, append(flags, args[1:]...)...)
		} else {
			args = append(flags, args...)
		}
		cmd := exec.CommandContext(ctx, bin, args...)
		cmd.Dir = dir
		cmd.WaitDelay = 3 * time.Second
		for _, kv := range os.Environ() {
			key := strings.ToUpper(strings.SplitN(kv, "=", 2)[0])
			if strings.Contains(key, "API_KEY") || strings.Contains(key, "SECRET") || strings.Contains(key, "PASSWORD") || strings.Contains(key, "TOKEN") || strings.HasPrefix(key, "DISPATCH_") || strings.HasPrefix(key, "MYARMY_") || strings.HasPrefix(key, "GOOGLE_") || strings.HasPrefix(key, "CLAUDECODE") || strings.HasPrefix(key, "ANTHROPIC_") {
				continue
			}
			cmd.Env = append(cmd.Env, kv)
		}
		cmd.Env = append(cmd.Env, "NO_COLOR=1", "CI=1", "OPENCODE_DISABLE_AUTOUPDATE=true")
		var out, diag bytes.Buffer
		cmd.Stdout = &out
		cmd.Stderr = &diag
		err := cmd.Run()
		expired := ctx.Err() != nil
		cancel()
		if expired {
			t.Fatal("client timeout")
		}
		if cmd.ProcessState == nil {
			t.Fatal("client launch failed")
		}
		var reply strings.Builder
		var session string
		kinds := map[string]bool{}
		for _, line := range strings.Split(out.String(), "\n") {
			if !json.Valid([]byte(line)) {
				continue
			}
			for _, ev := range Parse(line) {
				kinds[ev.Kind] = true
				if ev.Session != "" {
					session = ev.Session
				}
				if ev.Kind == "text" {
					reply.WriteString(ev.Text)
				}
			}
		}
		ok := strings.TrimSpace(reply.String()) == expected
		t.Logf("%s turn=%d exit=%d session=%t match=%t events=%v", name, turn, cmd.ProcessState.ExitCode(), session != "", ok, kinds)
		if err != nil || !ok || kinds["tool"] {
			raw := strings.ToLower(out.String() + "\n" + diag.String())
			for _, signal := range []string{"unknown option", "invalid value", "authentication required", "credentials", "interactive mode", "not signed in", "quota exceeded", "insufficient credits", "untrusted folder", "403", "401", "429", "connection refused"} {
				if strings.Contains(raw, signal) {
					t.Log("signal:", signal)
				}
			}
			t.Fatalf("%s failed at turn %d", name, turn)
		}
		if turn == 1 {
			if !regexp.MustCompile("^[a-zA-Z0-9_-]{6,128}$").MatchString(session) {
				t.Fatal("no usable continuation id")
			}
			opts.Session = session
			opts.Prompt = "Without using tools repeat only your previous answer exactly."
		} else if session != "" && session != opts.Session {
			t.Fatal("session changed")
		}
	}
}
