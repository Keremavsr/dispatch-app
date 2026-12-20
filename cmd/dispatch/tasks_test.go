package main

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/fatihacan1/dispatch-app/internal/bus"
)

func TestPrintTasks(t *testing.T) {
	now := time.Date(2026, 1, 1, 12, 0, 0, 0, time.UTC)
	file := filepath.Join(t.TempDir(), "tasks.json")
	var out bytes.Buffer
	if err := printTasks(file, taskOptions{}, now, &out); err != nil || out.String() != "No open tasks.\n" {
		t.Fatalf("missing file: %q %v", out.String(), err)
	}
	board := `[{"id":"a1b2c3d4","agent":"old","lead":"boss","title":"Old","status":"done","startedAt":"2026-01-01T10:00:00Z","endedAt":"2026-01-01T10:30:00Z"},
{"id":"e5f6a7b8","agent":"coder","lead":"boss","title":"` + strings.Repeat("x", 100) + `","status":"stalled","startedAt":"2026-01-01T11:48:00Z"}]`
	if err := os.WriteFile(file, []byte(board), 0o644); err != nil {
		t.Fatal(err)
	}
	out.Reset()
	_ = printTasks(file, taskOptions{}, now, &out)
	want := "e5f6a7b8\tcoder\tstalled\t12m\tboss\t" + strings.Repeat("x", 79) + "…\n"
	if out.String() != want {
		t.Fatalf("got %q want %q", out.String(), want)
	}
	out.Reset()
	_ = printTasks(file, taskOptions{All: true}, now, &out)
	if !strings.Contains(out.String(), "a1b2c3d4\told\tdone\t30m\tboss\tOld\n") {
		t.Fatalf("--all: %q", out.String())
	}
	out.Reset()
	_ = printTasks(file, taskOptions{Agent: "old"}, now, &out)
	if out.String() != "a1b2c3d4\told\tdone\t30m\tboss\tOld\n" {
		t.Fatalf("--agent shows closed cards: %q", out.String())
	}
	out.Reset()
	_ = printTasks(file, taskOptions{ID: "e5f6"}, now, &out)
	if !strings.HasPrefix(out.String(), "e5f6a7b8\tcoder") || strings.Count(out.String(), "\n") != 1 {
		t.Fatalf("--id prefix: %q", out.String())
	}
	out.Reset()
	_ = printTasks(file, taskOptions{ID: "e5f"}, now, &out)
	if out.String() != "No task matches.\n" {
		t.Fatalf("a prefix under 4 characters must not match: %q", out.String())
	}
	if err := os.WriteFile(file, []byte("[{"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := printTasks(file, taskOptions{}, now, &out); err == nil {
		t.Fatal("a broken board must be reported, not shown as empty")
	}
}

func TestFilterCardsAmbiguousPrefix(t *testing.T) {
	cards := []taskCard{{ID: "abcd1111"}, {ID: "abcd2222"}, {ID: "abcd"}}
	if _, err := filterCards(cards[:2], taskOptions{ID: "abcd"}); err == nil || !strings.Contains(err.Error(), "fits 2 tasks") {
		t.Fatalf("ambiguous prefix: %v", err)
	}
	got, err := filterCards(cards, taskOptions{ID: "abcd"})
	if err != nil || len(got) != 1 || got[0].ID != "abcd" {
		t.Fatalf("an exact id wins over prefixes: %v %v", got, err)
	}
}

type logLine struct {
	ID      string    `json:"id"`
	From    string    `json:"from"`
	To      string    `json:"to"`
	Text    string    `json:"text"`
	Kind    string    `json:"kind"`
	ReplyTo string    `json:"reply_to,omitempty"`
	Time    time.Time `json:"time"`
}

func writeLog(t *testing.T, file string, lines ...logLine) {
	t.Helper()
	var buf bytes.Buffer
	for _, l := range lines {
		data, err := json.Marshal(l)
		if err != nil {
			t.Fatal(err)
		}
		buf.Write(append(data, '\n'))
	}
	if err := os.WriteFile(file, buf.Bytes(), 0o600); err != nil {
		t.Fatal(err)
	}
}

func TestPrintResults(t *testing.T) {
	dir := t.TempDir()
	board, logFile := filepath.Join(dir, "tasks.json"), filepath.Join(dir, "log.jsonl")
	at := func(min int) time.Time { return time.Date(2026, 1, 1, 12, min, 0, 0, time.UTC) }
	now := at(59)
	cards := `[
{"id":"t1aaaaaa","agent":"coder","lead":"boss","title":"First job","status":"done","startedAt":"2026-01-01T12:00:00Z","endedAt":"2026-01-01T12:10:00Z"},
{"id":"t2bbbbbb","agent":"writer","lead":"boss","title":"Write","status":"working","startedAt":"2026-01-01T12:05:00.000Z"},
{"id":"t3cccccc","agent":"coder","lead":"boss","title":"Second job","status":"working","startedAt":"2026-01-01T12:20:00Z"},
{"id":"t4dddddd","agent":"helper","lead":"coder","title":"Coder's own job","status":"done","startedAt":"2026-01-01T12:21:00Z","endedAt":"2026-01-01T12:30:00Z"}]`
	if err := os.WriteFile(board, []byte(cards), 0o644); err != nil {
		t.Fatal(err)
	}
	writeLog(t, logFile,
		logLine{ID: "t1aaaaaa", From: "boss", To: "coder", Kind: "send", Text: "do the first job", Time: at(0)},
		logLine{ID: "m1", From: "coder", To: "boss", Kind: "send", Text: "first part done", Time: at(4)},
		logLine{ID: "m2", From: "coder", To: "boss", Kind: "ask", Text: "a question is not a report", Time: at(5)},
		logLine{ID: "m3", From: "coder", To: "boss", Kind: "send", Text: "first job\nall done", Time: at(9)},
		logLine{ID: "m4", From: "writer", To: "boss", Kind: "send", Text: "draft ready", Time: at(11)},
		logLine{ID: "m5", From: "coder", To: "helper", Kind: "send", Text: "coder writes to someone else", Time: at(21)},
		logLine{ID: "m6", From: "helper", To: "coder", Kind: "send", Text: "helper reports to coder only", Time: at(25)},
		logLine{ID: "m7", From: "dispatch", To: "boss", Kind: "send", Text: "a notice", Time: at(26)},
		logLine{ID: "m8", From: "coder", To: "boss", Kind: "reply", ReplyTo: "t1aaaaaa", Text: "late note on the first job", Time: at(30)},
		logLine{ID: "m9", From: "coder", To: "boss", Kind: "send", Text: "second job done", Time: at(40)},
		logLine{ID: "m9", From: "coder", To: "boss", Kind: "send", Text: "second job done", Time: at(40)},
	)
	run := func(opt taskOptions) string {
		var out bytes.Buffer
		if err := printResults(board, logFile, opt, now, &out); err != nil {
			t.Fatal(err)
		}
		return out.String()
	}

	got := run(taskOptions{Caller: "boss", Results: true, ID: "t1aa"})
	for _, want := range []string{"t1aaaaaa\tcoder\tdone\t10m\tboss\tFirst job\n", "--- report 1 of 3 from coder, 2026-01-01 12:04:00, id m1\nfirst part done\n",
		"--- report 2 of 3 from coder, 2026-01-01 12:09:00, id m3\nfirst job\nall done\n", "--- report 3 of 3 from coder, 2026-01-01 12:30:00, id m8\nlate note on the first job\n"} {
		if !strings.Contains(got, want) {
			t.Fatalf("first job missing %q in:\n%s", want, got)
		}
	}
	if strings.Contains(got, "question") || strings.Contains(got, "second job") {
		t.Fatalf("questions and later work must stay out:\n%s", got)
	}

	got = run(taskOptions{Caller: "boss", Brief: true, ID: "t1aa"})
	if !strings.Contains(got, "late note") || strings.Contains(got, "first part done") || !strings.Contains(got, "3 total") {
		t.Fatalf("expected only the latest report: %s", got)
	}

	got = run(taskOptions{Caller: "boss", Results: true, ID: "t3cc"})
	if strings.Contains(got, "late note") || strings.Count(got, "id m9") != 1 {
		t.Fatalf("filtered task must only show its own report: %s", got)
	}

	got = run(taskOptions{Caller: "boss", Results: true, Agent: "coder"})
	if !strings.Contains(got, "Second job") || strings.Count(got, "id m9") != 1 || strings.Contains(got, "late note on the first job\n--- report 2") {
		t.Fatalf("second job, logged twice, reported once:\n%s", got)
	}
	if strings.Contains(got, "Coder's own job") || strings.Contains(got, "helper") {
		t.Fatalf("--agent coder must not show the cards coder leads:\n%s", got)
	}

	got = run(taskOptions{Caller: "boss", Results: true})
	if !strings.Contains(got, "t2bbbbbb\twriter") || !strings.Contains(got, "draft ready") || strings.Contains(got, "t4dddddd") || strings.Contains(got, "a notice") {
		t.Fatalf("boss sees only its own cards:\n%s", got)
	}

	got = run(taskOptions{Caller: "coder", Results: true})
	if !strings.Contains(got, "helper reports to coder only") || strings.Contains(got, "first part done") {
		t.Fatalf("coder sees only the reports written to it:\n%s", got)
	}
	if got = run(taskOptions{Caller: "coder", Results: true, ID: "t1aaaaaa"}); !strings.Contains(got, "handed out by boss") {
		t.Fatalf("another lead's card: %q", got)
	}
	if got = run(taskOptions{Caller: "", Results: true}); got != "No tasks handed out by user.\n" {
		t.Fatalf("the user without cards: %q", got)
	}
	writeLog(t, logFile)
	if got = run(taskOptions{Caller: "boss", Results: true, ID: "t2bbbbbb"}); !strings.Contains(got, "(no report yet)") {
		t.Fatalf("no report yet: %q", got)
	}
}

func TestProgressDoesNotWakeLead(t *testing.T) {
	b := bus.New(t.TempDir())
	if err := os.MkdirAll(b.Root, 0700); err != nil {
		t.Fatal(err)
	}
	board := filepath.Join(b.Root, "tasks.json")
	if err := os.WriteFile(board, []byte(`[{"id":"job1","agent":"one","lead":"boss","status":"working","startedAt":"2026-01-01T00:00:00Z"}]`), 0600); err != nil {
		t.Fatal(err)
	}
	for _, args := range [][3]string{{"other", "boss", ""}, {"one", "other", ""}, {"one", "boss", "old"}} {
		if _, err := progressTask(board, args[0], args[1], args[2]); err == nil {
			t.Fatal("unexpected progress match", args)
		}
	}
	id, err := progressTask(board, "one", "boss", "")
	if err != nil || id != "job1" {
		t.Fatal(id, err)
	}
	if err := b.Send(bus.Message{From: "one", To: "boss", Kind: "progress", ReplyTo: id, Text: "checking"}); err != nil {
		t.Fatal(err)
	}
	if msgs, err := b.Receive("boss"); err != nil || len(msgs) != 0 {
		t.Fatal(msgs, err)
	}
	var out bytes.Buffer
	if err := printResults(board, filepath.Join(b.Root, "log.jsonl"), taskOptions{Caller: "boss", Brief: true}, time.Now(), &out); err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(out.String(), "latest progress update") || !strings.Contains(out.String(), "checking") {
		t.Fatal(out.String())
	}
}

func TestPrintResultsLongReport(t *testing.T) {
	dir := t.TempDir()
	board, logFile := filepath.Join(dir, "tasks.json"), filepath.Join(dir, "log.jsonl")
	if err := os.WriteFile(board, []byte(`[{"id":"long0001","agent":"coder","lead":"boss","title":"Big","status":"done","startedAt":"2026-01-01T12:00:00Z","endedAt":"2026-01-01T12:10:00Z"}]`), 0o644); err != nil {
		t.Fatal(err)
	}
	big := strings.Repeat("\u015f", 200_000)
	writeLog(t, logFile, logLine{ID: "big", From: "coder", To: "boss", Kind: "send", Text: big, Time: time.Date(2026, 1, 1, 12, 5, 0, 0, time.UTC)})
	var out bytes.Buffer
	if err := printResults(board, logFile, taskOptions{Caller: "boss", ID: "long0001"}, time.Date(2026, 1, 1, 13, 0, 0, 0, time.UTC), &out); err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(out.String(), big) {
		t.Fatal("a report longer than a scanner line must come through whole")
	}
	out.Reset()
	if err := printResults(board, logFile, taskOptions{Caller: "boss", Brief: true}, time.Now(), &out); err != nil {
		t.Fatal(err)
	}
	if out.Len() > 1400 || !strings.Contains(out.String(), strings.Repeat("\u015f", 479)+"\u2026") ||
		!strings.Contains(out.String(), "dispatch tasks --results --id long0001") {
		t.Fatal("brief output must preserve Unicode and link to the full report")
	}
}

func TestObservedUsage(t *testing.T) {
	file := filepath.Join(t.TempDir(), "tasks.json")
	data := `[
	{"id":"task1","agent":"one","lead":"boss","title":"private","status":"done","startedAt":"2026-01-01T00:00:00Z","endedAt":"2026-01-01T00:00:10Z","observedUsage":{"claude":{"events":1,"input":4,"cacheRead":7,"cacheWrite":0,"output":8},"codex":{"model":"fixture","effort":"high","events":2,"input":18,"cacheRead":20,"output":3}}},
	{"id":"task2","agent":"two","lead":"boss","status":"working"},
	{"id":"task3","agent":"three","lead":"one","status":"working"}]`
	if err := os.WriteFile(file, []byte(data), 0600); err != nil {
		t.Fatal(err)
	}
	var out bytes.Buffer
	if err := printTaskUsage(file, taskOptions{Caller: "boss", Usage: true}, time.Now(), &out); err != nil {
		t.Fatal(err)
	}
	for _, s := range []string{"10s\tclaude\t1\t4\t7\t0\t8", "codex\t2\t18\t20\t-\t3\tfixture\thigh", "task2\ttwo\tworking\t-\t-"} {
		if !strings.Contains(out.String(), s) {
			t.Fatal(out.String())
		}
	}
	if strings.Contains(out.String(), "private") || strings.Contains(out.String(), "task3") {
		t.Fatal(out.String())
	}
}

func TestBriefFailureContext(t *testing.T) {
	for _, label := range []string{"error[E0308]", "--- FAIL: TestBuild", "Hata: eksik", "panic: fixture"} {
		text := "Build start\n" + strings.Repeat("\u015f", 1000) + "\nsource.go:42\n" + label + "\nreason\n" + strings.Repeat("x", 900)
		got, clipped := reportPreview(text)
		if !clipped || !strings.HasPrefix(got, "Build start") || !strings.Contains(got, "source.go:42\n"+label+"\nreason") || len([]rune(got)) > 480 {
			t.Fatal(got)
		}
	}
}
