package main

import (
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

func TestClaims(t *testing.T) {
	dir := t.TempDir()
	board := filepath.Join(dir, "tasks.json")
	set := func(status string) {
		if err := os.WriteFile(board, []byte(`[{"id":"one","lead":"boss","agent":"a","status":"`+status+`"},{"id":"two","lead":"boss","agent":"b","status":"working"}]`), 0600); err != nil {
			t.Fatal(err)
		}
	}
	set("working")
	var out strings.Builder
	file := filepath.Join(dir, "source.txt")
	run := func(id, name, p string) error {
		return taskFiles(board, taskOptions{ID: id, Caller: name}, p, p == "", &out)
	}
	if run("one", "b", file) == nil || run("one", "a", file) != nil || run("two", "boss", file) == nil {
		t.Fatal("ownership")
	}
	if err := os.WriteFile(file, []byte("example"), 0600); err != nil {
		t.Fatal(err)
	}
	if run("one", "boss", file) != nil || run("one", "a", "") != nil || !strings.Contains(out.String(), "created") {
		t.Fatal(out.String())
	}
	set("done")
	if err := run("two", "b", file); err != nil {
		t.Fatal(err)
	}
	if run("one", "a", file) == nil {
		t.Fatal("closed task")
	}
	if err := os.WriteFile(file, []byte("updated"), 0600); err != nil {
		t.Fatal(err)
	}
	if run("two", "boss", "") != nil || !strings.Contains(out.String(), "modified") {
		t.Fatal(out.String())
	}
}

func TestCommittedBaselineExcludesLocalEdits(t *testing.T) {
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git missing")
	}
	dir := t.TempDir()
	file := filepath.Join(dir, "example.txt")
	if err := os.WriteFile(file, []byte("invented"), 0600); err != nil {
		t.Fatal(err)
	}
	for _, args := range [][]string{{"init", "-q"}, {"add", "example.txt"}, {"-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "-c", "commit.gpgSign=false", "commit", "-qm", "fixture"}} {
		cmd := exec.Command("git", args...)
		cmd.Dir = dir
		if output, err := cmd.CombinedOutput(); err != nil {
			t.Fatal(err, string(output))
		}
	}
	first, _ := fingerprint(file)
	if gitBaseline(file, first) == "" {
		t.Fatal("missing clean baseline")
	}
	if err := os.WriteFile(file, []byte("changed"), 0600); err != nil {
		t.Fatal(err)
	}
	changed, _ := fingerprint(file)
	if gitBaseline(file, changed) != "" {
		t.Fatal("local edits misclassified")
	}
}
