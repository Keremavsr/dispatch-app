package main

import (
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func TestIndependentRoutes(t *testing.T) {
	for _, tc := range []struct{ host, direct, relay, chrome, want string }{
		{"unavailable", "available", "relay up, no extension attached", "not responding", "Direct Chrome"},
		{"empty", "available", "", "Chrome endpoint responding", "Direct Chrome"},
		{"available", "unavailable", "", "", "Computer Use"},
		{"unavailable", "unknown", "", "Chrome endpoint responding", "Check the direct"},
		{"unavailable", "unavailable", "extension attached, pause state unknown", "", "Dispatch extension"},
		{"unavailable", "unavailable", "", "Chrome endpoint responding", "Dispatch Chrome"},
		{"unavailable", "unavailable", "relay up, no extension attached", "", "No confirmed"},
	} {
		if got := browserRoute(tc.host, tc.direct, tc.relay, tc.chrome); !strings.HasPrefix(got, tc.want) {
			t.Fatal(tc, got)
		}
	}
}

func TestNamedTargetNeverFallsBackToDifferentBrowser(t *testing.T) {
	for _, tc := range []struct{ target, desktop, host, want string }{
		{"brave", "controls", "unavailable", "use its controls"},
		{"edge", "image", "empty", "fresh window image"},
		{"app", "minimized", "available", "Restore"},
		{"brave", "blocked", "unknown", "Window unavailable"},
		{"brave", "unknown", "available", "confirm brave"},
		{"chrome", "unknown", "unavailable", "Direct Chrome"},
	} {
		got := targetRoute(tc.target, tc.desktop, tc.host, "available", "extension attached, pause state unknown", "Chrome endpoint responding")
		if !strings.Contains(got, tc.want) {
			t.Errorf("%v: %s", tc, got)
		}
	}
	if got := targetRoute("browser", "controls", "unavailable", "unavailable", "", "Chrome endpoint responding"); !strings.Contains(got, "use its controls") {
		t.Fatal(got)
	}
}

func TestDesktopStatus(t *testing.T) {
	var out strings.Builder
	if err := browserStatus([]string{"--target", "app", "--desktop", "image"}, &out); err != nil || !strings.Contains(out.String(), "fresh window image") || strings.Contains(out.String(), "Chrome") {
		t.Fatal(err, out.String())
	}
	for _, args := range [][]string{{"--target", "private-title"}, {"--desktop", "private-title"}} {
		out.Reset()
		if browserStatus(args, &out) == nil || out.Len() != 0 {
			t.Fatal("expected rejection without echo")
		}
	}
}

func TestBrowserProbe(t *testing.T) {
	for _, tc := range []struct {
		browser string
		relay   bool
		want    string
	}{
		{"Chrome (Dispatch)", true, "extension attached, pause state unknown"},
		{"Dispatch Chrome", true, "relay up, no extension attached"},
		{"Chrome/123", false, "Chrome endpoint responding"},
		{"Chrome/123", true, "unrecognized endpoint"},
	} {
		srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			fmt.Fprintf(w, `{"Browser":%q,"webSocketDebuggerUrl":"private"}`, tc.browser)
		}))
		got := browserProbe(srv.URL, tc.relay)
		srv.Close()
		if got != tc.want {
			t.Fatal(got)
		}
	}
}
