package main

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestLeadReview(t *testing.T) {
	file := filepath.Join(t.TempDir(), "tasks.json")
	data := `[{"id":"first","lead":"boss","agent":"a","status":"done","startedAt":"2026-01-01T00:00:00Z","endedAt":"2026-01-01T00:00:05Z"},
 {"id":"next","lead":"boss","agent":"b","status":"done","startedAt":"2026-01-01T00:00:06Z","endedAt":"2026-01-01T00:00:09Z"},
 {"id":"third","lead":"boss","agent":"b","status":"working","startedAt":"2026-01-01T00:00:10Z"}]`
	if err := os.WriteFile(file, []byte(data), 0600); err != nil {
		t.Fatal(err)
	}
	for _, o := range []taskOptions{{Caller: "a", ID: "first", Review: "accepted"}, {Caller: "boss", ID: "third", Review: "accepted"}, {Caller: "boss", ID: "first", RetryOf: "next"}, {Caller: "boss", ID: "next", Review: "accepted", Reason: "private"}} {
		if updateReview(file, o) == nil {
			t.Fatal(o)
		}
	}
	for _, o := range []taskOptions{{ID: "first", Review: "rework", Reason: "logic"}, {ID: "next", Review: "accepted", RetryOf: "first"}, {ID: "third", RetryOf: "next"}} {
		o.Caller = "boss"
		for range 2 {
			if err := updateReview(file, o); err != nil {
				t.Fatal(err)
			}
		}
	}
	var out strings.Builder
	cards, err := readCards(file)
	if err != nil {
		t.Fatal(err)
	}
	for i, expected := range []assessment{{Review: "rework", Reason: "logic"}, {Review: "accepted", Retries: 1, Previous: "first"}, {Retries: 2, Previous: "next"}} {
		a, err := readReview(file, cards[i])
		if err != nil || a.Review != expected.Review || a.Reason != expected.Reason || a.Retries != expected.Retries || a.Previous != expected.Previous {
			t.Fatal(a, err)
		}
	}
	if err := updateReview(file, taskOptions{Caller: "boss", ID: "first", Review: "accepted"}); err != nil {
		t.Fatal(err)
	}
	out.Reset()
	if err := reviewHistory(file, taskOptions{Caller: "boss", ID: "first"}, &out); err != nil || strings.Count(out.String(), "rework") != 1 || strings.Count(out.String(), "accepted") != 1 {
		t.Fatal(err, out.String())
	}
	if reviewHistory(file, taskOptions{Caller: "a", ID: "first"}, &out) == nil {
		t.Fatal("foreign review")
	}
	if raw, _ := os.ReadFile(file); string(raw) != data {
		t.Fatal("board changed")
	}
}

func TestReviewPathMatchesNativeRoutine(t *testing.T) {
	c := taskCard{ID: "task123", StartedAt: "2026-01-01T00:00:01Z", Agent: "worker", Lead: "boss"}
	if filepath.Base(reviewFile("tasks.json", c)) != "9d5df268755b848137558dbfdc4eeec68e9c5ed933d384040c29fc532c9676b4.json" {
		t.Fatal("native review lookup mismatch")
	}
}
