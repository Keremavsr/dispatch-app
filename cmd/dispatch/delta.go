package main

import (
	"bytes"
	"fmt"
	"io"
	"math/big"
	"regexp"
	"strings"
)

func calculate(expr string, out io.Writer) error {
	m := regexp.MustCompile("^([+-]?[0-9]{1,100}(?:[.][0-9]{1,100})?) *([-+*/]) *([+-]?[0-9]{1,100}(?:[.][0-9]{1,100})?)$").FindStringSubmatch(strings.TrimSpace(expr))
	if m == nil {
		return fmt.Errorf("expected two decimal operands")
	}
	a, _ := new(big.Rat).SetString(m[1])
	b, _ := new(big.Rat).SetString(m[3])
	switch m[2] {
	case "+":
		a.Add(a, b)
	case "-":
		a.Sub(a, b)
	case "*":
		a.Mul(a, b)
	case "/":
		if b.Sign() == 0 {
			return fmt.Errorf("division by zero")
		}
		a.Quo(a, b)
	}
	digits, exact := a.FloatPrec()
	result := a.FloatString(digits)
	if !exact {
		result = a.RatString() + " ≈ " + a.FloatString(16)
	}
	_, err := fmt.Fprintln(out, result)
	return err
}
func snapshotDelta(old, now []byte) ([]byte, error) {
	for _, b := range [][]byte{old, now} {
		if len(b) > summaryLimit || bytes.IndexByte(b, 0) >= 0 || bytes.Count(b, []byte("\n")) > 200000 {
			return nil, fmt.Errorf("expected bounded text snapshots")
		}
	}
	lines := func(b []byte) []string {
		if len(b) == 0 {
			return nil
		}
		return strings.Split(strings.TrimSuffix(strings.ReplaceAll(string(b), "\r\n", "\n"), "\n"), "\n")
	}
	a, b := lines(old), lines(now)
	var result strings.Builder
	// Keep multiplicity. Report moves separately when content is identical.
	for i, x := range [][]string{a, b} {
		counts := map[string]int{}
		for _, s := range [][]string{b, a}[i] {
			counts[s]++
		}
		for _, s := range x {
			if counts[s] > 0 {
				counts[s]--
				continue
			}
			fmt.Fprintf(&result, "%c %s\n", "-+"[i], s)
		}
	}
	if result.Len() == 0 {
		for i, s := range a {
			if b[i] != s {
				return []byte("order changed\n"), nil
			}
		}
		return []byte("unchanged\n"), nil
	}
	return []byte(result.String()), nil
}
