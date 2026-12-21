package main

import (
	"bytes"
	"crypto/sha256"
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"os"
	"regexp"
	"strconv"
	"strings"
)

const summaryLimit = 32 << 20

var badEscape = regexp.MustCompile("~([^01]|$)")
var diagnostic = regexp.MustCompile(`(?i)(?:^|[\s\[])((?:error|fatal|panic|hata|engel|traceback)\b|\w+error:|npm ERR!|--- FAIL:|FAIL\s)`)
var weakDiagnostic = regexp.MustCompile(`(?i)\b(?:failed|failure)\b`)
var testResult = regexp.MustCompile("(?i)^(?:test result:|ok\\s+\\S+|FAIL\\s+\\S+|Tests?:\\s|PASS$|=== .* (?:passed|failed)\\b)")
var ansiColor = regexp.MustCompile("\\x1b\\[[0-9;]*m")

func summaryCommand(args []string, in io.Reader, out io.Writer) error {
	f := flag.NewFlagSet("summarize", flag.ContinueOnError)
	f.SetOutput(out)
	quiet := f.Bool("quiet", false, "suppress unchanged results with --before or --since")
	before := f.String("before", "", "compare line-based screen or tool snapshots against this file")
	exit := f.Int("exit-code", -1, "actual process exit code (0..255), propagate failures")
	calc := f.String("calc", "", "rational calculation: A + B, A - B, A * B or A / B")
	file := f.String("file", "-", "input file or - for stdin")
	fields := f.String("fields", "", "comma-separated JSON pointers, e.g. /status,/items/0/name")
	since := f.String("since", "", "skip output matching the prior summary fingerprint")
	line := f.Int("line", 0, "one-based source line with surrounding context")
	full := f.Bool("full", false, "stream original bytes without summarizing")
	if err := f.Parse(args); err == flag.ErrHelp {
		return nil
	} else if err != nil {
		return err
	}
	if f.NArg() != 0 || *line < 0 || (*line != 0 && *fields != "") || (*full && (*fields != "" || *since != "" || *line != 0)) {
		return fmt.Errorf("incompatible arguments, see summarize --help")
	}
	if *quiet && (*full || (*before == "" && *since == "")) {
		return fmt.Errorf("--quiet requires --before or --since")
	}
	if *calc != "" {
		if f.NFlag() != 1 {
			return fmt.Errorf("use --calc alone")
		}
		return calculate(*calc, out)
	}
	if *exit < -1 || *exit > 255 || (*before != "" && (*fields != "" || *line != 0 || *full)) || (*exit >= 0 && (*full || *fields != "" || *line != 0)) {
		return fmt.Errorf("incompatible summary options")
	}
	if *file != "-" {
		src, err := os.Open(*file)
		if err != nil {
			return err
		}
		defer src.Close()
		in = src
	}
	if *full {
		_, err := io.Copy(out, in)
		return err
	}
	data, err := io.ReadAll(io.LimitReader(in, summaryLimit+1))
	if err != nil {
		return err
	}
	if len(data) > summaryLimit {
		return fmt.Errorf("input exceeds 32 MiB, narrow the source or use --full")
	}
	if *before != "" {
		prior, err := os.Open(*before)
		if err != nil {
			return err
		}
		defer prior.Close()
		old, err := io.ReadAll(io.LimitReader(prior, summaryLimit+1))
		if err != nil {
			return err
		}
		data, err = snapshotDelta(old, data)
		if err != nil {
			return err
		}
	}
	if *quiet && *before != "" && string(data) == "unchanged\n" && *exit <= 0 {
		return nil
	}
	if *exit >= 0 {
		data = append([]byte(fmt.Sprintf("process exit=%d\n", *exit)), data...)
	}
	var buf bytes.Buffer
	dest := out
	if *quiet {
		dest = &buf
	}
	if err := printSummary(data, *fields, *line, *since, dest); err != nil {
		return err
	}
	if *quiet && !strings.HasPrefix(buf.String(), "unchanged ") {
		if _, err := io.Copy(out, &buf); err != nil {
			return err
		}
	}
	if *exit > 0 {
		return fmt.Errorf("process failed with exit %d", *exit)
	}
	return nil
}

func printSummary(data []byte, fields string, line int, since string, out io.Writer) error {
	if fields != "" {
		projected, err := selectJSON(data, fields)
		if err != nil {
			return err
		}
		data = projected
	}
	hash := sha256.New()
	fmt.Fprintf(hash, "%d:%s\x00", line, fields)
	hash.Write(data)
	digest := fmt.Sprintf("%x", hash.Sum(nil)[:12])
	if since == digest {
		_, err := fmt.Fprintln(out, "unchanged", digest)
		return err
	}
	var result string
	if fields != "" {
		if len(data) > 4096 {
			return fmt.Errorf("selected JSON exceeds 4096 bytes, choose narrower fields")
		}
		result = string(data)
	} else {
		if bytes.IndexByte(data, 0) >= 0 {
			return fmt.Errorf("expected text input")
		}
		var err error
		result, err = compactLines(string(data), line)
		if err != nil {
			return err
		}
	}
	fmt.Fprintf(out, "fingerprint %s\n%s", digest, result)
	if !strings.HasSuffix(result, "\n") {
		fmt.Fprintln(out)
	}
	return nil
}

// JSON pointers use the standard ~0 and ~1 escapes. Never fall back to the
// entire payload on missing fields. Preserve numeric strings and large IDs.
func selectJSON(data []byte, fields string) ([]byte, error) {
	var root any
	dec := json.NewDecoder(bytes.NewReader(bytes.TrimPrefix(data, []byte("\xef\xbb\xbf"))))
	dec.UseNumber()
	if dec.Decode(&root) != nil || dec.Decode(new(any)) != io.EOF {
		return nil, fmt.Errorf("expected one JSON document")
	}
	picked := map[string]any{}
	for _, key := range strings.Split(fields, ",") {
		if !strings.HasPrefix(key, "/") || badEscape.MatchString(key) {
			return nil, fmt.Errorf("expected JSON pointers starting with /")
		}
		value := root
		for _, part := range strings.Split(key[1:], "/") {
			token := strings.ReplaceAll(strings.ReplaceAll(part, "~1", "/"), "~0", "~")
			ok := false
			switch x := value.(type) {
			case map[string]any:
				value, ok = x[token]
			case []any:
				idx, err := strconv.Atoi(token)
				if err == nil && idx >= 0 && idx < len(x) && strconv.Itoa(idx) == token {
					value = x[idx]
					ok = true
				}
			}
			if !ok {
				return nil, fmt.Errorf("missing JSON field %q", key)
			}
		}
		picked[key] = value
	}
	return json.Marshal(picked)
}

func compactLines(raw string, line int) (string, error) {
	raw = strings.ReplaceAll(raw, "\r\n", "\n")
	if raw == "" {
		return "(empty)", nil
	}
	if strings.Count(raw, "\n") > 500000 {
		return "", fmt.Errorf("too many lines, narrow the source")
	}
	lines := strings.Split(strings.TrimSuffix(raw, "\n"), "\n")
	if line > len(lines) {
		return "", fmt.Errorf("line outside input (%d lines)", len(lines))
	}
	var buf strings.Builder
	chosen := map[int]bool{}
	include := func(center, radius int) {
		for i := max(0, center-radius); i <= min(len(lines)-1, center+radius); i++ {
			chosen[i] = true
		}
	}
	if line > 0 {
		include(line-1, 3)
	} else {
		if strings.HasPrefix(raw, "process exit=") {
			include(0, 0)
		}
		failures, tests, last := 0, 0, -1
		var strong, weak []int
		for i, s := range lines {
			clean := strings.TrimSpace(ansiColor.ReplaceAllString(s, ""))
			if testResult.MatchString(clean) {
				tests++
				last = i
			}
			if diagnostic.MatchString(clean) {
				if len(strong) < 2 {
					strong = append(strong, i)
				}
				failures++
			} else if weakDiagnostic.MatchString(clean) {
				if len(weak) < 2 {
					weak = append(weak, i)
				}
				failures++
			}
		}
		selected := append(strong, weak...)
		for _, i := range selected[:min(2, len(selected))] {
			include(i, 1)
		}
		fmt.Fprintf(&buf, "%d lines, %d diagnostic matches, %d test result lines\n", len(lines), failures, tests)
		if last >= 0 {
			include(last, 0)
		}
		include(len(lines)-1, 2)
	}
	prev := -1
	for i, s := range lines {
		if !chosen[i] {
			continue
		}
		if i > prev+1 {
			fmt.Fprintln(&buf, "...")
		}
		short := previewPrefix(s, 220)
		if len(short) < len(s) {
			short += "…"
		}
		fmt.Fprintf(&buf, "%d | %s\n", i+1, short)
		prev = i
	}
	return buf.String(), nil
}
