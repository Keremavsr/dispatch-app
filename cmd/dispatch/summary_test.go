package main

import (
	"strings"
	"testing"
)

func TestSummaryProjectionAndChangeDetection(t *testing.T) {
	run := func(input string, args ...string) string {
		t.Helper()
		var out strings.Builder
		if err := summaryCommand(args, strings.NewReader(input), &out); err != nil {
			t.Fatal(err)
		}
		return out.String()
	}
	input := "{\"a/b\":[9007199254740993,null],\"private\":\"omitted\"}"
	fields := "/a~1b/0,/a~1b/1"
	first := run(input, "--fields", fields)
	if strings.Contains(first, "omitted") || !strings.Contains(first, "9007199254740993") || !strings.Contains(first, "null") {
		t.Fatal(first)
	}
	id := strings.Fields(first)[1]
	if got := run(strings.ReplaceAll(input, "omitted", "changed"), "--fields", fields, "--since", id); got != "unchanged "+id+"\n" {
		t.Fatal(got)
	}
	if got := run(strings.ReplaceAll(input, "993", "994"), "--fields", fields, "--since", id); !strings.Contains(got, "994") {
		t.Fatal(got)
	}
	if run(input, "--full") != input {
		t.Fatal("full output changed")
	}
	for _, pointer := range []string{"/a~1b/01", "/a~1b/-1", "/bad~4", "/unknown"} {
		var out strings.Builder
		if summaryCommand([]string{"--fields", pointer}, strings.NewReader(input), &out) == nil || out.Len() > 0 {
			t.Fatal(pointer, out.String())
		}
	}
}
func TestSummaryLongLog(t *testing.T) {
	raw := strings.Repeat("normal\n", 900) + "source.go:42\n\x1b[31merror: fixture\x1b[0m\nwhy\n" + strings.Repeat("normal\n", 500) + "test result: ok. 14 passed\n" + strings.Repeat("Ş", 9000)
	result, err := compactLines(raw, 0)
	if err != nil || len([]rune(result)) > 2500 || !strings.Contains(result, "error: fixture") || !strings.Contains(result, "source.go:42") || !strings.Contains(result, "14 passed") || strings.Contains(result, "\ufffd") {
		t.Fatal(err, result)
	}
	around, err := compactLines(raw, 902)
	if err != nil || !strings.Contains(around, "903 | why") || strings.Contains(around, "14 passed") {
		t.Fatal(err, around)
	}
	if _, err := compactLines(raw, 10000); err == nil {
		t.Fatal("missing range error")
	}
}

func TestPrioritizeErrorsAndFormatArithmetic(t *testing.T) {
	var out strings.Builder
	for expr, want := range map[string]string{"19.99 * 3": "59.97", "1 / 3": "1/3 ≈ 0.3333333333333333", "1 / 8": "0.125"} {
		out.Reset()
		if err := calculate(expr, &out); err != nil || strings.TrimSpace(out.String()) != want {
			t.Fatal(err, out.String())
		}
	}
	s, err := compactLines("0 failed\n0 failed\nok\nok\nTypeError: bad\nok\nnpm ERR! test\nok\nok\nok\nok", 0)
	if err != nil || !strings.Contains(s, "TypeError: bad") || !strings.Contains(s, "npm ERR!") || strings.Contains(s, "0 failed") {
		t.Fatal(err, s)
	}
}
