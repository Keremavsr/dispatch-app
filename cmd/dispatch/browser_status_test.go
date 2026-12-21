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
