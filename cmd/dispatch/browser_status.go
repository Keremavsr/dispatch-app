package main

import (
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"strings"
	"time"
)

// Query only the two loopback version endpoints. Never list tabs, follow
// redirects, print debugger URLs or launch a browser just to check availability.
func browserProbe(endpoint string, relay bool) string {
	client := http.Client{Timeout: 1500 * time.Millisecond, Transport: &http.Transport{DisableKeepAlives: true}, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	response, err := client.Get(endpoint)
	if err != nil {
		return "not responding"
	}
	defer response.Body.Close()
	var v struct{ Browser string }
	if response.StatusCode != 200 || json.NewDecoder(io.LimitReader(response.Body, 8192)).Decode(&v) != nil {
		return "unexpected response"
	}
	if relay {
		if v.Browser == "Dispatch Chrome" {
			return "relay up, no extension attached"
		}
		if strings.HasSuffix(v.Browser, " (Dispatch)") {
			return "extension attached, pause state unknown"
		}
	} else if strings.HasPrefix(v.Browser, "Chrome/") || strings.HasPrefix(v.Browser, "HeadlessChrome/") {
		return "Chrome endpoint responding"
	}
	return "unrecognized endpoint"
}
func browserStatus(out io.Writer) {
	fmt.Fprintln(out, "Dispatch extension:", browserProbe("http://127.0.0.1:9556/json/version", true))
	fmt.Fprintln(out, "Dispatch Chrome:", browserProbe("http://127.0.0.1:9555/json/version", false))
	fmt.Fprintln(out, "Computer Use browser host: check cua.listBrowsers() in the active client. Host unavailable affects this route only.")
	fmt.Fprintln(out, "Direct Chrome connector: separate client check required. A relay response does not verify a signed-in tab.")
}
