package main

import (
	"fmt"
	"net/http"
	"net/http/httptest"
	"testing"
)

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
