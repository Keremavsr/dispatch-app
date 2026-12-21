package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"strings"
	"time"
)

// Operator-supplied snapshots only. Reading a snapshot never grants permission.
func loadSnapshot(path string, v any) error {
	f, err := os.Open(path)
	if err != nil {
		return err
	}
	defer f.Close()
	data, err := io.ReadAll(io.LimitReader(f, 1<<20+1))
	if err != nil || len(data) > 1<<20 {
		return fmt.Errorf("snapshot exceeds limit or unreadable")
	}
	d := json.NewDecoder(bytes.NewReader(bytes.TrimPrefix(data, []byte{239, 187, 191})))
	d.DisallowUnknownFields()
	if d.Decode(v) != nil || d.Decode(new(any)) != io.EOF {
		return fmt.Errorf("invalid snapshot schema")
	}
	return nil
}

type constraints struct {
	Operation                          string
	Expires                            time.Time
	Reserve, DeadlineSeconds, MaxCents *int
	Agents                             map[string]candidate
}
type candidate struct {
	ProjectAllowed, Permission, ContextReady bool
	Provider, Model                          string
	Remaining, Required, Seconds, Cents      *int
}

func (p constraints) allow(r selection) bool {
	a, ok := p.Agents[r.Name]
	for _, n := range []*int{p.Reserve, p.DeadlineSeconds, p.MaxCents, a.Remaining, a.Required, a.Seconds, a.Cents} {
		if n == nil || *n < 0 {
			return false
		}
	}
	return ok && a.Provider == r.Provider && a.Model == r.Model && a.ProjectAllowed && a.Permission && *a.Remaining <= 100 && *a.Remaining-*a.Required >= *p.Reserve && *a.Seconds > 0 && *a.Seconds <= *p.DeadlineSeconds && *a.Cents <= *p.MaxCents
}
func (p constraints) prefer(a, b selection) bool {
	x, y := p.Agents[a.Name], p.Agents[b.Name]
	if x.ContextReady != y.ContextReady {
		return x.ContextReady
	}
	if *x.Cents != *y.Cents {
		return *x.Cents < *y.Cents
	}
	return *x.Seconds < *y.Seconds
}

type consultation struct{ Conflict, Source, Diff string }

func briefConsult(path string) (string, error) {
	var c consultation
	if err := loadSnapshot(path, &c); err != nil {
		return "", err
	}
	for _, part := range []string{c.Conflict, c.Source, c.Diff} {
		if strings.TrimSpace(part) == "" || len(part) > 4096 || strings.ContainsAny(part, "\x00\x1b") {
			return "", fmt.Errorf("supply bounded conflict, source and diff")
		}
	}
	b, err := json.Marshal(c)
	return string(b), err
}
