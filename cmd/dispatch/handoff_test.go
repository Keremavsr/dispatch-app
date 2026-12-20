package main

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestHandoffAndMalformedReport(t *testing.T) {
	body := "Decision: " + strings.Repeat("x", 500) + "\nEvidence: run passed\nOpen: unresolved\nFiles: foo.go"
	got := handoff(body)
	if !strings.Contains(got, "Open: unresolved") || !strings.Contains(got, "Files: foo.go") || len([]rune(got)) > 480 || handoff(body+"\nblocked") != "" {
		t.Fatal(got)
	}
	file := filepath.Join(t.TempDir(), "log.jsonl")
	data := "private broken line\n" + `{"id":"ok","from":"worker","to":"boss","text":"done","time":"2026-01-01T02:00:00Z","kind":"send"}` + "\n"
	if err := os.WriteFile(file, []byte(data), 0600); err != nil {
		t.Fatal(err)
	}
	cards := []taskCard{{ID: "task", Lead: "boss", Agent: "worker", StartedAt: "2026-01-01T01:00:00Z"}}
	var out strings.Builder
	reports, err := collectReports(file, cards, cards, "boss", &out)
	if err != nil || len(reports["task"]) != 1 || !strings.Contains(out.String(), "line 1") || strings.Contains(out.String(), "private") {
		t.Fatal(err, out.String())
	}
}
