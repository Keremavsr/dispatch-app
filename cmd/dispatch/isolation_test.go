package main

import (
	"encoding/json"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

func TestIsolatedAttempts(t *testing.T) {
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git unavailable")
	}
	dir := t.TempDir()
	repo := filepath.Join(dir, "source repo")
	board := filepath.Join(dir, "tasks.json")
	if err := os.Mkdir(repo, 0700); err != nil {
		t.Fatal(err)
	}
	write := func(path, text string) {
		t.Helper()
		if err := os.WriteFile(path, []byte(text), 0600); err != nil {
			t.Fatal(err)
		}
	}
	read := func(path string) string {
		t.Helper()
		b, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		return string(b)
	}
	source := filepath.Join(repo, "demo.txt")
	write(source, "base")
	write(filepath.Join(repo, "outside.txt"), "untouched")
	for _, args := range [][]string{{"init", "-q"}, {"add", "demo.txt", "outside.txt"}, {"-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "-c", "commit.gpgSign=false", "commit", "-qm", "fixture"}} {
		cmd := exec.Command("git", args...)
		cmd.Dir = repo
		if output, err := cmd.CombinedOutput(); err != nil {
			t.Fatal(err, string(output))
		}
	}
	c := taskCard{ID: "task0001", Lead: "boss", Agent: "worker", Status: "working"}
	save := func() { b, _ := json.Marshal([]taskCard{c}); write(board, string(b)) }
	save()
	opt := taskOptions{Caller: "worker", ID: c.ID}
	var out strings.Builder
	run := func(action string) string {
		t.Helper()
		out.Reset()
		if err := workspaceAction(board, repo, opt, action, &out); err != nil {
			t.Fatal(err)
		}
		return out.String()
	}
	attempts := func() []string {
		var v workspaceRecord
		if err := json.Unmarshal([]byte(read(filepath.Join(dir, "task-workspaces", filepath.Base(reviewFile(board, c))))), &v); err != nil {
			t.Fatal(err)
		}
		return v.Attempts
	}
	write(source, "local edit")
	if err := workspaceAction(board, repo, opt, "turn", &out); err == nil {
		t.Fatal("unclaimed turn")
	}
	if listed, err := gitLine(repo, "worktree", "list", "--porcelain"); err != nil || strings.Count(listed, "worktree ") != 1 {
		t.Fatal(listed, err)
	}
	if workspaceAction(board, repo, taskOptions{ID: c.ID, Caller: "other"}, "start", io.Discard) == nil {
		t.Fatal("foreign task")
	}
	run("start")
	run("start")
	if !strings.HasPrefix(attempts()[0], filepath.Join(dir, "task-workspaces")+string(filepath.Separator)) {
		t.Fatal(attempts())
	}
	if len(attempts()) != 1 {
		t.Fatal("duplicate")
	}
	first := filepath.Join(attempts()[0], "demo.txt")
	if read(first) != "base" {
		t.Fatal("dirty work leaked")
	}
	write(first, "attempt one")
	write(source, "concurrent change")
	write(filepath.Join(attempts()[0], "untracked.txt"), "private")
	if got := run("diff"); !strings.Contains(got, "+attempt one") || strings.Contains(got, "concurrent") || strings.Contains(got, "private") {
		t.Fatal(got)
	}
	if !strings.Contains(run("status"), "untracked.txt") {
		t.Fatal("untracked path missing")
	}
	run("reset")
	if read(first) != "attempt one" || read(source) != "concurrent change" || read(filepath.Join(attempts()[1], "demo.txt")) != "base" || run("diff") != "" {
		t.Fatal("unsafe reset")
	}
	other := taskCard{ID: "new-turn", Lead: "boss", Agent: "worker", Status: "working"}
	data, _ := json.Marshal([]taskCard{other})
	write(board, string(data))
	old := opt
	opt.ID = other.ID
	for _, p := range []string{source, filepath.Join(repo, "extra.txt"), filepath.Join(repo, "missing.txt")} {
		if err := taskFiles(board, opt, p, false, io.Discard); err != nil {
			t.Fatal(err)
		}
	}
	write(filepath.Join(repo, "extra.txt"), "untracked base")
	run("turn")
	var record workspaceRecord
	if err := json.Unmarshal([]byte(read(filepath.Join(dir, "task-workspaces", filepath.Base(reviewFile(board, other))))), &record); err != nil {
		t.Fatal(err)
	}
	p := record.Attempts[0]
	if got := run("diff"); got != "" {
		t.Fatal(got)
	}
	late := filepath.Join(p, "geç.txt")
	write(late, "outside")
	write(filepath.Join(p, "outside.txt"), "not claimed")
	if err := taskFiles(board, opt, late, false, io.Discard); err != nil {
		t.Fatal(err)
	}
	if mapped, err := repoClaim(board, late); err != nil || !samePath(mapped, filepath.Join(repo, "geç.txt")) {
		t.Fatal(mapped, err)
	}
	if !strings.Contains(read(filepath.Join(dir, "task-files.json")), "geç.txt") {
		t.Fatal("late claim missing")
	}
	for _, action := range []string{"status", "diff"} {
		if got := run(action); !strings.Contains(got, "Warning:") || !strings.Contains(got, "geç.txt") || !strings.Contains(got, "outside.txt") || strings.Contains(got, "+not claimed") || strings.Contains(got, "+outside") {
			t.Fatal(got)
		}
	}
	write(source, "simultaneous main edit")
	write(filepath.Join(p, "extra.txt"), "untracked change")
	write(filepath.Join(p, "missing.txt"), "created by worker")
	write(filepath.Join(p, "demo.txt"), "tracked change")
	if got := run("diff"); !strings.Contains(got, "-concurrent change") || !strings.Contains(got, "-untracked base") || !strings.Contains(got, "+created by worker") || strings.Contains(got, "simultaneous") {
		t.Fatal(got)
	}
	run("reset")
	if run("diff") != "" || read(source) != "simultaneous main edit" {
		t.Fatal("reset lost baseline")
	}
	run("remove")
	if _, err := os.Stat(p); !os.IsNotExist(err) {
		t.Fatal("turn not removed")
	}
	opt = old
	c.Status = "done"
	save()
	if workspaceAction(board, repo, opt, "reset", io.Discard) == nil {
		t.Fatal("reset closed task")
	}
	run("status")
	if !strings.Contains(run("cleanup"), "Retained") {
		t.Fatal("discarded dirty attempt")
	}
	run("remove")
	c.Status = "working"
	save()
	run("start")
	clean := attempts()[0]
	c.Status = "done"
	save()
	run("cleanup")
	if _, err := os.Stat(clean); !os.IsNotExist(err) {
		t.Fatal("clean checkout not removed")
	}
	if listed, err := gitLine(repo, "worktree", "list", "--porcelain"); err != nil || strings.Count(listed, "worktree ") != 1 {
		t.Fatal(listed, err)
	}
}
