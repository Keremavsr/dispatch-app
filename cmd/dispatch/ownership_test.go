package main

import (
	"os"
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
