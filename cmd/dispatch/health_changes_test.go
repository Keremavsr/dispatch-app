package main

import (
	"github.com/fatihacan1/dispatch-app/internal/capabilities"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

func TestHealthChanges(t *testing.T) {
	root := t.TempDir()
	var requests, status atomic.Int32
	status.Store(200)
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { requests.Add(1); w.WriteHeader(int(status.Load())) }))
	defer srv.Close()
	now := time.Now()
	tools := []capabilities.Tool{{ID: "one", Kind: "service", HealthURL: srv.URL + "/private-path"}}
	check := func(all, fresh bool, count int, want string) {
		t.Helper()
		rows, err := changedHealth(root, tools, all, fresh, now)
		if err != nil || int(requests.Load()) != count {
			t.Fatal(err, requests.Load(), count)
		}
		if want == "" {
			if len(rows) != 0 {
				t.Fatal(rows)
			}
		} else if len(rows) != 1 || rows[0].Health.State != want {
			t.Fatal(rows, want)
		}
	}
	check(true, false, 1, "up")
	check(true, false, 1, "")
	tools[0].LogAt = now
	check(true, false, 2, "")
	status.Store(503)
	check(true, true, 3, "error")
	now = now.Add(6 * time.Second)
	check(true, false, 4, "")
	tools[0].HealthURL += "/new"
	check(true, false, 5, "error")
	t.Setenv("DISPATCH_AGENT", "new-reader")
	check(true, false, 6, "error")
	tools = nil
	check(false, false, 6, "")
	check(true, false, 6, "removed")
	files, _ := filepath.Glob(filepath.Join(root, "health-state", "*.json"))
	if len(files) != 2 {
		t.Fatal(files)
	}
	for _, file := range files {
		data, err := os.ReadFile(file)
		if err != nil || strings.Contains(string(data), "private-path") {
			t.Fatal(err)
		}
	}
}
func TestHealthChangeCLI(t *testing.T) {
	p := capFixture(t)
	for i := 0; i < 2; i++ {
		code, out, err := runCap(p, "health", "grab", "--changes", "--json")
		if code != 0 || err != "" || (i == 0 && !strings.Contains(out, "grab")) || (i == 1 && strings.TrimSpace(out) != "[]") {
			t.Fatal(code, out, err)
		}
	}
}
