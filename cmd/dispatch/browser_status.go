package main

import (
	"encoding/json"
	"flag"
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
func browserStatus(args []string, out io.Writer) error {
	f := flag.NewFlagSet("browser status", flag.ContinueOnError)
	f.SetOutput(out)
	host := f.String("host", "unknown", "active Computer Use check: available, unavailable, empty or unknown")
	direct := f.String("direct", "unknown", "direct Chrome check: available, unavailable or unknown")
	if err := f.Parse(args); err == flag.ErrHelp {
		return nil
	} else if err != nil {
		return err
	}
	if f.NArg() != 0 {
		return fmt.Errorf("unexpected browser status arguments")
	}
	state := func(s string) bool { return s == "available" || s == "unavailable" || s == "unknown" }
	if (!state(*host) && *host != "empty") || !state(*direct) {
		return fmt.Errorf("invalid client observation")
	}

	fmt.Fprintln(out, "Dispatch extension:", browserProbe("http://127.0.0.1:9556/json/version", true))
	fmt.Fprintln(out, "Dispatch Chrome:", browserProbe("http://127.0.0.1:9555/json/version", false))
	fmt.Fprintln(out, "Computer Use browser host (client report):", *host)
	fmt.Fprintln(out, "Direct Chrome connector (client report):", *direct)
	if *host == "unavailable" {
		fmt.Fprintln(out, "Browser access host unavailable. This affects only Computer Use browser inventory. Keep desktop and direct Chrome checks independent.")
	}
	if *host == "unknown" {
		fmt.Fprintln(out, "Run cua.listBrowsers() in the active client. Pass only status flags, never tabs or URLs.")
	}
	if *direct == "available" {
		fmt.Fprintln(out, "Direct Chrome available independently of Dispatch relay.")
	}
	return nil
}
