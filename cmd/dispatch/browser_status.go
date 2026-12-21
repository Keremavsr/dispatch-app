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

// This is a recommendation only. A listening port does not establish access
// to a signed-in profile and an unavailable host does not disable other clients.
func browserRoute(host, direct, relay, chrome string) string {
	switch {
	case host == "available":
		return "Computer Use (confirm the requested browser is listed)"
	case direct == "available":
		return "Direct Chrome connector (same client session)"
	case strings.HasPrefix(relay, "extension attached,"):
		return "Dispatch extension (check pause state first)"
	case direct == "unknown":
		return "Check the direct Chrome connector before switching profiles"
	case chrome == "Chrome endpoint responding":
		return "Dispatch Chrome (separate profile, verify sign-in before use)"
	default:
		return "No confirmed route. Check the selected client's browser connection"
	}
}

// A tab connection and an OS window have independent capabilities. Never
// suggest another profile when the caller selected a particular application.
func windowRoute(state string) string {
	switch state {
	case "controls":
		return "Computer Use: refresh the target window and use its controls"
	case "image":
		return "Computer Use: verify a fresh window image before each action; text controls unavailable"
	case "minimized":
		return "Restore the selected window and check it again before input"
	case "blocked":
		return "Window unavailable; check the target and permissions before input"
	default:
		return "Check the exact window, then controls or a window image"
	}
}

func targetRoute(target, desktop, host, direct, relay, chrome string) string {
	if target == "browser" {
		if host != "available" && direct != "available" && (desktop == "controls" || desktop == "image") && !strings.HasPrefix(relay, "extension attached,") {
			return windowRoute(desktop)
		}
		return browserRoute(host, direct, relay, chrome)
	}
	if target != "app" && host == "available" {
		return "Computer Use: confirm " + target + " is listed before selecting it; otherwise check its window"
	}
	if target == "chrome" && direct == "available" {
		return "Direct Chrome connector (verify profile)"
	}
	return windowRoute(desktop)
}

func browserStatus(args []string, out io.Writer) error {
	f := flag.NewFlagSet("browser status", flag.ContinueOnError)
	f.SetOutput(out)
	target := f.String("target", "browser", "requested surface: browser, chrome, brave, edge or app")
	desktop := f.String("desktop", "unknown", "observed target window: controls, image, minimized, blocked or unknown")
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

	switch *target {
	case "browser", "chrome", "brave", "edge", "app":
	default:
		return fmt.Errorf("invalid target")
	}
	switch *desktop {
	case "unknown", "controls", "image", "minimized", "blocked":
	default:
		return fmt.Errorf("invalid desktop observation")
	}
	if *target == "app" {
		fmt.Fprintln(out, "Desktop window (client report):", *desktop)
		fmt.Fprintln(out, "Suggested route:", windowRoute(*desktop))
		return nil
	}
	relay := browserProbe("http://127.0.0.1:9556/json/version", true)
	chrome := browserProbe("http://127.0.0.1:9555/json/version", false)
	fmt.Fprintln(out, "Dispatch extension:", relay)
	fmt.Fprintln(out, "Dispatch Chrome:", chrome)
	fmt.Fprintln(out, "Desktop window (client report):", *desktop)
	fmt.Fprintln(out, "Suggested route:", targetRoute(*target, *desktop, *host, *direct, relay, chrome))
	fmt.Fprintln(out, "Computer Use browser host (client report):", *host)
	fmt.Fprintln(out, "Direct Chrome connector (client report):", *direct)
	if *host == "unavailable" {
		fmt.Fprintln(out, "Browser access host unavailable. This affects only Computer Use browser inventory. Keep desktop and direct Chrome checks independent.")
	}
	if *host == "unknown" {
		fmt.Fprintln(out, "Check browser availability in the active client. Pass only status flags, never tabs or URLs.")
	}
	if *direct == "available" && (*target == "browser" || *target == "chrome") {
		fmt.Fprintln(out, "Direct Chrome available independently of Dispatch relay.")
	}
	return nil
}
