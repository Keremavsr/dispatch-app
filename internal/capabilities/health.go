package capabilities

import (
	"errors"
	"fmt"
	"io"
	"net/http"
	"sync"
	"time"
)

// Health is the answer of one local check.
type Health struct {
	State  string `json:"state"` // up, error, down, stopped, unknown, n/a
	Status int    `json:"httpStatus,omitempty"`
	Detail string `json:"detail,omitempty"`
	MS     int64  `json:"ms,omitempty"`
}

// localClient asks only this computer: no proxy, and no redirect that leaves loopback.
func localClient(timeout time.Duration) *http.Client {
	return &http.Client{
		Timeout:   timeout,
		Transport: &http.Transport{Proxy: nil, DisableKeepAlives: true},
		CheckRedirect: func(req *http.Request, via []*http.Request) error {
			if len(via) >= 3 || !IsLoopback(req.URL.String()) {
				return http.ErrUseLastResponse
			}
			return nil
		},
	}
}

// Check asks a tool's local address whether it answers. It never starts or restarts anything.
func Check(t Tool, timeout time.Duration) Health {
	if t.Kind == "note" && t.HealthURL == "" {
		return Health{State: "n/a", Detail: "note only; nothing runs"}
	}
	if t.HealthURL == "" {
		h := Health{State: "unknown", Detail: "no local address to check"}
		if t.Log != "" {
			h.Detail += "; read the end of its log"
		}
		return h
	}
	if !IsLoopback(t.HealthURL) {
		return Health{State: "unknown", Detail: "address is not on this computer; not checked"}
	}
	start := time.Now()
	resp, err := localClient(timeout).Get(t.HealthURL)
	ms := time.Since(start).Milliseconds()
	if err != nil {
		state := "down"
		if t.Stopped {
			state = "stopped"
		}
		detail := "no answer"
		var ne interface{ Timeout() bool }
		if errors.As(err, &ne) && ne.Timeout() {
			detail = fmt.Sprintf("no answer within %s", timeout)
		}
		if t.Stopped {
			detail += "; the user stopped it"
		}
		return Health{State: state, Detail: detail, MS: ms}
	}
	_, _ = io.Copy(io.Discard, io.LimitReader(resp.Body, 64<<10))
	_ = resp.Body.Close()
	if resp.StatusCode >= 500 {
		return Health{State: "error", Status: resp.StatusCode, Detail: "answered with a server error", MS: ms}
	}
	return Health{State: "up", Status: resp.StatusCode, MS: ms}
}

// CheckAll checks every tool at once and stores the answers in the tools.
func CheckAll(tools []Tool, timeout time.Duration) {
	var wg sync.WaitGroup
	for i := range tools {
		wg.Add(1)
		go func(i int) {
			defer wg.Done()
			h := Check(tools[i], timeout)
			tools[i].Health = &h
		}(i)
	}
	wg.Wait()
}
