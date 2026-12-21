package main

import (
	"encoding/json"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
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
	if calculate("0.1 + 0.2", &b) != nil || b.String() != "3/10\n" || calculate("3/0", &b) == nil || calculate("call()", &b) == nil {
		t.Fatal(b.String())
	}
	if result, _ := snapshotDelta([]byte("a\nb"), []byte("b\na")); string(result) != "order changed\n" {
		t.Fatal(string(result))
	}
}
func TestStrictRouting(t *testing.T) {
	root := t.TempDir()
	capWrite(t, filepath.Join(root, "operations", "op.json"), `{"agents":[{"name":"a","template":{"provider":"codex","model":"gpt-6.2-sol"}},{"name":"b","template":{"provider":"codex","model":"gpt-6.2-sol"}}]}`)
	file := filepath.Join(root, "c.json")
	n := func(i int) *int { return &i }
	a := candidate{true, true, false, "codex", "gpt-6.2-sol", n(5), n(3), n(30), n(0)}
	b := a
	b.ContextReady = true
	p := constraints{"op", time.Now().Add(time.Hour), n(2), n(35), n(0), map[string]candidate{"a": a, "b": b}}
	check := func(want string) {
		t.Helper()
		if err := writeState(file, p); err != nil {
			t.Fatal(err)
		}
		var out strings.Builder
		err := recommend(root, "op", []string{"--task", "code", "--eligible", "a,b", "--constraints", file}, &out)
		if (err == nil) != (want != "") || !strings.Contains(out.String(), want) {
			t.Fatal(err, out.String())
		}
	}
	check("b codex")
	b.Cents = n(1)
	p.Agents["b"] = b
	check("a codex")
	a.Permission = false
	p.Agents["a"] = a
	check("")
	p.MaxCents = n(1)
	p.Reserve = n(3)
	check("")
	p.Reserve = n(1)
	p.DeadlineSeconds = n(1)
	check("")
	p.DeadlineSeconds = n(35)
	p.Expires = time.Now().Add(-time.Hour)
	check("")
	if _, err := briefConsult(file); err == nil {
		t.Fatal("unexpected fields disclosed")
	}
	if err := writeState(file, consultation{"conflict", "ref", "patch"}); err != nil {
		t.Fatal(err)
	}
	if s, err := briefConsult(file); err != nil || !strings.Contains(s, "patch") {
		t.Fatal(err, s)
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
	zero := 0
	costs := filepath.Join(dir, "cost.json")
	raw, _ := json.Marshal(map[string]any{"AsOf": time.Now(), "Tasks": map[string]costRow{a.ID: {StartedAt: a.StartedAt, PaidUSDCents: &zero}}})
	capWrite(t, costs, string(raw))
	var out strings.Builder
	if err := showCosts(costs, []taskCard{a}, &out); err != nil || !strings.Contains(out.String(), "unknown\tunknown\t0") {
		t.Fatal(err, out.String())
	}
}
func TestExplicitFinalWinsAfterReplay(t *testing.T) {
	d := t.TempDir()
	p := filepath.Join(d, "log")
	cards := []taskCard{{ID: "first", Agent: "x", Lead: "boss", StartedAt: "2026-01-01T00:00:00Z", FinalMessageID: "final"}, {ID: "second", Agent: "x", Lead: "boss", StartedAt: "2026-01-01T00:00:01Z"}}
	m := logLine{ID: "final", From: "x", To: "boss", Kind: "send", Text: "previous", Time: time.Now()}
	writeLog(t, p, m, m)
	r, e := collectReports(p, cards, cards, "boss", io.Discard)
	if e != nil || len(r["first"]) != 1 || len(r["second"]) != 0 {
		t.Fatal(e, r)
	}
}
