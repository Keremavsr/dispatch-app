package main

import (
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestSummaryInputs(t *testing.T) {
	d := t.TempDir()
	before := filepath.Join(d, "a")
	capWrite(t, before, "same\nold\nsame\n")
	if err := summaryCommand([]string{"--quiet", "--before", before, "--file", before}, nil, io.Discard); err != nil {
		t.Fatal(err)
	}
	var b strings.Builder
	err := summaryCommand([]string{"--before", before, "--exit-code", "1"}, strings.NewReader("same\nnew\nsame\n"), &b)
	if err == nil || strings.Contains(b.String(), "same") || !strings.Contains(b.String(), "- old") || !strings.Contains(b.String(), "+ new") {
		t.Fatal(err, b.String())
	}
	b.Reset()
	if calculate("0.1 + 0.2", &b) != nil || b.String() != "0.3\n" || calculate("3/0", &b) == nil || calculate("call()", &b) == nil {
		t.Fatal(b.String())
	}
	if result, _ := snapshotDelta([]byte("a\nb"), []byte("b\na")); string(result) != "order changed\n" {
		t.Fatal(string(result))
	}
}
func TestProjectEvidence(t *testing.T) {
	dir := t.TempDir()
	file := filepath.Join(dir, "tasks.json")
	a := taskCard{ID: "old1", Lead: "boss", Agent: "x", StartedAt: "2026-01-01T00:00:00Z", EndedAt: "2026-01-01T00:00:01Z", Status: "done"}
	b := taskCard{ID: "new2", Lead: "boss", Agent: "y", StartedAt: "2026-01-01T00:00:02Z", Status: "working", Text: "private"}
	save := func() {
		if err := writeState(file, []taskCard{a, b}); err != nil {
			t.Fatal(err)
		}
	}
	save()
	if preventRepeat(file, "boss", "private") == nil || preventRepeat(file, "other", "private") != nil {
		t.Fatal("repeat")
	}
	b.Status = "done"
	save()
	for _, o := range []taskOptions{{ID: a.ID, Caller: "boss", Review: "rejected"}, {ID: b.ID, Caller: "boss", Review: "accepted", RetryOf: a.ID}} {
		if err := updateReview(file, o); err != nil {
			t.Fatal(err)
		}
	}
	o := taskOptions{ID: b.ID, Caller: "boss", Reason: "logic"}
	if linkCorrection(file, o, io.Discard) == nil {
		t.Fatal("agent annotation")
	}
	o.Caller = ""
	if err := linkCorrection(file, o, io.Discard); err != nil {
		t.Fatal(err)
	}
	bytes, err := os.ReadFile(reviewFile(file, b))
	if err != nil || strings.Contains(string(bytes), "private") || !strings.Contains(string(bytes), "local-operator") {
		t.Fatal(err)
	}
}
