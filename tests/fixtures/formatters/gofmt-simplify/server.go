package server

import (
	"context"
	"net/http"
	"sync"
	"time"
)

type Handler interface {
	Serve(ctx context.Context, r *http.Request) (int, error)
}

type Pool[T any] struct {
	mu   sync.Mutex
	free []T
	make func() T
}

func (p *Pool[T]) Get() T {
	p.mu.Lock()
	defer p.mu.Unlock()
	if n := len(p.free); n > 0 {
		v := p.free[n-1]
		p.free = p.free[:n-1]
		return v
	}
	return p.make()
}

func (p *Pool[T]) Put(v T) { p.mu.Lock(); p.free = append(p.free, v); p.mu.Unlock() }

func Map[K comparable, V any, R any](in map[K]V, f func(K, V) R) []R {
	out := make([]R, 0, len(in))
	for k, v := range in {
		out = append(out, f(k, v))
	}
	return out
}

func Status(code int) string {
	switch {
	case code >= 200 && code < 300:
		return "ok"
	case code >= 500:
		return "server error"
	default:
		return "other"
	}
}

func Wait(ctx context.Context, d time.Duration, done <-chan struct{}) error {
	t := time.NewTimer(d)
	defer t.Stop()
	select {
	case <-ctx.Done():
		return ctx.Err()
	case <-done:
		return nil
	case <-t.C:
		return context.DeadlineExceeded
	}
}

func Fan(jobs []func() error) error {
	var wg sync.WaitGroup
	errs := make(chan error, len(jobs))
	for _, job := range jobs {
		wg.Add(1)
		go func(j func() error) {
			defer wg.Done()
			if err := j(); err != nil {
				errs <- err
			}
		}(job)
	}
	wg.Wait()
	close(errs)
	for err := range errs {
		return err
	}
	return nil
}

func Handle(h Handler) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		code, err := h.Serve(r.Context(), r)
		if err != nil {
			http.Error(w, err.Error(), code)
			return
		}
		w.WriteHeader(code)
	}
}
