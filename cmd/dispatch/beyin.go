package main

// dispatch beyin: the vault (Dispatch's Markdown memory) from the command line and from hooks.
//
//	dispatch beyin ekle "<note>" [--proje <name>] [--file <path>|-] [--no-wait]
//	dispatch beyin hook session-start|stop|session-end [--client claude|codex]
//
// Adapted from avenoxai/avenoxbeyin (MIT; see desktop/THIRD_PARTY_LICENSES.md): the ideas of its quick capture
// ("yakala") and its global hook bridge. No code taken. This command never writes into the vault itself: it drops
// a JSON request into <global>/vault-inbox/ and the Dispatch app applies it with the vault's lock, secret filter and
// atomic writes (desktop/electron/vault-capture.cjs). "ekle" waits a few seconds for the app's answer; when the app
// is not running the note stays queued. Hooks never fail a session: every problem exits 0 without output.

import (
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"time"
)

type vaultSettings struct {
	VaultEnabled      bool   `json:"vaultEnabled"`
	VaultPath         string `json:"vaultPath"`
	VaultCompanionDir string `json:"vaultCompanionDir"`
}

// The app's global folder: ~/.dispatch (DISPATCH_GLOBAL_DIR overrides it; DISPATCH_HOME is a project's bus folder for this CLI).
func beyinGlobalDir(env func(string) string) string {
	if d := env("DISPATCH_GLOBAL_DIR"); d != "" {
		return d
	}
	home, err := os.UserHomeDir()
	if err != nil {
		return ""
	}
	return filepath.Join(home, ".dispatch")
}

func readVaultSettings(global string) (vaultSettings, bool) {
	var s vaultSettings
	data, err := os.ReadFile(filepath.Join(global, "memory-global.json"))
	if err != nil || json.Unmarshal(data, &s) != nil || !s.VaultEnabled || s.VaultPath == "" {
		return s, false
	}
	if st, err := os.Stat(s.VaultPath); err != nil || !st.IsDir() {
		return s, false
	}
	if s.VaultCompanionDir == "" {
		s.VaultCompanionDir = "Ana"
	}
	return s, true
}

// The vault project of a folder: the nearest <dir>/.dispatch/memory-project.json with vaultProject, or the
// project folder itself when the folder is inside <vault>/projeler/<name>.
func vaultProjectFor(cwd string, s vaultSettings) string {
	if cwd == "" {
		return ""
	}
	dir := filepath.Clean(cwd)
	for {
		var p struct {
			VaultProject string `json:"vaultProject"`
		}
		if data, err := os.ReadFile(filepath.Join(dir, ".dispatch", "memory-project.json")); err == nil && json.Unmarshal(data, &p) == nil && strings.TrimSpace(p.VaultProject) != "" {
			return strings.TrimSpace(p.VaultProject)
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			break
		}
		dir = parent
	}
	if s.VaultPath != "" {
		if rel, err := filepath.Rel(filepath.Join(s.VaultPath, "projeler"), cwd); err == nil && rel != "." && !strings.HasPrefix(rel, "..") && !filepath.IsAbs(rel) {
			return strings.Split(filepath.ToSlash(rel), "/")[0]
		}
	}
	return ""
}

func randomID() string {
	var b [5]byte
	_, _ = rand.Read(b[:])
	return fmt.Sprintf("%s-%s", strings.ToLower(fmt.Sprintf("%x", time.Now().UnixMilli())), hex.EncodeToString(b[:]))
}

// Writes a request into the inbox: a temp file renamed into place, so the app never reads half a request.
func writeRequest(global, name string, req map[string]any) error {
	dir := filepath.Join(global, "vault-inbox")
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return err
	}
	data, err := json.MarshalIndent(req, "", "  ")
	if err != nil {
		return err
	}
	tmp := filepath.Join(dir, "."+name+"."+randomID()+".tmp")
	if err := os.WriteFile(tmp, data, 0o600); err != nil {
		return err
	}
	if err := os.Rename(tmp, filepath.Join(dir, name)); err != nil {
		_ = os.Remove(tmp)
		return err
	}
	return nil
}

func beyinMain(args []string, stdin io.Reader, stdinTerminal bool, stdout, stderr io.Writer, env func(string) string, cwd string, wait time.Duration) int {
	usage := "usage: dispatch beyin ekle \"<note>\" [--proje <name>] [--file <path>|-] [--no-wait]\n       dispatch beyin hook session-start|stop|session-end [--client claude|codex]"
	if len(args) == 0 {
		fmt.Fprintln(stderr, usage)
		return 2
	}
	switch args[0] {
	case "ekle", "add":
		return beyinAdd(args[1:], stdin, stdout, stderr, env, cwd, wait)
	case "hook":
		return beyinHook(args[1:], stdin, stdinTerminal, stdout, env, cwd)
	case "--help", "-h", "help":
		fmt.Fprintln(stdout, usage)
		return 0
	}
	fmt.Fprintln(stderr, usage)
	return 2
}

func beyinAdd(args []string, stdin io.Reader, stdout, stderr io.Writer, env func(string) string, cwd string, wait time.Duration) int {
	var words []string
	project, file, projectSet, noWait := "", "", false, false
	for i := 0; i < len(args); i++ {
		switch a := args[i]; a {
		case "--proje", "--project", "-p":
			if i+1 >= len(args) {
				fmt.Fprintln(stderr, a+" needs a project name")
				return 2
			}
			project, projectSet = args[i+1], true
			i++
		case "--file", "-f":
			if i+1 >= len(args) {
				fmt.Fprintln(stderr, a+" needs a path (or - for standard input)")
				return 2
			}
			file = args[i+1]
			i++
		case "--no-wait":
			noWait = true
		default:
			words = append(words, a)
		}
	}
	text := strings.TrimSpace(strings.Join(words, " "))
	if file != "" {
		var data []byte
		var err error
		if file == "-" {
			data, err = io.ReadAll(io.LimitReader(stdin, 1<<20))
		} else {
			data, err = os.ReadFile(file)
		}
		if err != nil {
			fmt.Fprintln(stderr, err)
			return 1
		}
		text = strings.TrimSpace(strings.ReplaceAll(strings.TrimPrefix(string(data), "\xEF\xBB\xBF"), "\r\n", "\n"))
	}
	if text == "" {
		fmt.Fprintln(stderr, "The note is empty. Usage: dispatch beyin ekle \"<note>\" [--proje <name>]")
		return 2
	}
	global := beyinGlobalDir(env)
	s, ok := readVaultSettings(global)
	if !ok {
		fmt.Fprintln(stderr, "Vault mode is off in Dispatch (Settings > Memory), so there is nowhere to put the note.")
		return 1
	}
	if !projectSet {
		project = vaultProjectFor(cwd, s)
	}
	id := randomID()
	req := map[string]any{"id": id, "kind": "capture", "text": text, "project": project, "source": "cli", "at": time.Now().Format(time.RFC3339), "cwd": cwd, "wait": !noWait}
	if err := writeRequest(global, id+".json", req); err != nil {
		fmt.Fprintln(stderr, err)
		return 1
	}
	if noWait {
		fmt.Fprintln(stdout, "Queued for the vault.")
		return 0
	}
	result := filepath.Join(global, "vault-inbox", id+".result.json")
	for deadline := time.Now().Add(wait); time.Now().Before(deadline); time.Sleep(100 * time.Millisecond) {
		data, err := os.ReadFile(result)
		if err != nil {
			continue
		}
		_ = os.Remove(result)
		var r struct {
			OK    bool   `json:"ok"`
			Path  string `json:"path"`
			Error string `json:"error"`
		}
		if json.Unmarshal(data, &r) != nil {
			continue
		}
		if !r.OK {
			fmt.Fprintln(stderr, "Not saved: "+r.Error)
			return 1
		}
		fmt.Fprintln(stdout, "Saved to the vault: "+r.Path)
		return 0
	}
	fmt.Fprintln(stdout, "Queued: Dispatch writes it into the vault when the app runs.")
	return 0
}

type hookInput struct {
	SessionID      string `json:"session_id"`
	TranscriptPath string `json:"transcript_path"`
	Cwd            string `json:"cwd"`
	HookEventName  string `json:"hook_event_name"`
}

// Hooks for Claude Code and Codex sessions opened outside Dispatch. Sessions Dispatch starts (DISPATCH_AGENT set)
// already get the vault from the app, so they are skipped; so are non-interactive Claude runs (SDK, -p).
func beyinHook(args []string, stdin io.Reader, stdinTerminal bool, stdout io.Writer, env func(string) string, cwd string) int {
	if len(args) == 0 {
		return 0
	}
	event, client := args[0], "claude"
	for i := 1; i+1 < len(args); i++ {
		if args[i] == "--client" {
			client = args[i+1]
		}
	}
	if client != "claude" && client != "codex" {
		client = "claude"
	}
	if env("DISPATCH_AGENT") != "" || env("MYARMY_AGENT") != "" {
		return 0
	}
	var in hookInput
	if !stdinTerminal && stdin != nil {
		data, _ := io.ReadAll(io.LimitReader(stdin, 4<<20))
		_ = json.Unmarshal([]byte(strings.TrimPrefix(string(data), "\xEF\xBB\xBF")), &in)
	}
	if in.Cwd == "" {
		in.Cwd = cwd
	}
	global := beyinGlobalDir(env)
	s, ok := readVaultSettings(global)
	if !ok {
		return 0
	}
	project := vaultProjectFor(in.Cwd, s)
	switch event {
	case "session-start":
		out, _ := json.Marshal(map[string]any{"hookSpecificOutput": map[string]any{"hookEventName": "SessionStart", "additionalContext": sessionContext(s, project, env)}})
		fmt.Fprintln(stdout, string(out))
	case "stop", "session-end":
		if strings.HasPrefix(env("CLAUDE_CODE_ENTRYPOINT"), "sdk") || in.SessionID == "" || in.TranscriptPath == "" {
			return 0
		}
		sum := sha256.Sum256([]byte(in.SessionID))
		name := "trace-" + client + "-" + hex.EncodeToString(sum[:8]) + ".json"
		_ = writeRequest(global, name, map[string]any{"id": strings.TrimSuffix(name, ".json"), "kind": "trace", "client": client, "session": in.SessionID, "transcript": in.TranscriptPath, "cwd": in.Cwd, "project": project, "event": event, "at": time.Now().Format(time.RFC3339)})
	}
	return 0
}

// What a session opened outside Dispatch is told at its start: where the vault is, which notes to read, how to
// leave a note. Only paths, never note contents.
func sessionContext(s vaultSettings, project string, env func(string) string) string {
	var files []string
	add := func(dir string, names ...string) {
		for _, n := range names {
			p := filepath.Join(s.VaultPath, dir, n)
			if st, err := os.Stat(p); err == nil && !st.IsDir() {
				files = append(files, p)
			}
		}
	}
	add(s.VaultCompanionDir, "Core.md", "Kurallar.md", "Last-Session.md", "Threads.md")
	if project != "" {
		add(filepath.Join("projeler", project), "Core.md", "Kurallar.md", "Last-Session.md", "Threads.md")
	}
	bin, err := os.Executable()
	if err != nil {
		bin = "dispatch"
	}
	var b strings.Builder
	fmt.Fprintf(&b, "Dispatch vault (the user's memory across projects, Markdown): %s\n", s.VaultPath)
	if len(files) > 0 {
		b.WriteString("Read these at the start, in this order (for Last-Session only the top card, for Threads only the active part):\n")
		for _, f := range files {
			fmt.Fprintf(&b, "- %s\n", f)
		}
	}
	if project != "" {
		fmt.Fprintf(&b, "This folder is the vault project \"%s\" (projeler/%s). Search the vault with your file tools when you need older decisions.\n", project, project)
	} else {
		b.WriteString("This folder is not mapped to a vault project; use only the general notes above unless the user names a project.\n")
	}
	proj := ""
	if project != "" {
		proj = " --proje \"" + project + "\""
	}
	fmt.Fprintf(&b, "To leave a short note for the user to sort later: \"%s\" beyin ekle \"<note>\"%s\n", filepath.ToSlash(bin), proj)
	b.WriteString("Never write passwords, tokens or keys into the vault.")
	return b.String()
}
